// SPDX-License-Identifier: Apache-2.0
//! What the Nomad's own programs draw with and are touched through. Made for e-ink: black on
//! white, large things to touch, nothing that moves, nothing that answers a pen that only hovers.
//!
//! - [`Canvas`]: a picture of XRGB8888 pixels that somebody else owns (the window's, or an
//!   [`Image`]'s, which owns its own), with `fill`, `frame`, `round`, `ring`, `dot`, `text`,
//!   `label`, `lines`, `icon`; it remembers the box that was drawn on (`damage`). `update`
//!   copies a whole picture in and counts only what differs, `ppm` writes it out for a look.
//! - [`text`]: the typeface (Atkinson Hyperlegible Next) and the sizes the programs share
//!   ([`TITLE`], [`BODY`], [`STRONG`], [`SMALL`], [`HEAD`]); [`icon`]: the Phosphor icons by name.
//! - [`kit`]: what screens are made of: `bar`, `row`, `heading`, `note`, `button`, `choice`,
//!   `switch`, `panel`, `ask`, `notice`, `pager`, `empty`, and the measures they share.
//! - [`Keyboard`]: letters, digits, punctuation, accented letters, shift, backspace, enter, in
//!   the layout chosen in Settings (one of [`LAYOUTS`]).
//!   `draw(canvas, rect)` and `touch(rect, at) -> Option<Key>`; after `Key::Layout` draw it again.
//!   `suit(field)` has it show digits alone for a field of numbers.
//! - [`Field`]: one line of text. `key(key)` types, `touch(rect, at)` moves the cursor,
//!   `draw(canvas, rect, active)`; `Field::secret()` shows dots, `clear()` wipes it;
//!   `Field::numbers(signs)` takes digits and those signs alone.
//! - [`lock`]: which files the Supernote software has locked with a password (`locked`,
//!   `guards`), and what to say of them; they stay shut in every program.
//! - [`App`] and [`window::run`]: a full-screen Wayland window for a program that implements
//!   `App` (`draw`, `touch`, and if it wants them `release`, `typed`, `pen`, `ink`, `tick`, `screen`, `shown`);
//!   [`swipe`] tells a swipe from a tap. Everything
//!   but `window` works, and is tested, without a screen.
//! - [`typed`]: the keys of a real keyboard, by its layout, for a program with a window of its own.
//! - [`strips`]: what a swipe along a side strip does; [`last`]: which notebook or document was
//!   opened last, for the tablet's next start; [`plan`]: what is marked on a page, handed to
//!   the planner as a to-do or a digest; [`wide`]: two pictures compared quickly (`same`).
//! - [`shutter`]: the panel a finger pulls down from the top edge in every program, with the
//!   day and time, the battery, Wi-Fi, the last sync and a row of things to switch; `window`
//!   lays it over every [`App`]. [`when`]: the clock on the wall and short words for a time.
//!
//! ```
//! use ui::{kit, Field, Image, Key, Keyboard, Rect};
//! let mut image = Image::new(1404, 1872);
//! let mut canvas = image.canvas();
//! let (mut keyboard, mut name) = (Keyboard::new(), Field::new());
//! let (keys, line) = (Rect::new(0, 1252, 1404, 620), Rect::new(kit::MARGIN, 300, 1276, 112));
//! let bar = kit::bar(&mut canvas, "New notebook", "x", &["check"]);
//! keyboard.draw(&mut canvas, keys);
//! // A finger came down at (210, 1450): the "w".
//! match keyboard.touch(keys, (210, 1450)) {
//!     Some(Key::Enter) => println!("typed: {}", name.text()),
//!     Some(Key::Layout) => keyboard.draw(&mut canvas, keys),
//!     Some(key) => drop(name.key(key)),
//!     None => {}
//! }
//! name.draw(&mut canvas, line, true);
//! assert_eq!(name.text(), "w");
//! assert!(canvas.damage().is_some() && bar.right.len() == 1);
//! ```

pub mod clean;
mod field;
pub mod icon;
#[path = "../../ebc-rs/ink.rs"]
mod ink;
mod keyboard;
pub mod kit;
// With the C library's own allocator (musl), reading the three fonts on three threads at every
// program's start is slower than on one: 46.6 ms on the tablet, 8.0 ms with this one.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod last;
pub mod lock;
pub mod panel;
pub mod plan;
pub mod shutter;
mod sqlite;
pub mod strips;
pub mod text;
pub mod typed;
pub mod when;
pub mod wide;
pub mod window;

