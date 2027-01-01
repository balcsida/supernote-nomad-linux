// SPDX-License-Identifier: Apache-2.0
//! A notebook for the pen, made for e-ink: black ink on white pages, greys only where asked
//! for, nothing that moves. A full-screen Wayland program.
//!
//!     notes [FILE]        the notebook's file, default ~/notebook.notes; one that is not
//!                         there yet becomes a new notebook
//!     notes FILE.note     a Supernote notebook: its pages are shown and written on, and
//!                         where the eraser or the lasso comes its strokes become ours; all
//!                         of that is kept next to it in FILE.notes, it is never changed
//!     notes FILE NAME PLACE    opens it at a page, as the planner has it from here (`App::place`)
//!     notes thumb FILE OUT WIDTH HEIGHT
//!                         writes the first page of FILE (.notes or .note) to OUT as a binary
//!                         PPM of at most WIDTH x HEIGHT pixels in the page's proportions,
//!                         without a window; if it cannot, writes nothing and fails
//!     notes read | words FILE | text FILE OUT
//!                         read handwriting, see `words`
//!
//! A notebook that the Supernote software has locked with a password (`ui::lock`) is not read
//! by any of these: not opened, not drawn small, not copied. Where a password can be checked
//! it is asked for first; where not (none is set), the notebook stays shut.
//!
//! How the three pens and the eraser are set, and at which edge of the screen the bar of tools
//! stands, is kept in `$NOMAD_STATE/notes.txt` (the folder is `/cache/mainline/settings` if
//! that is not set), as lines of `key=value`. Which notebook is open is kept in that folder
//! too (`ui::last`): the tablet's next start opens it again.
//!
//! The page is the screen held upright; with the screen turned on its side (the menu asks sway
//! to turn it) the same page is seen from the side.
//!
//! Ink does not wait for this program: it asks the screen driver (ebc_rs) to draw what the pen
//! writes on the page by itself, and draws the same strokes into its own picture with the same
//! code (`ink`) as the pen's reports arrive. Without that driver it works the slow way.
//! Where something goes from the open page (rubbed out, taken back, moved, a panel put away),
//! it asks the driver to clean that part of the screen of the shadow that is left there.
//!
//! This file is the window: it hands what pen and fingers do to `app`, and `app`'s picture to
//! the compositor. Over the top of it is the shutter that every program has (`top`). `PARITY.md` lists what the program can do and what it cannot yet.
//! Made for the Nomad's screen, 1404 x 1872.

mod app;
mod book;
mod canvas;
mod export;
mod supernote;
mod top;
mod words;
#[path = "../../ebc-rs/ink.rs"]
mod ink;
#[cfg(test)]
mod tests;

use app::{turn, Job, PANEL};
use ui::{mouse, strips::Does};
use std::{
    env,
    ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::Write,
    os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{channel, Receiver, TryRecvError},
    time::{Duration, Instant},
};
use wayland_client::{
    delegate_noop, event_created_child,
    globals::{registry_queue_init, GlobalListContents},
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

extern "C" {
    fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, offset: c_long) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
}

/// The picture the compositor shows: memory shared with it, 32 bits per pixel.
struct Picture {
    pixels: *mut u32,
    width: i32,
    height: i32,
    buffer: WlBuffer,
}

