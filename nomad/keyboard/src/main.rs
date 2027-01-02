// SPDX-License-Identifier: Apache-2.0
//! The on-screen keyboard for programs that have none of their own, as Firefox:   keyboard
//!
//! It waits until a text field in the program in front wants to be typed into, which the compositor says (Wayland's
//! input method), and then stands at the foot of the screen with the keys of `ui::Keyboard`. The program in front gets
//! the room above it. Our own programs draw that keyboard themselves and never ask.
//!
//! What is typed are key presses, on a keyboard of its own that has one key for every letter and sign. Handed over as
//! text, which the input method could do as well, it crashes Firefox (153.9, `commit_string` without a key).

use std::{
    collections::BTreeMap,
    fs::File,
    io::{Seek as _, Write as _},
    os::fd::AsFd as _,
    time::{Duration, Instant},
};
use ui::{
    window::{dispatch, Picture},
    Image, Key, Keyboard, Rect,
};
use wayland_client::{
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_keyboard::{KeyState, KeymapFormat},
        wl_pointer::{self, ButtonState, WlPointer},
        wl_registry::WlRegistry,
        wl_seat::{self, Capability, WlSeat},
        wl_shm::WlShm,
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
        wl_touch::{self, WlTouch},
    },
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
};
use wayland_protocols_misc::{
    zwp_input_method_v2::client::{
        zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
        zwp_input_method_v2::{self, ZwpInputMethodV2},
    },
    zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1, zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, ZwlrLayerSurfaceV1},
};

/// As high as in our own programs.
const KEYS: i32 = 620;
/// From one field to the next the keyboard stays: it goes when no other field has asked for it after this long.
const LINGER: Duration = Duration::from_millis(200);
/// Backspace, Enter and the letters on a real keyboard, by their numbers in linux/input-event-codes.h: pages may ask
/// where a key lies. What has no such key gets one of the others, from the highest down; not F13 to F24, the first of
/// which are the side strips'.
const BACKSPACE: u32 = 14;
const ENTER: u32 = 28;
const PLACES: [(u32, &str); 4] = [(2, "1234567890"), (16, "qwertyuiop"), (30, "asdfghjkl"), (44, "zxcvbnm")];
const SPACE: u32 = 57;
const STRIPS: std::ops::RangeInclusive<u32> = 183..=194;
/// XKB counts the same keys from here.
const XKB: u32 = 8;

/// The key for every letter there is.
fn places() -> BTreeMap<char, u32> {
    let mut places: BTreeMap<char, u32> = PLACES.iter().flat_map(|(first, row)| row.chars().zip(*first..)).chain([(' ', SPACE)]).collect();
    let taken: Vec<u32> = places.values().copied().chain([BACKSPACE, ENTER]).chain(STRIPS).collect();
    let mut free = (1..=255 - XKB).rev().filter(|key| !taken.contains(key));
    for letter in ui::letters() {
        places.entry(letter).or_insert_with(|| free.next().expect("more letters than keys"));
    }
    places
}

/// That keyboard as the compositor wants it described.
fn keymap(places: &BTreeMap<char, u32>) -> String {
    let named = places.iter().map(|(letter, key)| (*key, format!("U{:04X}", *letter as u32)));
    let all: Vec<(u32, String)> = named.chain([(BACKSPACE, "BackSpace".into()), (ENTER, "Return".into())]).collect();
    let keys: String = all.iter().map(|(key, _)| format!("<K{key}> = {};\n", key + XKB)).collect();
    let signs: String = all.iter().map(|(key, sign)| format!("key <K{key}> {{ [ {sign} ] }};\n")).collect();
    format!(
        "xkb_keymap {{\nxkb_keycodes {{\nminimum = 8;\nmaximum = 255;\n{keys}}};\n\
         xkb_types {{ type \"ONE_LEVEL\" {{ modifiers = none; map[none] = Level1; level_name[Level1] = \"Any\"; }}; }};\n\
         xkb_compatibility {{ }};\nxkb_symbols {{\n{signs}}};\n}};\n"
    )
}

/// The keyboard on the screen: its surface at the foot, and the picture in it once the compositor has said how wide.
struct Shown {
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    picture: Option<Picture>,
}

