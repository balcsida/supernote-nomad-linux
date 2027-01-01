// SPDX-License-Identifier: Apache-2.0
//! A full-screen Wayland window for an [`App`]: the surface, the picture shared with the
//! compositor, fingers, the pen, and the turning of the screen. Lifted from the notes app.
//!
//! The compositor gets a new picture only when the program drew something, and then only the
//! box that was drawn on. A pointer is seen only while a mouse moves ([`crate::mouse`]).
//!
//! Fingers and the pen go by way of a [`Stage`], which lays the shutter over the program
//! ([`crate::shutter`]) and is tested without a window.
//!
//! This is the one part that needs a compositor to try: nothing here is tested by `cargo test`.

use crate::{
    clean::Cleaner,
    mouse::{self, Mouse},
    shutter::{Shutter, Stage, Tablet},
    strips::{self, Does},
    typed::Typed,
    App, Canvas, Pen, Rect,
};
use std::{
    ffi::{c_char, c_int, c_long, c_uint, c_void, CStr},
    fs::File,
    os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    time::{Duration, Instant},
};
use wayland_client::{
    delegate_noop, event_created_child,
    globals::{registry_queue_init, GlobalListContents},
    EventQueue,
    protocol::{
        wl_buffer::WlBuffer,
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_output::{self, Transform, WlOutput},
        wl_pointer::{self, WlPointer},
        wl_registry::WlRegistry,
        wl_keyboard::{self, WlKeyboard},
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::{
    wp::tablet::zv2::client::{
        zwp_tablet_manager_v2::ZwpTabletManagerV2,
        zwp_tablet_pad_v2::ZwpTabletPadV2,
        zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
        zwp_tablet_tool_v2::{self, ZwpTabletToolV2},
        zwp_tablet_v2::{self, ZwpTabletV2},
    },
    xdg::shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, XdgToplevel},
        xdg_wm_base::{self, XdgWmBase},
    },
};

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

extern "C" {
    fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, offset: c_long) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
    fn poll(fds: *mut PollFd, count: std::ffi::c_ulong, timeout: c_int) -> c_int;
}