pub use field::Field;
pub use keyboard::{Key, Keyboard, LAYOUTS};
pub use text::{Align, Face, Type, BODY, HEAD, SMALL, STRONG, TITLE};
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const WHITE: u32 = 0x00ff_ffff;
pub const BLACK: u32 = 0;

/// A box of pixels: its top left corner, its width and height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, (x, y): (i32, i32)) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    /// The box `by` pixels smaller on every side.
    pub fn inset(&self, by: i32) -> Rect {
        Rect::new(self.x + by, self.y + by, (self.w - 2 * by).max(0), (self.h - 2 * by).max(0))
    }

    /// The smallest box around both.
    pub fn union(&self, other: Rect) -> Rect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Rect::new(x, y, (self.x + self.w).max(other.x + other.w) - x, (self.y + self.h).max(other.y + other.h) - y)
    }

    /// The part inside a picture of that size.
    fn within(&self, width: i32, height: i32) -> Rect {
        let (x, y) = (self.x.clamp(0, width), self.y.clamp(0, height));
        Rect::new(x, y, (self.x + self.w).clamp(x, width) - x, (self.y + self.h).clamp(y, height) - y)
    }
}

/// A picture to draw on: `width` x `height` pixels of 0x00RRGGBB, row after row from the top.
pub struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: i32,
    height: i32,
    damage: Option<Rect>,
    /// Letters get soft edges in two greys. Off to begin with: greys are for pictures, and the
    /// panel shows them only in a second pass.
    pub smooth: bool,
}

impl<'a> Canvas<'a> {
    /// Panics if `pixels` is not `width * height` long.
    pub fn new(pixels: &'a mut [u32], width: i32, height: i32) -> Self {
        assert_eq!(pixels.len(), (width * height) as usize);
        Self { pixels, width, height, damage: None, smooth: false }
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn pixels(&self) -> &[u32] {
        self.pixels
    }

    /// The box around everything drawn since the canvas was made.
    pub fn damage(&self) -> Option<Rect> {
        self.damage
    }

    pub fn fill(&mut self, rect: Rect, colour: u32) {
        let r = rect.within(self.width, self.height);
        if r.w == 0 || r.h == 0 {
            return;
        }
        for line in r.y..r.y + r.h {
            let start = (line * self.width + r.x) as usize;
            let row = &mut self.pixels[start..start + r.w as usize];
            match colour {
                kit::PALE => row.iter_mut().zip(r.x..).for_each(|(pixel, x)| *pixel = text::ink(colour, x, line)),
                _ => row.fill(colour),
            }
        }
        self.damage = Some(self.damage.map_or(r, |old| old.union(r)));
    }

    pub fn dot(&mut self, x: i32, y: i32, colour: u32) {
        self.fill(Rect::new(x, y, 1, 1), colour);
    }

    /// The way of the pen's tip from `a` to `b`, `width` thick: to the pixel what the screen
    /// driver draws for it by itself ([`App::ink`]). Returns the box around it.
    pub fn ink(&mut self, a: (i32, i32), b: (i32, i32), width: i32, colour: u32) -> Rect {
        ink::segment(a, b, width, |x, y| self.dot(x, y, colour));
        Rect::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs() + 1, (a.1 - b.1).abs() + 1).inset(-(width / 2))
    }

    /// The outline of `rect`, `thick` pixels wide, inside it.
    pub fn frame(&mut self, rect: Rect, thick: i32, colour: u32) {
        let Rect { x, y, w, h } = rect;
        for side in [Rect::new(x, y, w, thick), Rect::new(x, y + h - thick, w, thick), Rect::new(x, y, thick, h), Rect::new(x + w - thick, y, thick, h)] {
            self.fill(side, colour);
        }
    }

    /// Counts `rect` as drawn on.
    pub(crate) fn touched(&mut self, rect: Rect) {
        let r = rect.within(self.width, self.height);
        if r.w > 0 && r.h > 0 {
            self.damage = Some(self.damage.map_or(r, |old| old.union(r)));
        }
    }