struct Typing {
    compositor: WlCompositor,
    shm: WlShm,
    shell: ZwlrLayerShellV1,
    keys: ZwpVirtualKeyboardV1,
    places: BTreeMap<char, u32>,
    /// Whether a field wants text: what the compositor said since its last "done", and what holds.
    next: bool,
    wanted: bool,
    /// Since when no field wants any.
    idle: Instant,
    keyboard: Keyboard,
    shown: Option<Shown>,
    /// The seat's touch screen and pointer have been asked for.
    taken: (bool, bool),
    /// Where the pen's tip, or a mouse, is.
    pointer: (f64, f64),
    started: Instant,
    /// Another keyboard is already there.
    refused: bool,
}

impl Typing {
    fn show(&mut self, qh: &QueueHandle<Self>) {
        // Anew: another layout may have been chosen in Settings.
        self.keyboard = Keyboard::new();
        let surface = self.compositor.create_surface(qh, ());
        let layer = self.shell.get_layer_surface(&surface, None, Layer::Top, "keyboard".into(), qh, ());
        layer.set_anchor(Anchor::Bottom | Anchor::Left | Anchor::Right);
        layer.set_size(0, KEYS as u32);
        layer.set_exclusive_zone(KEYS);
        surface.commit();
        self.shown = Some(Shown { surface, layer, picture: None });
    }

    fn hide(&mut self) {
        if let Some(Shown { surface, layer, .. }) = self.shown.take() {
            layer.destroy();
            surface.destroy();
        }
    }

    fn draw(&mut self) {
        let Some(Shown { surface, picture: Some(picture), .. }) = &mut self.shown else { return };
        let mut image = Image::new(picture.width, picture.height);
        self.keyboard.draw(&mut image.canvas(), Rect::new(0, 0, picture.width, picture.height));
        let mut canvas = picture.canvas();
        canvas.update(image.canvas().pixels());
        if let Some(Rect { x, y, w, h }) = canvas.damage() {
            surface.attach(Some(&picture.buffer), 0, 0);
            surface.damage_buffer(x, y, w, h);
            surface.commit();
        }
    }

    // shortcut: the screen's scale is taken as 1, as it is on the Nomad.
    fn touched(&mut self, (x, y): (f64, f64)) {
        let Some(Shown { picture: Some(picture), .. }) = &self.shown else { return };
        let place = Rect::new(0, 0, picture.width, picture.height);
        match self.keyboard.touch(place, (x as i32, y as i32)) {
            Some(Key::Char(letter)) => self.press(self.places[&letter]),
            Some(Key::Backspace) => self.press(BACKSPACE),
            Some(Key::Enter) => self.press(ENTER),
            Some(Key::Layout) => self.draw(),
            _ => {}
        }
    }

