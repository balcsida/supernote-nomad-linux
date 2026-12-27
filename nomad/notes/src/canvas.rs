// SPDX-License-Identifier: Apache-2.0
//! A picture to draw on: pixels in memory, 32 bits each as the compositor takes them. Greys
//! have the same number for red, green and blue, so a darker one is a smaller number.

use crate::{
    book::{Point, Rect},
    ink,
};

pub const WHITE: u32 = 0x00ff_ffff;
pub const BLACK: u32 = 0;

pub fn grey(level: u8) -> u32 {
    level as u32 * 0x01_0101
}

#[derive(Default)]
pub struct Canvas {
    pub pixels: Vec<u32>,
    pub width: i32,
    pub height: i32,
    /// Nothing is drawn outside this part.
    pub clip: Rect,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        Self { pixels: vec![WHITE; (width * height) as usize], width, height, clip: (0, 0, width, height) }
    }

    pub fn dot(&mut self, x: i32, y: i32, colour: u32) {
        if (self.clip.0..self.clip.2).contains(&x) && (self.clip.1..self.clip.3).contains(&y) {
            self.pixels[(y * self.width + x) as usize] = colour;
        }
    }

    /// The colour at a place; white outside the picture.
    pub fn get(&self, x: i32, y: i32) -> u32 {
        let inside = (0..self.width).contains(&x) && (0..self.height).contains(&y);
        if inside { self.pixels[(y * self.width + x) as usize] } else { WHITE }
    }

    pub fn fill(&mut self, (left, top, right, bottom): Rect, colour: u32) {
        let (left, right) = (left.max(self.clip.0), right.min(self.clip.2));
        for y in top.max(self.clip.1)..bottom.min(self.clip.3) {
            if left < right {
                self.pixels[(y * self.width + left) as usize..(y * self.width + right) as usize].fill(colour);
            }
        }
    }

    /// The edge of a rectangle, `thick` pixels inwards; with `gap` over 0, in dashes that long.
    pub fn frame(&mut self, (left, top, right, bottom): Rect, thick: i32, gap: i32, colour: u32) {
        let dash = |at: i32| gap == 0 || at / gap % 2 == 0;
        for x in (left..right).filter(|&x| dash(x - left)) {
            self.fill((x, top, x + 1, top + thick), colour);
            self.fill((x, bottom - thick, x + 1, bottom), colour);
        }
        for y in (top..bottom).filter(|&y| dash(y - top)) {
            self.fill((left, y, left + thick, y + 1), colour);
            self.fill((right - thick, y, right, y + 1), colour);
        }
    }

    /// A line through `points`, as the pen would draw it.
    pub fn line(&mut self, points: &[Point], width: i32, colour: u32) {
        for (i, &to) in points.iter().enumerate() {
            ink::segment(points[i.saturating_sub(1)], to, width, |x, y| self.dot(x, y, colour));
        }
    }
}