    /// Takes over `from`, a whole picture of this size, and counts as drawn on only the box
    /// around the pixels that differ: a program can draw its screen anew each time and the
    /// e-ink panel is still told the least.
    pub fn update(&mut self, from: &[u32]) {
        assert_eq!(from.len(), self.pixels.len());
        let width = self.width as usize;
        for (line, (old, new)) in self.pixels.chunks_exact_mut(width).zip(from.chunks_exact(width)).enumerate() {
            let Some((first, last)) = wide::span(old, new) else { continue };
            old[first..=last].copy_from_slice(&new[first..=last]);
            let changed = Rect::new(first as i32, line as i32, (last - first + 1) as i32, 1);
            self.damage = Some(self.damage.map_or(changed, |all| all.union(changed)));
        }
    }

    /// The picture as a PPM file (P6), for tests that want to look at a screen:
    /// `ffmpeg -i screen.ppm screen.png`.
    pub fn ppm(&self) -> Vec<u8> {
        let mut file = format!("P6\n{} {}\n255\n", self.width, self.height).into_bytes();
        file.extend(self.pixels.iter().flat_map(|pixel| [(pixel >> 16) as u8, (pixel >> 8) as u8, *pixel as u8]));
        file
    }
}

/// A picture that owns its pixels; white to begin with.
pub struct Image {
    pixels: Vec<u32>,
    width: i32,
    height: i32,
}

impl Image {
    pub fn new(width: i32, height: i32) -> Self {
        Self { pixels: vec![WHITE; (width * height) as usize], width, height }
    }

    pub fn canvas(&mut self) -> Canvas<'_> {
        Canvas::new(&mut self.pixels, self.width, self.height)
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }
}

/// The way a finger went across the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swipe {
    Left,
    Right,
    Up,
    Down,
}

/// Whether a finger that went from `from` to `to` swiped: at least 1.5 cm, and clearly more
/// along one way than across it. Anything less is a tap.
pub fn swipe(from: (i32, i32), to: (i32, i32)) -> Option<Swipe> {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let (far, across) = (dx.abs().max(dy.abs()), dx.abs().min(dy.abs()));
    if far < 180 || across * 2 > far {
        return None;
    }
    Some(match (dx.abs() > dy.abs(), dx > 0, dy > 0) {
        (true, true, _) => Swipe::Right,
        (true, false, _) => Swipe::Left,
        (false, _, true) => Swipe::Down,
        (false, _, false) => Swipe::Up,
    })
}

/// What the pen does. Places are in the canvas's pixels, finer than a pixel.
#[derive(Clone, Debug, PartialEq)]
pub enum Pen {
    /// The tip came down; `eraser` if it is the pen's other end.
    Down { x: f64, y: f64, eraser: bool },
    /// The pen moved, touching or hovering: a program must not draw for a pen that hovers.
    Move { x: f64, y: f64 },
    /// The tip was lifted, or the pen went away.
    Up,
    /// The pen's device, such as `/dev/input/event2`, for programs that ask it things.
    Device(String),
}

/// A program in a window; see [`window::run`]. Only `draw` has to be written.
/// For measuring a start: with `NOMAD_MARKS` set, writes `what` into the kernel's log, whose clock
/// every program shares (`dmesg`). Without it, nothing.
pub fn mark(what: &str) {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("NOMAD_MARKS").is_some()) {
        let _ = std::fs::write("/dev/kmsg", format!("mark: {what}"));
    }
}

/// A swipe along one of the two strips beside the Nomad's screen (`strip-swipe --keys` sends them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strip {
    LeftUp,
    LeftDown,
    RightUp,
    RightDown,
}

impl Strip {
    /// The swipe that the key with this number stands for (F13 to F16), if it is one.
    pub fn of_key(key: u32) -> Option<Strip> {
        [Strip::LeftUp, Strip::LeftDown, Strip::RightUp, Strip::RightDown].get(key.checked_sub(183)? as usize).copied()
    }
}

pub trait App {
    /// Draw everything: the window is new, has a new size, or the screen was turned.
    fn draw(&mut self, canvas: &mut Canvas);

    /// A finger swiped along a side strip while this program was in front, and this is what the
    /// person chose for that swipe here ([`strips`]). Never `Nothing` or `Refresh`: the window
    /// sees to those.
    fn strip(&mut self, _canvas: &mut Canvas, _does: strips::Does) {}