    fn press(&self, key: u32) {
        let now = self.started.elapsed().as_millis() as u32;
        self.keys.key(now, key, KeyState::Pressed as u32);
        self.keys.key(now, key, KeyState::Released as u32);
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for Typing {
    fn event(typing: &mut Self, _: &ZwpInputMethodV2, event: zwp_input_method_v2::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        use zwp_input_method_v2::Event;
        match event {
            // shortcut: a field for numbers gets all keys too, because Firefox never says that it is one (its content
            // type is always 0); `Keyboard::suit` has the digits alone.
            Event::Activate => typing.next = true,
            Event::Deactivate => typing.next = false,
            Event::Done => {
                if typing.wanted && !typing.next {
                    typing.idle = Instant::now();
                }
                typing.wanted = typing.next;
                if typing.wanted && typing.shown.is_none() {
                    typing.show(qh);
                }
            }
            Event::Unavailable => typing.refused = true,
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for Typing {
    fn event(typing: &mut Self, layer: &ZwlrLayerSurfaceV1, event: zwlr_layer_surface_v1::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            // At first, and when the screen is turned.
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                let (width, height) = (width as i32, height as i32);
                if let Some(shown) = typing.shown.as_mut().filter(|shown| shown.picture.as_ref().is_none_or(|p| (p.width, p.height) != (width, height))) {
                    shown.picture = Picture::new(&typing.shm, qh, width, height);
                }
                typing.draw();
            }
            zwlr_layer_surface_v1::Event::Closed => typing.hide(),
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for Typing {
    fn event(typing: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        // This comes again whenever a device joins or leaves: each kind is taken once, or a touch would type twice.
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(capabilities) } = event {
            let (touch, pointer) = (capabilities.contains(Capability::Touch), capabilities.contains(Capability::Pointer));
            if touch && !typing.taken.0 {
                seat.get_touch(qh, ());
            }
            if pointer && !typing.taken.1 {
                seat.get_pointer(qh, ());
            }
            typing.taken = (touch, pointer);
        }
    }
}

impl Dispatch<WlTouch, ()> for Typing {
    fn event(typing: &mut Self, _: &WlTouch, event: wl_touch::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_touch::Event::Down { x, y, .. } = event {
            typing.touched((x, y));
        }
    }
}

/// The pen: for a surface that does not ask for pens, the compositor makes a mouse of it.
impl Dispatch<WlPointer, ()> for Typing {
    fn event(typing: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            wl_pointer::Event::Enter { surface_x, surface_y, .. } | wl_pointer::Event::Motion { surface_x, surface_y, .. } => typing.pointer = (surface_x, surface_y),
            wl_pointer::Event::Button { state: WEnum::Value(ButtonState::Pressed), .. } => typing.touched(typing.pointer),
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Typing {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Typing: WlCompositor);
delegate_noop!(Typing: WlShmPool);
delegate_noop!(Typing: ZwlrLayerShellV1);
delegate_noop!(Typing: ZwpInputMethodManagerV2);
delegate_noop!(Typing: ZwpVirtualKeyboardManagerV1);
delegate_noop!(Typing: ZwpVirtualKeyboardV1);
delegate_noop!(Typing: ignore WlShm);
delegate_noop!(Typing: ignore WlBuffer);
delegate_noop!(Typing: ignore WlSurface);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Typing>(&connection)?;
    let qh = queue.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=9, ())?;
    let keys = globals.bind::<ZwpVirtualKeyboardManagerV1, _, _>(&qh, 1..=1, ())?.create_virtual_keyboard(&seat, &qh, ());
    let places = places();
    let described = keymap(&places);
    let path = std::env::temp_dir().join(format!("keyboard-{}", std::process::id()));
    let mut file = File::options().read(true).write(true).create_new(true).open(&path)?;
    std::fs::remove_file(&path)?;
    write!(file, "{described}\0")?;
    file.rewind()?;
    keys.keymap(KeymapFormat::XkbV1 as u32, file.as_fd(), described.len() as u32 + 1);
    globals.bind::<ZwpInputMethodManagerV2, _, _>(&qh, 1..=1, ())?.get_input_method(&seat, &qh, ());
    let mut typing = Typing {
        compositor: globals.bind(&qh, 4..=6, ())?,
        shm: globals.bind(&qh, 1..=1, ())?,
        shell: globals.bind(&qh, 1..=4, ())?,
        keys,
        places,
        next: false,
        wanted: false,
        idle: Instant::now(),
        keyboard: Keyboard::new(),
        shown: None,
        taken: (false, false),
        pointer: (0.0, 0.0),
        started: Instant::now(),
        refused: false,
    };
    while !typing.refused {
        dispatch(&mut queue, &mut typing, |typing| (!typing.wanted && typing.shown.is_some()).then(|| LINGER.saturating_sub(typing.idle.elapsed())))?;
        if !typing.wanted && typing.shown.is_some() && typing.idle.elapsed() >= LINGER {
            typing.hide();
        }
    }
    Err("another input method is running".into())
}

#[test]
fn every_letter_has_a_key_of_its_own() {
    let places = places();
    assert!(ui::letters().iter().all(|letter| places.contains_key(letter)) && places.len() > 140);
    let mut keys: Vec<u32> = places.values().copied().chain([BACKSPACE, ENTER]).collect();
    keys.sort();
    assert!(keys.windows(2).all(|two| two[0] < two[1]) && keys.iter().all(|key| !STRIPS.contains(key) && (1..=247).contains(key)));
    // The letters lie where they do on a real keyboard.
    assert_eq!(['a', 'm', '0', ' '].map(|letter| places[&letter]), [30, 50, 11, 57]);
    assert!(keymap(&places).contains(&format!("key <K{}> {{ [ U0151 ] }};", places[&'ő'])));
}
