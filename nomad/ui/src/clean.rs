// SPDX-License-Identifier: Apache-2.0
//! What the kit's window asks of the screen driver, for every program. To clean the shadow that
//! what went away leaves on the panel: it flashes that spot once, when nothing has been drawn
//! for a while. And to draw the pen's ink by itself ([`crate::App::ink`]). `notes`, whose window
//! is its own, uses [`lighter`] and asks by itself.

use crate::Rect;
use std::{
    ffi::{c_int, c_ulong},
    fs::{File, OpenOptions},
    os::fd::AsRawFd,
};

/// How much around what went is cleaned with it, in pixels.
const FRINGE: i32 = 8;

extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
}

/// The box around what got lighter inside `area` between two pictures `width` wide, with a
/// little more on every side. What is only added makes nothing lighter.
pub fn lighter(old: &[u32], new: &[u32], width: i32, area: Rect) -> Option<Rect> {
    let mut lost: Option<Rect> = None;
    for y in area.y..area.y + area.h {
        let row = (y * width + area.x) as usize..(y * width + area.x + area.w) as usize;
        let (old, new) = (&old[row.clone()], &new[row]);
        // (Most rows are as they were, which is quick to see.)
        if old != new {
            let lighter = |x: &i32| new[*x as usize] > old[*x as usize];
            if let (Some(first), Some(last)) = ((0..area.w).find(lighter), (0..area.w).rfind(lighter)) {
                let part = Rect::new(area.x + first, y, last + 1 - first, 1);
                lost = Some(lost.map_or(part, |lost| lost.union(part)));
            }
        }
    }
    lost.map(|lost| lost.inset(-FRINGE).within(width, new.len() as i32 / width))
}

/// A part of a full-screen window `size` wide and high as the screen driver counts, where the
/// window is `turns` quarter turns to the left from the panel's own picture.
fn on_panel(part: Rect, size: (i32, i32), turns: u8) -> [u16; 4] {
    let (at, _) = (0..turns % 4).fold((part, size), |(r, (w, h)), _| (Rect::new(r.y, w - r.x - r.w, r.h, r.w), (h, w)));
    [at.x, at.y, at.x + at.w, at.y + at.h].map(|n| n as u16)
}

pub(crate) struct Cleaner {
    /// What the panel shows, and how wide it is.
    seen: Vec<u32>,
    width: i32,
    card: Option<File>,
    /// What was last asked about ink: where on the panel (left, top, right, bottom), how thick, a zero.
    ink: [u16; 6],
}

impl Cleaner {
    pub fn new() -> Self {
        Self { seen: Vec::new(), width: 0, ink: [0; 6], card: OpenOptions::new().read(true).write(true).open("/dev/dri/card0").ok() }
    }

    /// `picture` is on the panel now, and is another than before only inside `drawn`: which part
    /// to clean. Nothing when more than half of the screen lost something: that is another page,
    /// and a flash after every page would be in the way.
    fn part(&mut self, picture: &[u32], width: i32, drawn: Rect) -> Option<Rect> {
        if self.width != width || self.seen.len() != picture.len() {
            (self.seen, self.width) = (picture.to_vec(), width);
            return None;
        }
        let part = lighter(&self.seen, picture, width, drawn);
        for y in drawn.y..drawn.y + drawn.h {
            let row = (y * width + drawn.x) as usize..(y * width + drawn.x + drawn.w) as usize;
            self.seen[row.clone()].copy_from_slice(&picture[row]);
        }
        part.filter(|part| (part.w * part.h) as usize * 2 <= picture.len())
    }

    /// Has the driver draw what the pen writes in this part of a window of `size` by itself, so
    /// thick; nowhere if `None`.
    pub fn ink(&mut self, ink: Option<(Rect, i32)>, size: (i32, i32), turns: u8) {
        let request = ink.map_or([0; 6], |(part, thick)| {
            let [left, top, right, bottom] = on_panel(part, size, turns);
            [left, top, right, bottom, thick as u16, 0]
        });
        if request != self.ink {
            self.ink = request;
            self.ask_ink();
        }
    }