    /// A finger came down at this pixel.
    fn touch(&mut self, _canvas: &mut Canvas, _at: (i32, i32)) {}

    /// The finger that came down at `from` (`touch` was called for it then) left the glass at
    /// `to` after `held`. For what should tell a tap from a swipe ([`swipe`]) or from a long
    /// press: act here and not in `touch`.
    fn release(&mut self, _canvas: &mut Canvas, _from: (i32, i32), _to: (i32, i32), _held: Duration) {}

    /// A key was pressed on a real keyboard, or is held and repeats. For what the program does
    /// anyway: typing in the field that is open, turning pages, going back.
    fn typed(&mut self, _canvas: &mut Canvas, _key: Key) {}

    /// The pen did something. Unless told otherwise its tip is one more finger.
    fn pen(&mut self, canvas: &mut Canvas, event: Pen) {
        if let Pen::Down { x, y, .. } = event {
            self.touch(canvas, (x as i32, y as i32));
        }
    }

    /// Where the pen writes now, if anywhere, and how thick. The screen driver draws that ink the
    /// moment the pen reports it; the program draws the same from `pen` ([`Canvas::ink`]), which
    /// is shown when the tip is lifted. Nowhere while the pen erases.
    fn ink(&self) -> Option<(Rect, i32)> {
        None
    }

    /// How the screen is turned, in quarter turns to the left from the panel's own picture
    /// (the Nomad upright: 1), and the screen's name for the compositor. `draw` follows.
    fn screen(&mut self, _turns: u8, _output: &str) {}

    /// Something was switched in the shutter ([`shutter`]): a program that holds the kept
    /// settings reads them again, before it writes an old one back. `draw` follows.
    fn kept_changed(&mut self) {}

    /// If it gives a time, `tick` is called when that long has passed without it being called.
    fn wait(&self) -> Option<Duration> {
        None
    }

    fn tick(&mut self, _canvas: &mut Canvas) {}

    /// The compositor has shown the last picture it was given. `true` asks to be told again
    /// after the next one, even if nothing is drawn until then.
    fn shown(&mut self, _canvas: &mut Canvas) -> bool {
        false
    }

