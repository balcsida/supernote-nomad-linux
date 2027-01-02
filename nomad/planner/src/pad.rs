// SPDX-License-Identifier: Apache-2.0
//! The sheet of ruled paper that a to-do is written on with the pen: what was written, what the
//! eraser took away, and the way back from both. Kept is a picture, like that of writing that
//! comes from a page, so it can be written on again whichever program it is from. The pen's ways
//! are kept beside it where they are all known, for the reader of handwriting (`ink`).

use crate::picture::{self, Grey};
use ui::{
    kit::{MARGIN, RULE},
    Canvas, Image, Rect, BLACK, WHITE,
};

/// How thick the pen writes, as the fine pen of `notes` does to begin with; and the eraser's width, 3.5 mm.
pub const NIB: i32 = 5;
const RUBBER: i32 = 41;
/// From one ruled line to the next: 11 mm.
pub const LINE: i32 = 130;
/// How far under the sheet's top the writing begins that was there before.
const TOP: i32 = 40;

pub struct Pad {
    before: Option<Grey>,
    /// The pen's ways in what was written before, in the sheet's pixels; `None` if nobody knows them.
    known: Option<Vec<Vec<(f32, f32)>>>,
    /// The room that the writing from before was fitted into.
    room: (i32, i32),
    /// What the tip did since: whether it erased, and its way in the sheet's pixels.
    strokes: Vec<(bool, Vec<(i32, i32)>)>,
    /// All of it, as large as the sheet can get: a screen that is turned takes nothing away.
    picture: Image,
    /// The eraser was chosen.
    pub rubs: bool,
    /// The tip is down on the sheet.
    pub down: bool,
    /// The sheet is a day: a line for every hour, which is so high. Ruled paper if not.
    pub hours: Option<(i32, i32)>,
}

impl Pad {
    /// A sheet of this size on a screen whose longer side is `side`, with what was written
    /// `before` and the pen's ways in that picture (`ink`), if they were kept.
    pub fn new(side: i32, sheet: Rect, before: Option<Grey>, ways: Option<&str>) -> Self {
        let room = (sheet.w - 2 * MARGIN, sheet.h - 2 * TOP);
        let known = match &before {
            None => Some(Vec::new()),
            Some(before) => ways.map(|ways| {
                // As the picture is drawn: at the sheet's top left, smaller if it has to be.
                let by = picture::fit((before.w, before.h), room).0 as f32 / before.w as f32;
                let point = |point: &str| point.split_once(':').and_then(|(x, y)| Some((MARGIN as f32 + x.parse::<f32>().ok()? * by, TOP as f32 + y.parse::<f32>().ok()? * by)));
                ways.split('/').map(|way| way.split(' ').filter_map(point).collect()).collect()
            }),
        };
        let mut pad = Self { before, known, room, strokes: Vec::new(), picture: Image::new(side, side), rubs: false, down: false, hours: None };
        pad.draw();
        pad
    }

    fn draw(&mut self) {
        let side = self.picture.size().0;
        let mut canvas = self.picture.canvas();
        canvas.fill(Rect::new(0, 0, side, side), WHITE);
        if let Some(before) = &self.before {
            before.draw(&mut canvas, Rect::new(MARGIN, TOP, self.room.0, self.room.1));
        }
        for (rubs, way) in &self.strokes {
            for (n, &to) in way.iter().enumerate() {
                stroke(&mut canvas, *rubs, way[n.saturating_sub(1)], to);
            }
        }
    }

    /// The tip comes down; `go` says where.
    pub fn begin(&mut self, erases: bool) {
        self.strokes.push((erases, Vec::new()));
        self.down = true;
    }

    /// The tip is at `to`. Returns the part of the sheet that this changed.
    pub fn go(&mut self, to: (i32, i32)) -> Option<Rect> {
        let (erases, way) = self.strokes.last_mut().filter(|(_, way)| self.down && way.last() != Some(&to))?;
        let from = way.last().copied().unwrap_or(to);
        way.push(to);
        Some(stroke(&mut self.picture.canvas(), *erases, from, to))
    }

    /// Takes back the last thing the tip did.
    pub fn undo(&mut self) {
        if self.strokes.pop().is_some() {
            self.draw();
        }
    }

    /// Draws this part of the sheet where `sheet` is on the screen: what is written, and the
    /// ruled lines where nothing is.
    pub fn show(&self, canvas: &mut Canvas, sheet: Rect, part: Rect) {
        let side = self.picture.size().0;
        let (left, right) = (part.x.max(0), (part.x + part.w).min(sheet.w).min(side));
        let (top, bottom) = (part.y.max(0), (part.y + part.h).min(sheet.h).min(side));
        if left >= right || top >= bottom {
            return;
        }
        canvas.fill(Rect::new(sheet.x + left, sheet.y + top, right - left, bottom - top), WHITE);
        for y in top..bottom {
            let row = &self.picture.pixels()[(y * side + left) as usize..(y * side + right) as usize];
            for (x, &ink) in (left..).zip(row) {
                let dot = ruled(x, y, sheet.w, self.hours);
                if ink != WHITE || dot {
                    canvas.dot(sheet.x + x, sheet.y + y, if ink != WHITE { ink } else { BLACK });
                }
            }
        }
    }