    /// Each request also has the driver take back what it drew and the picture does not have.
    fn ask_ink(&mut self) {
        let Some(card) = &self.card else { return };
        // SAFETY: The request reads the six numbers. _IOW('d', 0x47, [u16; 6]), see ebc_rs.
        if unsafe { ioctl(card.as_raw_fd(), 0x400c_6447, self.ink.as_ptr()) } != 0 {
            self.card = None; // another screen driver
        }
    }

    /// The driver draws the pen's ink by itself now.
    pub fn inks(&self) -> bool {
        self.card.is_some() && self.ink[4] > 0
    }

    pub fn shown(&mut self, picture: &[u32], width: i32, drawn: Rect, turns: u8) {
        let part = self.part(picture, width, drawn);
        // Where ink went, the driver may have drawn a pixel beside it that the picture never had:
        // the compositor rounds the pen's places a little.
        if part.is_some() && self.inks() {
            self.ask_ink();
        }
        let (Some(part), Some(card)) = (part, &self.card) else { return };
        let request = on_panel(part, (width, picture.len() as i32 / width), turns);
        // SAFETY: The request reads the four numbers. _IOW('d', 0x48, [u16; 4]), see ebc_rs.
        if unsafe { ioctl(card.as_raw_fd(), 0x4008_6448, request.as_ptr()) } != 0 {
            self.card = None; // a screen driver without it
        }
    }
}

#[test]
fn only_what_went_from_an_open_page_is_cleaned() {
    let (w, h) = (100, 200);
    let all = Rect::new(0, 0, w, h);
    let mut cleaner = Cleaner { seen: Vec::new(), width: 0, ink: [0; 6], card: None };
    let mut picture = crate::Image::new(w, h);
    let mut show = |rect: Rect, colour: u32, drawn: Rect| {
        picture.canvas().fill(rect, colour);
        cleaner.part(picture.pixels(), w, drawn)
    };
    let (row, panel) = (Rect::new(20, 50, 40, 10), Rect::new(0, 0, w, 90));
    assert_eq!(show(all, crate::WHITE, all), None); // the first picture
    assert_eq!(show(row, crate::BLACK, row), None); // only added
    assert_eq!(show(row, crate::WHITE, all), Some(Rect::new(12, 42, 56, 26)));
    assert_eq!(show(row, crate::WHITE, all), None); // the same again
    // A panel that is put away is cleaned to the screen's edges; a whole page is not.
    show(panel, crate::BLACK, panel);
    assert_eq!(show(panel, crate::WHITE, panel), Some(Rect::new(0, 0, w, 98)));
    show(all, crate::BLACK, all);
    assert_eq!(show(all, crate::WHITE, all), None);
}

#[test]
fn ink_is_asked_for_where_the_page_is_on_the_panel() {
    let mut cleaner = Cleaner { seen: Vec::new(), width: 0, ink: [0; 6], card: None };
    cleaner.ink(Some((Rect::new(0, 306, 1404, 1566), 5)), (1404, 1872), 1);
    assert_eq!((cleaner.ink, cleaner.inks()), ([306, 0, 1872, 1404, 5, 0], false)); // no driver here
    cleaner.ink(None, (1404, 1872), 1);
    assert_eq!(cleaner.ink, [0; 6]);
}

#[test]
fn a_part_is_found_on_the_panel() {
    // Upright, the page's top is the panel's left (as in the test of notes).
    let part = Rect::new(190, 890, 421, 21);
    assert_eq!(on_panel(part, (1404, 1872), 1), [890, 793, 911, 1214]);
    assert_eq!(on_panel(part, (1872, 1404), 0), [190, 890, 611, 911]);
    assert_eq!(on_panel(part, (1872, 1404), 2), [1261, 493, 1682, 514]);
    assert_eq!(on_panel(part, (1404, 1872), 3), [961, 190, 982, 611]);
}
