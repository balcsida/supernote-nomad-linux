// SPDX-License-Identifier: Apache-2.0
//! The shutter over the top of the notebook (`ui::shutter`). This program's window is its own,
//! not the kit's, so what the kit's window does for the other programs is done here: fingers
//! and the pen's tip go to the shutter first, the notebook hears what the shutter leaves it,
//! and its picture is shown around the shutter while that is open.
//!
//! The pen never pulls the shutter, and a finger does not while the pen is at the screen. A
//! finger that comes down in the first millimetres under the top edge may be pulling it: the
//! notebook hears of that finger when it is known not to be, with the moment it came down, so
//! a tap on a button there is a tap, a little later.

use crate::app::App;
use ui::shutter::{Finger, Shutter};

pub struct Top {
    pub shutter: Shutter,
    /// When the finger that may be pulling the shutter came down, on the notebook's clock.
    since: u64,
    /// The screen driver was last told to draw no ink by itself.
    inkless: bool,
}

impl Top {
    pub fn new(shutter: Shutter) -> Self {
        Self { shutter, since: 0, inkless: false }
    }

    /// Tells the notebook of a finger it was not told of when that came down, as of then: a
    /// long touch is no tap, and two fingers are a pair only if they came together. `true`
    /// if the notebook is also to hear what the finger did now.
    fn tell(&self, notes: &mut App, said: Finger) -> bool {
        if let Finger::Late { id, from, to } = said {
            let now = std::mem::replace(&mut notes.now, self.since);
            notes.touch_down(id, from);
            notes.now = now;
            notes.touch_move(id, to);
        }
        said != Finger::Mine
    }

    pub fn down(&mut self, notes: &mut App, id: i32, at: (i32, i32)) {
        let said = self.shutter.down(id, at);
        if said == Finger::Mine {
            self.since = notes.now;
        }
        if self.tell(notes, said) {
            notes.touch_down(id, at);
        }
    }

    pub fn motion(&mut self, notes: &mut App, id: i32, at: (i32, i32)) {
        if self.shutter.motion(id, at) == Finger::Pass {
            notes.touch_move(id, at);
        }
    }

    pub fn up(&mut self, notes: &mut App, id: i32) {
        let said = self.shutter.up(id);
        if self.tell(notes, said) {
            notes.touch_up(id);
        }
    }

    /// A key of a real keyboard: the notebook's, unless the shutter is open.
    pub fn key(&mut self, notes: &mut App, key: ui::Key) {
        if !self.shutter.key(key) {
            notes.key(key);
        }
    }

    /// The pen's tip on the open shutter is a tap there, and nothing on the page.
    pub fn pen_down(&mut self, notes: &mut App, rear: bool) {
        if !self.shutter.pen_down() {
            notes.pen_down(rear);
        }
    }

    pub fn pen_up(&mut self, notes: &mut App) {
        if !self.shutter.pen_up() {
            notes.pen_up();
        }
    }

    /// The screen driver has to be told again whether it may draw ink by itself.
    pub fn ink_due(&self) -> bool {
        self.inkless != self.shutter.takes_pen()
    }

    /// What to ask of the screen driver about ink: what the notebook asks, but no ink at all
    /// while the pen is the shutter's, or the driver would write on the page under it.
    pub fn ink_request(&mut self, notes: &App) -> [u16; 6] {
        let mut request = notes.ink_request();
        self.inkless = self.shutter.takes_pen();
        if self.inkless {
            request[4] = 0;
        }
        request
    }

    /// Brings `window`, the picture the compositor shows, up to date from the notebook's own,
    /// with the shutter over it while that is open. Says which part changed: left, top, right,
    /// bottom.
    pub fn lay(&mut self, notes: &mut App, window: &mut [u32]) -> Option<(i32, i32, i32, i32)> {
        let drawn = notes.frame();
        let (width, height) = (notes.canvas.width, notes.canvas.height);
        if self.shutter.shows() {
            let mut canvas = ui::Canvas::new(window, width, height);
            self.shutter.lay(&mut canvas, &notes.canvas.pixels, drawn.is_some());
            let damage = canvas.damage();
            if let (Some(part), false) = (damage, self.shutter.shows()) {
                notes.lost(part); // it was put away
            }
            return damage.map(|part| (part.x, part.y, part.x + part.w, part.y + part.h));
        }
        let (left, top, right, bottom) = drawn?;
        for y in top..bottom {
            let row = (y * width + left) as usize..(y * width + right) as usize;
            window[row.clone()].copy_from_slice(&notes.canvas.pixels[row]);
        }
        drawn
    }
}