impl Picture {
    fn new(shm: &WlShm, qh: &QueueHandle<App>, width: i32, height: i32) -> Option<Self> {
        let bytes = (width * height * 4) as usize;
        // SAFETY: Plain calls into the C library; the results are checked. The mapping stays
        // for as long as the program runs.
        let (file, pixels) = unsafe {
            let fd = memfd_create(c"notes".as_ptr(), 0);
            if fd < 0 {
                return None;
            }
            let file = File::from(OwnedFd::from_raw_fd(fd));
            file.set_len(bytes as u64).ok()?;
            let pixels = mmap(std::ptr::null_mut(), bytes, 3, 1, fd, 0); // read and write, shared
            if pixels as isize == -1 {
                return None;
            }
            (file, pixels.cast::<u32>())
        };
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


/// The window, and the program that draws into it.
struct App {
    shm: WlShm,
    surface: WlSurface,
    /// Device pixels per pixel of the compositor's coordinates.
    scale: i32,
    /// The size the compositor wants, in its coordinates; nothing until the window is shown.
    size: (i32, i32),
    picture: Option<Picture>,
    /// The compositor has not shown the last picture yet; no new one until then.
    waiting: bool,
    app: app::App,
    /// The shutter that a finger pulls down from the top edge.
    top: top::Top,
    /// When the program started: its clock counts from here.
    start: Instant,
    /// The screen's name, for asking the compositor to turn it.
    output: String,
    /// The tools that are the eraser end of a pen.
    erasers: Vec<ZwpTabletToolV2>,
    /// How many steps the pen's own reports have across and down the screen; 0 if unknown.
    steps: (i32, i32),
    /// The screen driver, if it takes requests for direct ink.
    card: Option<File>,
    /// It also takes requests to clean a part of the screen; an older one does not.
    cleans: bool,
    running: bool,
    /// The seat's touch screen, keyboard and pointer have been asked for.
    taken: (bool, bool, bool),
    mouse: mouse::Mouse,
    /// What is typed on a real keyboard.
    typed: ui::typed::Typed,
    /// The notebook written down as the last one opened (`ui::last`).
    kept: PathBuf,
    /// The programs that read handwriting, while they do: what each says in the end, and
    /// whether that is the text of what the lasso holds (else it is about the pages, for Search).
    readers: Vec<(Receiver<Option<String>>, bool)>,
}

/// This program once more, to read handwriting (`words`) without holding up the pen; `calm`, it
/// takes only what the processor has left.
fn helper(calm: bool, args: &[&OsStr]) -> Command {
    let mut command = Command::new(if calm { "nice".into() } else { env::current_exe().unwrap_or("notes".into()) });
    if calm {
        command.args(["-n", "19"]).arg(env::current_exe().unwrap_or("notes".into()));
    }
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null());
    command
}

impl App {
    /// Tells the screen driver where and how thick the pen writes by itself, which also makes
    /// it take back ink that the picture does not have.
    fn direct_ink(&mut self) {
        let Some(card) = &self.card else { return };
        let request = self.top.ink_request(&self.app);
        // SAFETY: The request reads the six numbers. _IOW('d', 0x47, [u16; 6]), see ebc_rs.
        if unsafe { ioctl(card.as_raw_fd(), 0x400c_6447, request.as_ptr()) } != 0 {
            self.card = None; // another screen driver
        }
    }

    /// Asks the screen driver to clean the part of the screen where something went from the
    /// page: it flashes that part once, when the pen has rested for a while.
    fn clean(&mut self) {
        let (Some(request), Some(card), true) = (self.app.clean_request(), &self.card, self.cleans) else { return };
        // SAFETY: The request reads the four numbers. _IOW('d', 0x48, [u16; 4]), see ebc_rs.
        if unsafe { ioctl(card.as_raw_fd(), 0x4008_6448, request.as_ptr()) } != 0 {
            self.cleans = false; // a screen driver without it: the pen's ink stays as it is
        }
    }

    /// Starts a program that reads handwriting. A thread waits for it, and has its answer.
    fn read(&mut self, job: Job) {
        let (mut command, input) = match job {
            Job::Read(strokes) => (helper(false, &["read".as_ref()]), Some(strokes)),
            Job::Words => (helper(true, &["words".as_ref(), self.app.file.as_ref()]), None),
            Job::Text(out) => (helper(true, &["text".as_ref(), self.app.file.as_ref(), out.as_ref()]), None),
        };
        let (says, hears) = channel();
        // The file it writes is its answer to a `Job::Text`.
        if input.is_some() || command.get_args().any(|arg| arg == "words") {
            self.readers.push((hears, input.is_some()));
        }
        std::thread::spawn(move || {
            if input.is_some() {
                command.stdin(Stdio::piped()).stdout(Stdio::piped());
            }
            let answer = command.spawn().and_then(|mut child| {
                if let (Some(input), Some(mut into)) = (input, child.stdin.take()) {
                    into.write_all(input.as_bytes())?;
                }
                child.wait_with_output()
            });
            if let Err(e) = &answer {
                eprintln!("notes: the reader of handwriting: {e}");
            }
            // Nobody listens any more if the window is gone.
            let _ = says.send(answer.ok().filter(|answer| answer.status.success()).map(|answer| String::from_utf8_lossy(&answer.stdout).into_owned()));
        });
    }