    /// `false` closes the window.
    fn running(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_stays_inside_and_is_counted() {
        let mut image = Image::new(100, 50);
        let mut canvas = image.canvas();
        assert_eq!(canvas.damage(), None);
        canvas.fill(Rect::new(-10, 40, 30, 30), BLACK);
        assert_eq!(canvas.damage(), Some(Rect::new(0, 40, 20, 10)));
        canvas.dot(99, 0, BLACK);
        canvas.dot(100, 0, BLACK);
        canvas.fill(Rect::new(200, 200, 5, 5), BLACK);
        assert_eq!(canvas.damage(), Some(Rect::new(0, 0, 100, 50)));
        assert_eq!(canvas.pixels().iter().filter(|&&p| p == BLACK).count(), 201);
        canvas.frame(Rect::new(10, 10, 20, 20), 2, BLACK);
        assert_eq!((canvas.pixels()[10 * 100 + 10], canvas.pixels()[12 * 100 + 12], canvas.pixels()[29 * 100 + 29]), (BLACK, WHITE, BLACK));
    }

    #[test]
    fn ink_says_where_it_is() {
        let mut image = Image::new(100, 50);
        let mut canvas = image.canvas();
        let part = canvas.ink((20, 30), (60, 10), 5, BLACK);
        assert_eq!((part, canvas.damage()), (Rect::new(18, 8, 45, 25), Some(part)));
    }

    #[test]
    fn update_counts_only_what_differs() {
        let (mut shown, mut next) = (Image::new(60, 40), Image::new(60, 40));
        next.canvas().fill(Rect::new(20, 10, 5, 3), BLACK);
        let mut canvas = shown.canvas();
        canvas.update(next.pixels());
        assert_eq!(canvas.damage(), Some(Rect::new(20, 10, 5, 3)));
        assert_eq!(shown.pixels(), next.pixels());
        // The same picture again changes nothing.
        let mut canvas = shown.canvas();
        canvas.update(next.pixels());
        assert_eq!(canvas.damage(), None);
    }

    #[test]
    fn update_is_the_pixel_by_pixel_update() {
        let mut dice = wide::tests::Dice(11);
        for round in 0..600 {
            // Pictures from one pixel on, with rows around the eight pixels of a step.
            let (w, h) = ([1, 2, 7, 8, 9, 15, 16, 17, 33, 60][round % 10], 1 + dice.below(9) as i32);
            let shown: Vec<u32> = (0..w * h).map(|_| [WHITE, BLACK, dice.roll() as u32][dice.below(3)]).collect();
            // The same picture, or one with a few pixels changed, or most.
            let mut next = shown.clone();
            for _ in 0..[0, 1, 3, (w * h) as usize][dice.below(4)] {
                let at = dice.below(next.len());
                next[at] ^= 1 << dice.below(32);
            }
            // `update` as it was: the first and the last difference of each row, a pixel at a time.
            let (mut slow, mut damage) = (shown.clone(), None::<Rect>);
            for (line, (old, new)) in slow.chunks_exact_mut(w as usize).zip(next.chunks_exact(w as usize)).enumerate() {
                let Some(first) = old.iter().zip(new).position(|(a, b)| a != b) else { continue };
                let last = (first..w as usize).rev().find(|&x| old[x] != new[x]).unwrap_or(first);
                old[first..=last].copy_from_slice(&new[first..=last]);
                let changed = Rect::new(first as i32, line as i32, (last - first + 1) as i32, 1);
                damage = Some(damage.map_or(changed, |all| all.union(changed)));
            }
            let mut fast = shown;
            let mut canvas = Canvas::new(&mut fast, w, h);
            canvas.update(&next);
            assert_eq!((canvas.damage(), &fast, &fast), (damage, &slow, &next), "round {round}: {w} x {h}");
        }
    }

    #[test]
    fn a_picture_file() {
        let mut image = Image::new(2, 1);
        image.canvas().dot(1, 0, 0x0012_3456);
        assert_eq!(image.canvas().ppm(), b"P6\n2 1\n255\n\xff\xff\xff\x12\x34\x56");
        assert_eq!(image.size(), (2, 1));
    }

    #[test]
    fn swipes_and_taps() {
        assert_eq!(swipe((700, 900), (705, 890)), None);
        assert_eq!(swipe((900, 900), (500, 950)), Some(Swipe::Left));
        assert_eq!(swipe((300, 900), (700, 800)), Some(Swipe::Right));
        assert_eq!(swipe((300, 900), (320, 400)), Some(Swipe::Up));
        assert_eq!(swipe((300, 400), (320, 900)), Some(Swipe::Down));
        // Neither way clearly: nothing.
        assert_eq!(swipe((300, 300), (600, 560)), None);
    }

    #[test]
    fn boxes() {
        let r = Rect::new(10, 20, 30, 40);
        assert!(r.contains((10, 20)) && r.contains((39, 59)) && !r.contains((40, 59)) && !r.contains((9, 20)));
        assert_eq!((r.inset(5), r.inset(100).w), (Rect::new(15, 25, 20, 30), 0));
        assert_eq!(r.union(Rect::new(0, 50, 5, 20)), Rect::new(0, 20, 40, 50));
    }

    /// A program that only says what it must: a pen's tip is a finger, a hovering pen nothing.
    struct Taps(Vec<(i32, i32)>);
    impl App for Taps {
        fn draw(&mut self, _: &mut Canvas) {}
        fn touch(&mut self, _: &mut Canvas, at: (i32, i32)) {
            self.0.push(at);
        }
    }

    #[test]
    fn a_hovering_pen_is_nothing_and_its_tip_a_finger() {
        let (mut image, mut app) = (Image::new(10, 10), Taps(Vec::new()));
        let mut canvas = image.canvas();
        app.pen(&mut canvas, Pen::Move { x: 3.0, y: 4.0 });
        app.pen(&mut canvas, Pen::Up);
        app.pen(&mut canvas, Pen::Device("/dev/input/event2".into()));
        assert!(app.0.is_empty());
        app.pen(&mut canvas, Pen::Down { x: 3.9, y: 4.2, eraser: false });
        assert_eq!(app.0, [(3, 4)]);
        assert!(canvas.damage().is_none() && app.wait().is_none() && app.running());
    }
}