    /// Where the writing is on the sheet.
    fn part(&self) -> Option<Rect> {
        let side = self.picture.size().0;
        ui::clean::lighter(self.picture.pixels(), Image::new(side, side).pixels(), side, Rect::new(0, 0, side, side))
    }

    /// The pen's ways in what `packed` gives, in its pixels: `x:y x:y/x:y`, a way after the
    /// other. What the eraser passed over is cut out of them. Nothing if the ways of what was
    /// written before are not known.
    pub fn ink(&self) -> Option<String> {
        let (part, ink) = (self.part()?, self.ways()?);
        let spelt = |way: &Vec<(f32, f32)>| way.iter().map(|(x, y)| format!("{:.0}:{:.0}", x - part.x as f32, y - part.y as f32)).collect::<Vec<_>>().join(" ");
        Some(ink.iter().map(spelt).collect::<Vec<_>>().join("/")).filter(|ink| !ink.is_empty())
    }

    /// Whether the tip did anything here.
    pub fn written(&self) -> bool {
        !self.strokes.is_empty()
    }

    /// The pen's ways in the sheet's pixels, without what the eraser passed over.
    pub fn ways(&self) -> Option<Vec<Vec<(f32, f32)>>> {
        let mut ink = self.known.clone()?;
        for (rubs, way) in &self.strokes {
            if !rubs {
                ink.push(way.iter().map(|&(x, y)| (x as f32, y as f32)).collect());
                continue;
            }
            let gone = |point: &(f32, f32)| way.iter().enumerate().any(|(n, &to)| far(*point, way[n.saturating_sub(1)], to) < RUBBER as f32 / 2.0);
            ink = ink.iter().flat_map(|way| way.split(gone).filter(|piece| !piece.is_empty()).map(<[_]>::to_vec).collect::<Vec<_>>()).collect();
        }
        Some(ink)
    }

    /// The writing and nothing around it, as a PNG; nothing if the sheet is empty.
    pub fn packed(&self) -> Option<Vec<u8>> {
        let side = self.picture.size().0;
        let pixels = self.picture.pixels();
        let part = self.part()?;
        let rows = (part.y..part.y + part.h).flat_map(|y| &pixels[(y * side + part.x) as usize..(y * side + part.x + part.w) as usize]);
        let plain = [format!("P5\n{} {}\n255\n", part.w, part.h).into_bytes(), rows.map(|&pixel| pixel as u8).collect()].concat();
        picture::packed(&plain).ok()
    }
}

/// Whether a dot of a line is here on a sheet that is so wide: of ruled paper, or of a day
/// whose `hours` are so high.
fn ruled(x: i32, y: i32, wide: i32, hours: Option<(i32, i32)>) -> bool {
    match hours {
        // Between the days there is a line down the paper.
        Some((hour, days)) => x % 12 < RULE && y % hour < RULE || x >= wide / days && x % (wide / days) < RULE && y % 12 < RULE,
        None => x % 12 < RULE && y >= LINE && y % LINE < RULE && (MARGIN..wide - MARGIN).contains(&x),
    }
}

/// The lines of `sheet` in the `part` of the screen where nothing is written yet.
pub fn rules(canvas: &mut Canvas, sheet: Rect, part: Rect, hours: Option<(i32, i32)>) {
    for y in part.y..part.y + part.h {
        for x in (0..sheet.w).filter(|&x| ruled(x, y - sheet.y, sheet.w, hours)) {
            canvas.dot(sheet.x + x, y, BLACK);
        }
    }
}

/// How far `point` is from the line between `from` and `to`.
fn far(point: (f32, f32), from: (i32, i32), to: (i32, i32)) -> f32 {
    let (from, to) = ((from.0 as f32, from.1 as f32), (to.0 as f32, to.1 as f32));
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let long = dx * dx + dy * dy;
    let along = if long > 0.0 { (((point.0 - from.0) * dx + (point.1 - from.1) * dy) / long).clamp(0.0, 1.0) } else { 0.0 };
    (point.0 - from.0 - along * dx).hypot(point.1 - from.1 - along * dy)
}

fn stroke(canvas: &mut Canvas, erases: bool, from: (i32, i32), to: (i32, i32)) -> Rect {
    if erases { canvas.ink(from, to, RUBBER, WHITE) } else { canvas.ink(from, to, NIB, BLACK) }
}