    /// Takes the answers of the programs that read, if there are any; true if there were.
    fn answers(&mut self) -> bool {
        let mut any = false;
        for at in (0..self.readers.len()).rev() {
            let answer = match self.readers[at].0.try_recv() {
                Err(TryRecvError::Empty) => continue,
                answer => answer.ok().flatten(),
            };
            match self.readers.remove(at).1 {
                true => self.app.heard(answer),
                false => self.app.looked(),
            }
            any = true;
        }
        any
    }

    /// After every call into `app`: does what it asks for, and hands the compositor the
    /// picture, if something changed and it is ready for it.
    fn show(&mut self, qh: &QueueHandle<Self>) {
        self.app.now = self.start.elapsed().as_millis() as u64;
        if core::mem::take(&mut self.app.turn_asked) {
            // The compositor turns the screen and tells the window its new shape.
            let to = if self.app.turns == 1 { "normal" } else { "270" };
            let asked = Command::new("swaymsg").args(["output", &self.output, "transform", to]).stdout(Stdio::null()).status();
            if let Err(e) = asked {
                eprintln!("notes: swaymsg: {e}");
            }
        }
        if core::mem::take(&mut self.app.settings_asked) {
            // By way of the compositor where there is one, so that it is not this program's child.
            let started = match env::var_os("SWAYSOCK") {
                Some(_) => Command::new("swaymsg").args(["exec", "--", "settings"]).stdout(Stdio::null()).status().map(drop),
                None => Command::new("settings").spawn().map(drop),
            };
            if let Err(e) = started {
                eprintln!("notes: settings: {e}");
            }
        }
        if let Some(job) = self.app.job.take() {
            self.read(job);
        }
        if let Some(excerpt) = self.app.plan.take() {
            self.app.said = excerpt.keep().into();
        }
        // Which notebook is open is written down once, when it has become another (the first,
        // one from the list, one a link led to, a new name): the tablet's next start opens it
        // again (`ui::last`). By our own file's name; the home screen knows the Supernote one beside it.
        if self.app.file != self.kept {
            self.kept.clone_from(&self.app.file);
            if let Some(Err(e)) = app::state().parent().map(|state| ui::last::keep(state, &self.kept)) {
                eprintln!("notes: could not keep which notebook is open: {e}");
            }
        }
        self.app.keep_page();
        // The bar's way out: everything is saved, the screen goes back to who started this.
        if self.app.quit {
            self.running = false;
        }
        if core::mem::take(&mut self.app.ink_due) | self.top.ink_due() {
            self.direct_ink();
        }
        // The driver is drawing this line itself. Pictures of it that arrive while it does made
        // the panel drive 0.3 to 0.45 s longer after a line (measured), so they wait for pen-up.
        if self.card.is_some() && self.app.inked() {
            return;
        }
        let (Some(picture), false) = (&self.picture, self.waiting) else { return };
        if (picture.width, picture.height) != (self.app.canvas.width, self.app.canvas.height) {
            return;
        }
        // SAFETY: The mapping, which has the picture's size; only this looks at it, and not for longer.
        let window = unsafe { std::slice::from_raw_parts_mut(picture.pixels, (picture.width * picture.height) as usize) };
        if let Some((left, top, right, bottom)) = self.top.lay(&mut self.app, window) {
            self.surface.attach(Some(&picture.buffer), 0, 0);
            self.surface.set_buffer_scale(self.scale);
            self.surface.damage_buffer(left, top, right - left, bottom - top);
        } else if self.app.settle == 0 || self.app.writing() {
            return;
        } else {
            // Direct ink may be out of step with the picture: the driver is asked to bring it
            // in line when the pen is up and the compositor has shown two more pictures. Two,
            // because it says "shown" a moment before the screen driver has the picture.
            self.app.settle -= 1;
            if self.app.settle == 0 {
                return self.direct_ink();
            }
        }
        // Whatever went from the page did so in the picture that `frame` just brought up to date.
        self.clean();
        self.surface.frame(qh, ());
        self.surface.commit();
        self.waiting = true;
    }
}

impl Dispatch<XdgWmBase, ()> for App {
    fn event(_: &mut Self, base: &XdgWmBase, event: xdg_wm_base::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

impl Dispatch<XdgToplevel, ()> for App {
    fn event(app: &mut Self, toplevel: &XdgToplevel, event: xdg_toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            xdg_toplevel::Event::Configure { width, height, states } => {
                if width > 0 && height > 0 {
                    app.size = (width, height);
                }
                ui::window::keep_whole_screen(toplevel, &states);
            }
            xdg_toplevel::Event::Close => app.running = false,
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, ()> for App {
    fn event(app: &mut Self, surface: &XdgSurface, event: xdg_surface::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let xdg_surface::Event::Configure { serial } = event else { return };
        surface.ack_configure(serial);
        let (width, height) = if app.size == (0, 0) { app.app.window() } else { (app.size.0 * app.scale, app.size.1 * app.scale) };
        if app.picture.as_ref().is_none_or(|p| (p.width, p.height) != (width, height)) {
            app.picture = Picture::new(&app.shm, qh, width, height);
            app.app.resize(width, height);
        }
        app.show(qh);
        // The compositor learns of the acknowledgement only with a commit, and waits 200 ms for it
        // before it shows a new window or a turned screen (measured): it gets one even when
        // nothing was drawn. After a commit with a picture this one changes nothing.
        app.surface.commit();
    }
}

impl Dispatch<WlCallback, ()> for App {
    fn event(app: &mut Self, _: &WlCallback, event: wl_callback::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_callback::Event::Done { .. } = event {
            app.waiting = false;
            app.show(qh);
        }
    }
}

impl Dispatch<WlOutput, ()> for App {
    fn event(app: &mut Self, _: &WlOutput, event: wl_output::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            wl_output::Event::Scale { factor } => app.scale = factor,
            wl_output::Event::Name { name } => app.output = name,
            wl_output::Event::Geometry { transform: WEnum::Value(transform), .. } => {
                // What sway calls 270 arrives here as 90: it counts the other way round.
                // shortcut: a mirrored screen is taken as not mirrored.
                app.app.turned(match transform {
                    Transform::_90 | Transform::Flipped90 => 1,
                    Transform::_180 | Transform::Flipped180 => 2,
                    Transform::_270 | Transform::Flipped270 => 3,
                    _ => 0,
                });
            }
            // The screen was turned: the window's new shape may be here already, or come next.
            wl_output::Event::Done => app.show(qh),
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for App {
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

/// The side strips arrive as keys (see [`ui::Strip`]), and so does what is typed on a real keyboard.
impl Dispatch<WlKeyboard, ()> for App {
    fn event(window: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        use wl_keyboard::{Event, KeyState};
        match event {
            Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => window.typed.keymap(fd, size),
            Event::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => window.typed.modifiers(mods_depressed, mods_latched, mods_locked, group),
            Event::RepeatInfo { rate, delay } => window.typed.repeat_info(rate, delay),
            Event::Leave { .. } => window.typed.leave(),
            Event::Key { key, state: WEnum::Value(KeyState::Released), .. } => window.typed.release(key),
            Event::Key { key, state: WEnum::Value(KeyState::Pressed), .. } => {
                window.app.now = window.start.elapsed().as_millis() as u64;
                match ui::Strip::of_key(key).map(|swipe| ui::strips::does("notes", swipe)) {
                    Some(Does::Nothing) => return,
                    Some(Does::Refresh) => return ui::strips::refresh(),
                    Some(does) => window.app.strip(does),
                    None => {
                        let Some(key) = window.typed.press(key) else { return };
                        window.top.key(&mut window.app, key);
                    }
                }
                window.show(qh);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlTouch, ()> for App {
    fn event(app: &mut Self, _: &WlTouch, event: wl_touch::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        app.app.now = app.start.elapsed().as_millis() as u64;
        let at = |x: f64, y: f64| ((x * app.scale as f64) as i32, (y * app.scale as f64) as i32);
        match event {
            wl_touch::Event::Down { id, x, y, .. } => app.top.down(&mut app.app, id, at(x, y)),
            wl_touch::Event::Motion { id, x, y, .. } => app.top.motion(&mut app.app, id, at(x, y)),
            wl_touch::Event::Up { id, .. } => app.top.up(&mut app.app, id),
            wl_touch::Event::Cancel => app.top.shutter.cancel(),
            wl_touch::Event::Frame => app.show(qh),
            _ => {}
        }
    }
}

/// A mouse is a finger here as everywhere: what is written comes from the pen alone.
impl Dispatch<WlPointer, ()> for App {
    fn event(app: &mut Self, pointer: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        app.app.now = app.start.elapsed().as_millis() as u64;
        match app.mouse.event(pointer, &event, app.scale, qh) {
            Some(mouse::Does::Down(at)) => app.top.down(&mut app.app, mouse::FINGER, at),
            Some(mouse::Does::Motion(at)) => app.top.motion(&mut app.app, mouse::FINGER, at),
            // Taken away or let go: in neither case may the page go on waiting for this finger.
            Some(mouse::Does::Up | mouse::Does::Cancel) => app.top.up(&mut app.app, mouse::FINGER),
            Some(mouse::Does::Key(key)) => app.top.key(&mut app.app, key),
            None => return,
        }
        app.show(qh);
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for App {
    fn event(_: &mut Self, _: &ZwpTabletSeatV2, _: zwp_tablet_seat_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}

    event_created_child!(App, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, ()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
    ]);
}

impl Dispatch<ZwpTabletToolV2, ()> for App {
    fn event(app: &mut Self, tool: &ZwpTabletToolV2, event: zwp_tablet_tool_v2::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        use zwp_tablet_tool_v2::Event;
        app.app.now = app.start.elapsed().as_millis() as u64;
        match event {
            Event::Type { tool_type: WEnum::Value(zwp_tablet_tool_v2::Type::Eraser) } => app.erasers.push(tool.clone()),
            Event::ProximityIn { serial, .. } => {
                // No pointer picture: it would sit on the ink.
                tool.set_cursor(serial, None, 0, 0);
                app.top.shutter.near(true);
                app.app.pen_near(true);
            }
            Event::Motion { x, y } => {
                let (x, y) = (x * app.scale as f64, y * app.scale as f64);
                // On the panel, where the pen's reports count from, then on the page.
                let (w, h) = (app.app.window().0 as f64, app.app.window().1 as f64);
                let (across, down) = match app.app.turns {
                    0 => (x, y),
                    1 => (y, w - x),
                    2 => (w - x, h - y),
                    _ => (h - y, x),
                };
                let pen = turn((exact(across, app.steps.0, PANEL.0), exact(down, app.steps.1, PANEL.1)), PANEL, 3);
                app.top.shutter.pen_at((x as i32, y as i32));
                app.app.pen_move((x as i32, y as i32), pen);
            }
            Event::Pressure { pressure } => app.app.pen_pressure(pressure),
            Event::Down { .. } => app.top.pen_down(&mut app.app, app.erasers.contains(tool)),
            Event::Up => app.top.pen_up(&mut app.app),
            Event::ProximityOut => {
                app.top.pen_up(&mut app.app);
                app.top.shutter.near(false);
                app.app.pen_near(false);
            }
            Event::Frame { .. } => app.show(qh),
            _ => {}
        }
    }
}

/// The pixel the screen driver draws for a pen at `px` of `size` pixels. The compositor rounds
/// positions, by much less than a step of the pen's own reports (`steps` of them across the
/// screen): so find the report and place it the way the driver does. Without this about one
/// point in thirty lands a pixel off and the line shifts a little when the pen lifts.
// shortcut: like `direct_ink`, takes the window to be the whole screen.
fn exact(px: f64, steps: i32, size: i32) -> i32 {
    let report = (px * steps as f64 / size as f64).round() as i64;
    let at = if steps == 0 { px as i32 } else { (report * size as i64 / steps as i64) as i32 };
    at.clamp(0, size - 1)
}

impl Dispatch<ZwpTabletV2, ()> for App {
    fn event(app: &mut Self, _: &ZwpTabletV2, event: zwp_tablet_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let zwp_tablet_v2::Event::Path { path } = event else { return };
        let Some(Ok(device)) = Path::new(&path).file_name().map(|name| File::open(Path::new("/dev/input").join(name))) else { return };
        let steps = |axis: c_ulong| {
            let mut info = [0i32; 6]; // value, minimum, maximum, fuzz, flat, resolution
            // SAFETY: EVIOCGABS(axis) writes those six numbers.
            let known = unsafe { ioctl(device.as_raw_fd(), 0x8018_4540 + axis, info.as_mut_ptr()) } == 0;
            if known && info[1] == 0 { info[2] + 1 } else { 0 }
        };
        app.steps = (steps(0), steps(1));
    }
}

#[test]
fn exact_undoes_the_compositors_rounding() {
    // Every report of a pen with 15725 steps, sent the way sway does on a screen scaled by 2.
    for (steps, size) in [(15725, 1872), (11794, 1404)] {
        for report in 0..steps {
            let sent = (report as f64 * (size / 2) as f64 / steps as f64 * 256.0).round() / 256.0;
            assert_eq!(exact(sent * 2.0, steps, size), (report as i64 * size as i64 / steps as i64) as i32, "{report}");
        }
    }
    assert_eq!((exact(703.9, 0, 1872), exact(1872.0, 0, 1872), exact(1404.0, 11794, 1404)), (703, 1871, 1403));
}
impl Dispatch<WlRegistry, GlobalListContents> for App {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(App: WlCompositor);
delegate_noop!(App: WlShmPool);
delegate_noop!(App: ZwpTabletManagerV2);
delegate_noop!(App: ignore WlShm);
delegate_noop!(App: ignore WlBuffer);
delegate_noop!(App: ignore WlSurface);
// shortcut: a tablet with buttons of its own (a "pad") sends objects this does not take and
// would stop the program; the Nomad has none.
delegate_noop!(App: ignore ZwpTabletPadV2);

/// `notes thumb FILE OUT WIDTH HEIGHT`: the first page of a notebook as a small picture file.
fn thumb(args: &[OsString]) -> Result<(), Box<dyn std::error::Error>> {
    let [file, out, width, height] = args else { return Err("usage: notes thumb FILE OUT WIDTH HEIGHT".into()) };
    let size = |pixels: &OsString| pixels.to_str().and_then(|pixels| pixels.parse::<usize>().ok()).filter(|pixels| (1..=16384).contains(pixels)).ok_or("WIDTH and HEIGHT are numbers of pixels");
    let (width, height, path) = (size(width)?, size(height)?, std::path::absolute(file)?);
    // Only what is there: `load` would take a name that is free for a new notebook.
    if !path.is_file() || !path.extension().is_some_and(|ending| ending == "notes" || ending == "note") {
        return Err(format!("{}: not a notebook", path.display()).into());
    }
    let (file, book, note) = app::load(path)?;
    let picture = app::App::new(file, book, note).thumb(width, height);
    // By way of a second file: OUT is whole or not there.
    let mut part = out.clone();
    part.push(".part");
    fs::write(&part, picture).and_then(|()| fs::rename(&part, out)).inspect_err(|_| drop(fs::remove_file(&part)))?;
    Ok(())
}

/// `notes copy FILE...`: the Supernote copy of each notebook of ours, as leaving it writes it;
/// and what was written here on a Supernote notebook, into that notebook.
fn copy(files: &[OsString]) -> Result<(), Box<dyn std::error::Error>> {
    for file in files {
        match app::load(std::path::absolute(file)?) {
            Ok((file, book, note)) => app::App::new(file, book, note).copy(),
            // A locked notebook is left as it is, and the others still get their copies.
            Err(e) if e == app::LOCKED => eprintln!("notes: {}: {e}", file.to_string_lossy()),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// `notes read`, `notes words FILE` and `notes text FILE OUT`, see `words`.
fn reads(args: &[OsString]) -> Result<(), Box<dyn std::error::Error>> {
    // The model is read when there is a page to read, and that is not each time.
    let mut reader = None;
    let mut read = |ink: &[words::Ink]| {
        if reader.is_none() {
            reader = Some(words::reader(4)?);
        }
        words::read(reader.as_ref().ok_or("no reader")?, ink)
    };
    let kept = app::state().with_file_name("words");
    match args {
        [_] => {
            let strokes = std::io::read_to_string(std::io::stdin())?;
            println!("{}", words::text(&read(&words::unspell(&strokes))?));
        }
        [_, file] => {
            let file = std::path::absolute(file)?;
            // The one that is written in first.
            let mut all = words::notebooks(&words::root(&app::files(), &file));
            all.sort_by_key(|path| path.with_extension("") != file.with_extension(""));
            words::update(&kept, &all, &mut read)?;
        }
        [_, file, out] => {
            let mut part = out.clone();
            part.push(".part");
            fs::write(&part, words::whole(&kept, &std::path::absolute(file)?, &mut read)?).and_then(|()| fs::rename(&part, out)).inspect_err(|_| drop(fs::remove_file(&part)))?;
        }
        _ => return Err("usage: notes read | words FILE | text FILE OUT".into()),
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    if args.first().is_some_and(|word| word == "read" || word == "words" || word == "text") {
        return reads(&args);
    }
    if args.first().is_some_and(|word| word == "thumb") {
        return thumb(&args[1..]);
    }
    if args.first().is_some_and(|word| word == "copy") {
        return copy(&args[1..]);
    }
    ui::text::warm();   // the fonts are read while the notebook is
    // The whole path, so that the list of notebooks knows which one is open.
    let named = match args.first() {
        Some(file) => PathBuf::from(file),
        None => PathBuf::from(env::var_os("HOME").ok_or("HOME is not set")?).join("notebook.notes"),
    };
    let named = std::path::absolute(&named).unwrap_or(named);
    let mut notes = match app::load(named.clone()) {
        Ok((file, book, note)) => app::App::new(file, book, note),
        // Locked: its password first, where one can be checked; where not, it stays shut.
        Err(e) if e == app::LOCKED && ui::lock::password(&named).is_some() => app::App::locked(named, ui::lock::password),
        Err(e) => return Err(e.into()),
    };
    // How the pens were set the last time; nothing kept, or nonsense, means as they come.
    notes.state = Some(app::state());
    notes.set_pens(&fs::read_to_string(app::state()).unwrap_or_default());
    notes.resume();   // on the page it was left on
    notes.reads = words::able();
    // Or on the one that something in the planner is from (`App::place`).
    if let [_, name, at] = &args[..] {
        notes.go_to(&name.to_string_lossy(), at.to_string_lossy().parse().unwrap_or(0));
    }

    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&connection)?;
    let qh = queue.handle();
    let compositor: WlCompositor = globals.bind(&qh, 4..=6, ())?;
    let base: XdgWmBase = globals.bind(&qh, 1..=6, ())?;
    let seat: WlSeat = globals.bind(&qh, 5..=9, ())?;
    let _output: WlOutput = globals.bind(&qh, 2..=4, ())?;
    let tablets: ZwpTabletManagerV2 = globals.bind(&qh, 1..=2, ())?;
    tablets.get_tablet_seat(&seat, &qh, ());

    let surface = compositor.create_surface(&qh, ());
    let window = base.get_xdg_surface(&surface, &qh, ());
    let toplevel = window.get_toplevel(&qh, ());
    toplevel.set_title("Notes".into());
    toplevel.set_app_id("notes".into());
    toplevel.set_fullscreen(None);

    let shm: WlShm = globals.bind(&qh, 1..=1, ())?;
    let mut app = App {
        mouse: mouse::Mouse::new(compositor, shm.clone()),
        shm,
        surface,
        scale: 1,
        size: (0, 0),
        picture: None,
        waiting: false,
        app: notes,
        top: top::Top::new(ui::shutter::Shutter::new(ui::shutter::Tablet::real(), "notes")),
        start: Instant::now(),
        output: "*".into(),
        erasers: Vec::new(),
        steps: (0, 0),
        card: OpenOptions::new().read(true).write(true).open("/dev/dri/card0").ok(),
        cleans: true,
        running: true,
        taken: (false, false, false),
        typed: ui::typed::Typed::default(),
        kept: PathBuf::new(),
        readers: Vec::new(),
    };
    // The output's scale comes in before the window is set up with it.
    queue.roundtrip(&mut app)?;
    app.surface.commit();
    while app.running {
        // Asleep until something happens; while the shutter is open, until its minute turns; while a
        // key is held, until it types again (once the picture of the last time is shown).
        let ask = |app: &App| app.readers.iter().map(|(_, now)| Duration::from_millis(if *now { 50 } else { 1000 })).min();
        ui::window::dispatch(&mut queue, &mut app, |app| [app.top.shutter.wait(), app.typed.wait().filter(|_| !app.waiting), ask(app)].into_iter().flatten().min())?;
        if app.answers() {
            app.show(&qh);
        }
        if let (false, Some(key)) = (app.waiting, app.typed.again()) {
            app.app.now = app.start.elapsed().as_millis() as u64;
            app.top.key(&mut app.app, key);
            app.show(&qh);
        }
        if app.top.shutter.tick() {
            app.show(&qh);
        }
    }
    // What was written is read now, so that Search has it the next time: this program does not
    // wait for that.
    if app.app.reads {
        if let Err(e) = helper(true, &["words".as_ref(), app.app.file.as_ref()]).spawn() {
            eprintln!("notes: the reader of handwriting: {e}");
        }
    }
    Ok(())
}