/// An empty file in memory, to share with the compositor.
pub(crate) fn memory(name: &CStr) -> Option<File> {
    // SAFETY: A plain call into the C library; what it opened is ours alone.
    let fd = unsafe { memfd_create(name.as_ptr(), 0) };
    // SAFETY: As above, once it is known to be one.
    (fd >= 0).then(|| File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// The picture the compositor shows: memory shared with it, 32 bits per pixel.
struct Picture {
    pixels: *mut u32,
    width: i32,
    height: i32,
    buffer: WlBuffer,
}

impl Picture {
    fn new(shm: &WlShm, qh: &QueueHandle<Window>, width: i32, height: i32) -> Option<Self> {
        let bytes = (width * height * 4) as usize;
        let file = memory(c"ui")?;
        file.set_len(bytes as u64).ok()?;
        // SAFETY: A plain call into the C library; the result is checked. The mapping stays
        // until `drop`.
        let pixels = unsafe { mmap(std::ptr::null_mut(), bytes, 3, 1, file.as_raw_fd(), 0) }; // read and write, shared
        if pixels as isize == -1 {
            return None;
        }
        let pixels = pixels.cast::<u32>();
        let pool = shm.create_pool(file.as_fd(), bytes as i32, qh, ());
        let buffer = pool.create_buffer(0, width, height, width * 4, wl_shm::Format::Xrgb8888, qh, ());
        pool.destroy();
        Some(Self { pixels, width, height, buffer })
    }
}

// The window gets a new picture when the screen is turned.
impl Drop for Picture {
    fn drop(&mut self) {
        self.buffer.destroy();
        // SAFETY: The mapping `new` made, of this size, which nothing else knows.
        unsafe { munmap(self.pixels.cast(), (self.width * self.height * 4) as usize) };
    }
}

struct Window {
    /// The program, with the shutter over it.
    stage: Stage<dyn App>,
    shm: WlShm,
    surface: WlSurface,
    /// Device pixels per pixel of the compositor's coordinates.
    scale: i32,
    /// The size the compositor wants, in its coordinates; nothing until it has said.
    size: (i32, i32),
    /// The screen's own size, quarter turns to the left, and name.
    mode: (i32, i32),
    turns: u8,
    output: String,
    picture: Option<Picture>,
    /// The part of the picture that has changed since the compositor last got it.
    damage: Option<Rect>,
    /// What the picture on its way changed, and who cleans the panel where something went.
    handed: Option<Rect>,
    cleaner: Cleaner,
    /// The compositor has not shown the last picture yet; no new one until then.
    waiting: bool,
    /// The program wants to hear of the next picture shown even if it is the same one.
    again: bool,
    closed: bool,
    /// The program's name for the compositor, and for the settings of its side strips.
    id: String,
    /// The seat's touch screen, keyboard and pointer have been asked for.
    taken: (bool, bool, bool),
    mouse: Mouse,
    /// What is typed on a real keyboard.
    typed: Typed,
    /// Where the pen is, and its tools that are the other end of a pen.
    pen: (f64, f64),
    erasers: Vec<ZwpTabletToolV2>,
}

impl Window {
    /// Lets `call` at the picture and at what stands on it, and keeps count of where it drew.
    fn on(&mut self, call: impl FnOnce(&mut Stage<dyn App>, &mut Canvas)) {
        let Some(picture) = &self.picture else { return };
        // SAFETY: The mapping is that large and nothing else in this program uses it.
        let pixels = unsafe { std::slice::from_raw_parts_mut(picture.pixels, (picture.width * picture.height) as usize) };
        let mut canvas = Canvas::new(pixels, picture.width, picture.height);
        call(&mut self.stage, &mut canvas);
        if let Some(drawn) = canvas.damage() {
            self.damage = Some(self.damage.map_or(drawn, |old| old.union(drawn)));
        }
    }

    /// Lets the program at the picture, or at its own while the shutter lies over that.
    fn with(&mut self, call: impl FnOnce(&mut (dyn App + 'static), &mut Canvas)) {
        self.on(|stage, canvas| stage.with(canvas, call));
    }

    /// Hands the compositor the picture, if something changed and it is ready for it.
    fn show(&mut self, qh: &QueueHandle<Self>) {
        let (Some(picture), false) = (&self.picture, self.waiting) else { return };
        if let Some(Rect { x, y, w, h }) = self.damage.take() {
            self.surface.attach(Some(&picture.buffer), 0, 0);
            self.surface.set_buffer_scale(self.scale);
            self.surface.damage_buffer(x, y, w, h);
            self.handed = Some(Rect { x, y, w, h });
        } else if !std::mem::take(&mut self.again) {
            return;
        }
        self.surface.frame(qh, ());
        self.surface.commit();
        self.waiting = true;
    }
}

impl Dispatch<XdgWmBase, ()> for Window {
    fn event(_: &mut Self, base: &XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

/// For a window's `configure` message with its `states`: a program started from this one took
/// the whole screen, and with it this window's claim to it; when a third closes, sway lays the
/// rest side by side. The window in front takes the screen back (only that one, or two would
/// take it from each other for ever).
pub fn keep_whole_screen(toplevel: &XdgToplevel, states: &[u8]) {
    let has = |state: xdg_toplevel::State| states.chunks_exact(4).any(|s| u32::from_ne_bytes([s[0], s[1], s[2], s[3]]) == state as u32);
    if has(xdg_toplevel::State::Activated) && !has(xdg_toplevel::State::Fullscreen) {
        toplevel.set_fullscreen(None);
    }
}

impl Dispatch<XdgToplevel, ()> for Window {
    fn event(window: &mut Self, toplevel: &XdgToplevel, event: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            xdg_toplevel::Event::Configure { width, height, states } => {
                if width > 0 && height > 0 {
                    window.size = (width, height);
                }
                keep_whole_screen(toplevel, &states);
            }
            xdg_toplevel::Event::Close => window.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, ()> for Window {
    fn event(window: &mut Self, surface: &XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let xdg_surface::Event::Configure { serial } = event else { return };
        surface.ack_configure(serial);
        // sway's first word on the size is "as you like", and no second one comes before
        // there is a picture: start with the whole screen, as it is turned.
        let (width, height) = match (window.size, window.turns % 2) {
            ((0, 0), 1) => (window.mode.1, window.mode.0),
            ((0, 0), _) => window.mode,
            ((width, height), _) => (width * window.scale, height * window.scale),
        };
        if width > 0 && height > 0 && window.picture.as_ref().is_none_or(|p| (p.width, p.height) != (width, height)) {
            crate::mark("window: size known");
            window.picture = Picture::new(&window.shm, qh, width, height);
            (window.damage, window.handed) = (None, None);
            crate::mark("window: picture made");
            window.with(|app, canvas| app.draw(canvas));
            crate::mark("window: drawn");
            // All of a new picture is new, whatever was drawn on.
            window.damage = Some(Rect::new(0, 0, width, height));
        }
        window.show(qh);
        // The compositor learns of the acknowledgement only with a commit, and waits 200 ms for it
        // before it shows a new window or a turned screen (measured): it gets one even when
        // nothing was drawn. After a commit with a picture this one changes nothing.
        window.surface.commit();
    }
}

impl Dispatch<WlCallback, ()> for Window {
    fn event(window: &mut Self, _: &WlCallback, event: wl_callback::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_callback::Event::Done { .. } = event {
            crate::mark("window: a picture was shown");
            window.waiting = false;
            // Only now, and not when it was handed over: a window behind another shows nothing,
            // and must not have the one in front cleaned.
            if let (Some(drawn), Some(picture)) = (window.handed.take(), &window.picture) {
                // SAFETY: The mapping is that large and nothing else in this program uses it.
                let pixels = unsafe { std::slice::from_raw_parts(picture.pixels, (picture.width * picture.height) as usize) };
                window.cleaner.shown(pixels, picture.width, drawn, window.turns);
            }
            let mut again = false;
            window.with(|app, canvas| again = app.shown(canvas));
            window.again |= again;
            window.show(qh);
        }
    }
}

impl Dispatch<WlOutput, ()> for Window {
    fn event(window: &mut Self, _: &WlOutput, event: wl_output::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            wl_output::Event::Scale { factor } => window.scale = factor,
            wl_output::Event::Name { name } => window.output = name,
            wl_output::Event::Mode { flags: WEnum::Value(flags), width, height, .. } if flags.contains(wl_output::Mode::Current) => {
                window.mode = (width, height);
            }
            wl_output::Event::Geometry { transform: WEnum::Value(transform), .. } => {
                // What sway calls 270 arrives here as 90: it counts the other way round.
                // shortcut: a mirrored screen is taken as not mirrored.
                window.turns = match transform {
                    Transform::_90 | Transform::Flipped90 => 1,
                    Transform::_180 | Transform::Flipped180 => 2,
                    Transform::_270 | Transform::Flipped270 => 3,
                    _ => 0,
                };
            }
            // The screen was turned: the window's new shape may be here already, or come next.
            wl_output::Event::Done => {
                let (turns, output) = (window.turns, window.output.clone());
                window.stage.app.screen(turns, &output);
                window.with(|app, canvas| app.draw(canvas));
                window.show(qh);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for Window {
    fn event(window: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(capabilities) } = event {
            // This comes again whenever a device joins or leaves: each kind is taken once, or
            // every touch would arrive twice, and again after the last device of it was gone.
            let (touch, keyboard, pointer) = (capabilities.contains(wl_seat::Capability::Touch), capabilities.contains(wl_seat::Capability::Keyboard), capabilities.contains(wl_seat::Capability::Pointer));
            if touch && !window.taken.0 {
                seat.get_touch(qh, ());
            }
            if keyboard && !window.taken.1 {
                seat.get_keyboard(qh, ());
            }
            if pointer && !window.taken.2 {
                seat.get_pointer(qh, ());
            }
            window.taken = (touch, keyboard, pointer);
        }
    }
}

/// The side strips arrive as keys (see [`crate::Strip`]), and so does what is typed on a real keyboard.
impl Dispatch<WlKeyboard, ()> for Window {
    fn event(window: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        use wl_keyboard::{Event, KeyState};
        match event {
            Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => window.typed.keymap(fd, size),
            Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => window.typed.modifiers(mods_depressed, mods_latched, mods_locked, group),
            Event::RepeatInfo { rate, delay } => window.typed.repeat_info(rate, delay),
            Event::Leave { .. } => window.typed.leave(),
            Event::Key { key, state: WEnum::Value(KeyState::Released), .. } => window.typed.release(key),
            Event::Key { key, state: WEnum::Value(KeyState::Pressed), .. } => {
                match crate::Strip::of_key(key).map(|swipe| strips::does(&window.id, swipe)) {
                    Some(Does::Nothing) => {}
                    Some(Does::Refresh) => strips::refresh(),
                    Some(does) => window.with(|app, canvas| app.strip(canvas, does)),
                    None => {
                        if let Some(key) = window.typed.press(key) {
                            window.on(|stage, canvas| stage.typed(canvas, key));
                        }
                    }
                }
                window.show(qh);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlTouch, ()> for Window {
    fn event(window: &mut Self, _: &WlTouch, event: wl_touch::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let place = |x: f64, y: f64| ((x * window.scale as f64) as i32, (y * window.scale as f64) as i32);
        match event {
            wl_touch::Event::Down { id, x, y, .. } => {
                let at = place(x, y);
                window.on(|stage, canvas| stage.down(canvas, id, at));
            }
            wl_touch::Event::Motion { id, x, y, .. } => {
                let at = place(x, y);
                window.on(|stage, canvas| stage.motion(canvas, id, at));
            }
            wl_touch::Event::Up { id, .. } => window.on(|stage, canvas| stage.up(canvas, id)),
            wl_touch::Event::Cancel => window.stage.cancel(),
            _ => {}
        }
        window.show(qh);
    }
}

impl Dispatch<WlPointer, ()> for Window {
    fn event(window: &mut Self, pointer: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let Some(does) = window.mouse.event(pointer, &event, window.scale, qh) else { return };
        window.on(|stage, canvas| match does {
            mouse::Does::Down(at) => stage.down(canvas, mouse::FINGER, at),
            mouse::Does::Motion(at) => stage.motion(canvas, mouse::FINGER, at),
            mouse::Does::Up => stage.up(canvas, mouse::FINGER),
            mouse::Does::Cancel => stage.cancel(),
            mouse::Does::Key(key) => stage.typed(canvas, key),
        });
        window.show(qh);
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for Window {
    fn event(_: &mut Self, _: &ZwpTabletSeatV2, _: zwp_tablet_seat_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}

    event_created_child!(Window, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, ()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
    ]);
}

impl Dispatch<ZwpTabletToolV2, ()> for Window {
    fn event(window: &mut Self, tool: &ZwpTabletToolV2, event: zwp_tablet_tool_v2::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        use zwp_tablet_tool_v2::Event;
        let (x, y) = window.pen;
        let pen = match event {
            Event::Type { tool_type: WEnum::Value(zwp_tablet_tool_v2::Type::Eraser) } => return window.erasers.push(tool.clone()),
            // No pointer picture: a pen that hovers must not change the screen.
            Event::ProximityIn { serial, .. } => {
                window.stage.shutter.near(true);
                return tool.set_cursor(serial, None, 0, 0);
            }
            Event::Motion { x, y } => {
                window.pen = (x * window.scale as f64, y * window.scale as f64);
                Pen::Move { x: window.pen.0, y: window.pen.1 }
            }
            Event::Down { .. } => Pen::Down { x, y, eraser: window.erasers.contains(tool) },
            Event::Up => Pen::Up,
            Event::ProximityOut => {
                window.stage.shutter.near(false);
                Pen::Up
            }
            Event::Frame { .. } => return window.show(qh),
            _ => return,
        };
        window.on(|stage, canvas| stage.pen(canvas, pen));
    }
}

impl Dispatch<ZwpTabletV2, ()> for Window {
    fn event(window: &mut Self, _: &ZwpTabletV2, event: zwp_tablet_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let zwp_tablet_v2::Event::Path { path } = event else { return };
        if let Some(name) = Path::new(&path).file_name() {
            let device = Path::new("/dev/input").join(name).to_string_lossy().into_owned();
            window.on(|stage, canvas| stage.pen(canvas, Pen::Device(device)));
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Window {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Window: WlCompositor);
delegate_noop!(Window: WlShmPool);
delegate_noop!(Window: ZwpTabletManagerV2);
delegate_noop!(Window: ignore WlShm);
delegate_noop!(Window: ignore WlBuffer);
delegate_noop!(Window: ignore WlSurface);
// shortcut: a tablet with buttons of its own (a "pad") sends objects this does not take and
// would stop the program; the Nomad has none.
delegate_noop!(Window: ignore ZwpTabletPadV2);

/// Opens a full-screen window named `title` (`id` is its name for the compositor's rules) and
/// runs `app` in it until the window is closed or `app.running()` says no.
pub fn run(app: impl App + 'static, title: &str, id: &str) -> Result<(), Box<dyn std::error::Error>> {
    crate::mark("window: start");
    crate::text::warm();   // the fonts are read while the window is being set up
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Window>(&connection)?;
    let qh = queue.handle();
    let compositor: WlCompositor = globals.bind(&qh, 4..=6, ())?;
    let base: XdgWmBase = globals.bind(&qh, 1..=6, ())?;
    let seat: WlSeat = globals.bind(&qh, 5..=9, ())?;
    let _output: WlOutput = globals.bind(&qh, 2..=4, ())?;
    // Not every compositor knows pens; the Nomad's does.
    if let Ok(tablets) = globals.bind::<ZwpTabletManagerV2, _, _>(&qh, 1..=2, ()) {
        tablets.get_tablet_seat(&seat, &qh, ());
    }

    let surface = compositor.create_surface(&qh, ());
    let xdg = base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg.get_toplevel(&qh, ());
    toplevel.set_title(title.into());
    toplevel.set_app_id(id.into());
    toplevel.set_fullscreen(None);

    let shm: WlShm = globals.bind(&qh, 1..=1, ())?;
    let mut window = Window {
        stage: Stage::new(Box::new(app), Shutter::new(Tablet::real(), id)),
        mouse: Mouse::new(compositor, shm.clone()),
        shm,
        surface,
        scale: 1,
        size: (0, 0),
        mode: (0, 0),
        turns: 0,
        output: "*".into(),
        picture: None,
        damage: None,
        handed: None,
        cleaner: Cleaner::new(),
        waiting: false,
        again: false,
        closed: false,
        id: id.into(),
        taken: (false, false, false),
        typed: Typed::default(),
        pen: (0.0, 0.0),
        erasers: Vec::new(),
    };
    // The output's scale and size come in before the window is set up with them.
    queue.roundtrip(&mut window)?;
    crate::mark("window: the compositor's answers are in");
    window.surface.commit();
    let mut ticked = Instant::now();
    while !window.closed && window.stage.app.running() {
        // Until the program's time is up, or the open shutter's, or a held key types again (which
        // waits for the picture of the last time to be shown, or pages would turn unseen).
        dispatch(&mut queue, &mut window, |window| {
            let wait = window.stage.app.wait().map(|wait| wait.saturating_sub(ticked.elapsed()));
            [wait, window.stage.shutter.wait(), window.typed.wait().filter(|_| !window.waiting)].into_iter().flatten().min()
        })?;
        if let (false, Some(key)) = (window.waiting, window.typed.again()) {
            window.on(|stage, canvas| stage.typed(canvas, key));
        }
        if window.stage.app.wait().is_some_and(|wait| ticked.elapsed() >= wait) {
            ticked = Instant::now();
            window.with(|app, canvas| app.tick(canvas));
        }
        window.on(|stage, canvas| stage.tick(canvas));
        window.show(&qh);
    }
    Ok(())
}

/// Hands `state` what the compositor has said, after waiting for it to say something, or for as
/// long as `wait` gives (asked once what was already said has been handed over).
pub fn dispatch<S>(queue: &mut EventQueue<S>, state: &mut S, wait: impl FnOnce(&S) -> Option<Duration>) -> Result<(), Box<dyn std::error::Error>> {
    queue.flush()?;
    queue.dispatch_pending(state)?;
    let wait = wait(state);
    if let Some(guard) = queue.prepare_read() {
        let mut fd = PollFd { fd: guard.connection_fd().as_raw_fd(), events: 1, revents: 0 }; // 1: something to read
        // SAFETY: One entry, as said. Waits for the compositor, or until the time is up.
        let ready = unsafe { poll(&mut fd, 1, wait.map_or(-1, |wait| wait.as_millis().min(60_000) as c_int)) };
        if ready > 0 {
            guard.read()?;
        }
    }
    queue.dispatch_pending(state)?;
    Ok(())
}
