// SPDX-License-Identifier: Apache-2.0
//! Pictures as greys, a byte a pixel (255 white): read from PNG and JPEG files, made smaller,
//! reduced to the four greys the panel shows quickly, laid into a screen's pixels, written out.

use std::io::Cursor;
use zune_jpeg::{zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions}, JpegDecoder};

/// The most pixels a picture may have: a damaged file must not ask for all the memory.
const MOST: usize = 60_000_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grey {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

fn jpeg(file: &[u8]) -> JpegDecoder<ZCursor<&[u8]>> {
    JpegDecoder::new_with_options(ZCursor::new(file), DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::Luma))
}

/// How large the picture in `file` is, read from its first bytes alone.
pub fn size(file: &[u8]) -> Option<(usize, usize)> {
    let (w, h) = if file.starts_with(b"\x89PNG") {
        let reader = png::Decoder::new(Cursor::new(file)).read_info().ok()?;
        (reader.info().width as usize, reader.info().height as usize)
    } else {
        let mut decoder = jpeg(file);
        decoder.decode_headers().ok()?;
        let info = decoder.info()?;
        (info.width as usize, info.height as usize)
    };
    (w > 0 && h > 0 && w.checked_mul(h)? <= MOST).then_some((w, h))
}

/// The picture in `file`, a PNG or a JPEG. What is see-through in it is white.
// shortcut: no GIF, SVG or WebP; such a picture leaves its place on the page empty.
pub fn decode(file: &[u8]) -> Option<Grey> {
    let (w, h) = size(file)?;
    if !file.starts_with(b"\x89PNG") {
        let data = jpeg(file).decode().ok()?;
        return (data.len() == w * h).then_some(Grey { w, h, data });
    }
    let mut decoder = png::Decoder::new(Cursor::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut data = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut data).ok()?;
    let channels = frame.color_type.samples();
    let grey = |pixel: &[u8]| {
        let light = |pixel: &[u8]| (pixel[0] as u32 * 77 + pixel[1] as u32 * 150 + pixel[2] as u32 * 29) >> 8;
        let (level, solid) = match channels {
            1 => (pixel[0] as u32, 255),
            2 => (pixel[0] as u32, pixel[1] as u32),
            3 => (light(pixel), 255),
            _ => (light(pixel), pixel[3] as u32),
        };
        ((level * solid + 255 * (255 - solid)) / 255) as u8
    };
    let data: Vec<u8> = data[..frame.buffer_size()].chunks_exact(channels).map(grey).collect();
    (data.len() == w * h).then_some(Grey { w, h, data })
}

/// What `Grey::four` adds to a tone before it takes the nearest grey, by row and column of
/// every four: sixteen steps from 0 to 15.
const PATTERN: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// The pixels of `row` in `columns`, each as `Grey::four` makes it. `around` is what the row
/// above, the row itself and the row below held before (the first and last empty, where there
/// is no such row), `nudges` what the pattern adds in columns 0, 1, 2 and 3 of every four.
#[cfg(any(target_arch = "aarch64", test))]
fn four_cells(row: &mut [u8], [up, cur, down]: [&[u8]; 3], crisp: bool, nudges: [i32; 4], columns: std::ops::Range<usize>) {
    let flat = |v: u8| v <= 8 || v >= 247;
    let beside = |row: &[u8], x: usize| row.get(x).is_some_and(|&v| flat(v));
    for x in columns {
        let edge = crisp && (flat(cur[x]) || (x > 0 && flat(cur[x - 1])) || beside(cur, x + 1) || beside(up, x) || beside(down, x));
        let nudge = if edge { 0 } else { nudges[x % 4] };
        row[x] = (((cur[x] as i32 + nudge).clamp(0, 255) + 42) / 85 * 85) as u8;
    }
}

/// `four_cells` for a whole row, sixteen pixels in a step where the row has that many.
///
/// A step does the columns `x..x + 16` and reads those one to the left and one to the right
/// of them too, so the steps start at column 1 and stop while column `x + 16` is still in the
/// row; column 0 and what is left at the end go one by one. `x` stays one more than a multiple
/// of four, so one table of the pattern's numbers serves every step.
///
/// - "flat" (at most 8 or at least 247): a byte less nine, wrapped around, is at least 238.
/// - The nudge with its limits at 0 and 255: an addition that stops at 255 of what the
///   pattern adds, then a subtraction that stops at 0 of what it takes away (one of the two
///   is nothing), both nothing at an edge.
/// - `(v + 42) / 85 * 85`: 85 for each of the steps 43, 128 and 213 that `v` has reached.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
fn four_row_neon(row: &mut [u8], around: [&[u8]; 3], crisp: bool, nudges: [i32; 4]) {
    use core::arch::aarch64::*;
    let [up, cur, down] = around;
    let table = |sign: i32| -> [u8; 16] { core::array::from_fn(|i| (sign * nudges[(1 + i) % 4]).max(0) as u8) };
    // Sixteen pixels of `row` from `x` on. The slice is taken with its bounds looked at, so
    // nothing outside a row is ever read, whatever the loop below asks for.
    let at = |row: &[u8], x: usize| {
        let sixteen: &[u8] = &row[x..x + 16];
        // SAFETY: `sixteen` is sixteen bytes long, and the load needs no alignment.
        unsafe { vld1q_u8(sixteen.as_ptr()) }
    };
    let (lighter, darker) = (at(&table(1), 0), at(&table(-1), 0));
    let flat = |v: uint8x16_t| vcgeq_u8(vsubq_u8(v, vdupq_n_u8(9)), vdupq_n_u8(238));
    let mut x = 1;
    // The widest reach of a step is `x - 1..x + 17` of `cur`; `row` is as long as `cur`.
    while x + 17 <= cur.len().min(row.len()) {
        let here = at(cur, x);
        let mut edge = vdupq_n_u8(0);
        if crisp {
            edge = vorrq_u8(flat(here), vorrq_u8(flat(at(cur, x - 1)), flat(at(cur, x + 1))));
            // The rows above and below are as long as this one, or empty where there is none.
            for beside in [up, down].into_iter().filter(|beside| beside.len() >= x + 16) {
                edge = vorrq_u8(edge, flat(at(beside, x)));
            }
        }
        let nudged = vqsubq_u8(vqaddq_u8(here, vbicq_u8(lighter, edge)), vbicq_u8(darker, edge));
        let step = |least: u8| vandq_u8(vcgeq_u8(nudged, vdupq_n_u8(least)), vdupq_n_u8(85));
        let sixteen: &mut [u8] = &mut row[x..x + 16];
        // SAFETY: `sixteen` is sixteen bytes long, and the store needs no alignment.
        unsafe { vst1q_u8(sixteen.as_mut_ptr(), vaddq_u8(vaddq_u8(step(43), step(128)), step(213))) };
        x += 16;
    }
    four_cells(row, around, crisp, nudges, 0..1.min(cur.len()));
    four_cells(row, around, crisp, nudges, x.min(cur.len())..cur.len());
}

/// The largest size of the same proportions as `w` x `h` that fits in `room`, and is not
/// larger than `most` times the picture itself.
pub fn within(w: usize, h: usize, room: (usize, usize), most: usize) -> (usize, usize) {
    let (w, h) = (w.max(1) as u64, h.max(1) as u64);
    let (mut to_w, mut to_h) = (w * most as u64, h * most as u64);
    if to_w > room.0 as u64 {
        (to_w, to_h) = (room.0 as u64, h * room.0 as u64 / w);
    }
    if to_h > room.1 as u64 {
        (to_w, to_h) = (w * room.1 as u64 / h, room.1 as u64);
    }
    (to_w.max(1) as usize, to_h.max(1) as usize)
}

impl Grey {
    /// The picture `w` x `h` large: every new pixel is the mean of the old ones it covers.
    ///
    /// Whole rows are added into one sum per column, which the compiler does sixteen pixels at
    /// a time by itself, and then the columns of each new pixel are added: every old pixel is
    /// read once, in order.
    // shortcut: made larger, a picture gets square pixels; smooth it if small pictures look coarse.
    pub fn scaled(&self, w: usize, h: usize) -> Grey {
        if (w, h) == (self.w, self.h) || self.data.is_empty() {
            return self.clone();
        }
        let ends = |n: usize, to: usize, from: usize| (n * from / to, ((n + 1) * from / to).max(n * from / to + 1).min(from));
        let columns: Vec<(usize, usize)> = (0..w).map(|x| ends(x, w, self.w)).collect();
        let mut sums = vec![0u32; self.w];
        let mut data = Vec::with_capacity(w * h);
        for y in 0..h {
            let (top, bottom) = ends(y, h, self.h);
            sums.fill(0);
            for row in self.data[top * self.w..bottom * self.w].chunks_exact(self.w) {
                sums.iter_mut().zip(row).for_each(|(sum, &v)| *sum += v as u32);
            }
            let rows = (bottom - top) as u32;
            data.extend(columns.iter().map(|&(left, right)| (sums[left..right].iter().sum::<u32>() / (rows * (right - left) as u32)) as u8));
        }
        Grey { w, h, data }
    }

    /// Reduces the picture to black, two greys and white. Tones in between become a fine
    /// ordered pattern of the two nearest; with `crisp`, a pixel beside pure white or pure
    /// black (the edge of a letter or a line) takes the nearest grey instead, so that text
    /// keeps a clean edge and photographs keep their tones.
    ///
    /// On the tablet (64-bit Arm) this is done sixteen pixels in a step with its NEON
    /// instructions, 7 to 14 times as fast as pixel by pixel (measured 2026-12-26); on other
    /// processors, and for a picture that does not have all its `w` x `h` pixels, pixel by pixel.
    pub fn four(&mut self, crisp: bool) {
        #[cfg(target_arch = "aarch64")]
        if self.data.len() == self.w * self.h {
            // SAFETY: NEON is part of every 64-bit Arm target that Rust has a standard library for.
            return self.four_by(crisp, |row, around, crisp, nudges| unsafe { four_row_neon(row, around, crisp, nudges) });
        }
        self.four_one_by_one(crisp)
    }

    /// `four` for any processor.
    fn four_one_by_one(&mut self, crisp: bool) {
        let (w, before) = (self.w, self.data.clone());
        let flat = |at: usize| before[at] <= 8 || before[at] >= 247;
        for (at, pixel) in self.data.iter_mut().enumerate() {
            let (x, y) = (at % w, at / w);
            let edge = crisp && (flat(at) || (x > 0 && flat(at - 1)) || (x + 1 < w && flat(at + 1)) || (y > 0 && flat(at - w)) || (at + w < before.len() && flat(at + w)));
            let nudge = if edge { 0 } else { (PATTERN[y % 4][x % 4] * 2 - 15) * 85 / 32 };
            *pixel = (((*pixel as i32 + nudge).clamp(0, 255) + 42) / 85 * 85) as u8;
        }
    }

    /// `four` row by row, for a picture that has all its `w` x `h` pixels: `reduce` works out
    /// each row from what it was and what the rows above and below it were (no pixels, where
    /// there is no row); it gets the four numbers the pattern adds in this row, one for each
    /// column of four.
    #[cfg(any(target_arch = "aarch64", test))]
    fn four_by(&mut self, crisp: bool, reduce: impl Fn(&mut [u8], [&[u8]; 3], bool, [i32; 4])) {
        assert_eq!(self.data.len(), self.w * self.h);
        // The rows above keep their old greys in the picture no longer: a copy of one is enough.
        let (mut above, mut here) = (Vec::new(), Vec::with_capacity(self.w));
        for y in 0..self.h {
            let (row, below) = self.data[y * self.w..].split_at_mut(self.w);
            here.clear();
            here.extend_from_slice(row);
            reduce(row, [&above, &here, below.get(..self.w).unwrap_or(&[])], crisp, PATTERN[y % 4].map(|p| (p * 2 - 15) * 85 / 32));
            std::mem::swap(&mut above, &mut here);
        }
    }

    /// Gives letters and lines a hard edge, before `four`: a tone beside pure white or pure black
    /// becomes the nearer of the two. Tones among tones, which is what a photograph has, stay. Two
    /// rounds, because in the corner of a letter an edge can be two pixels wide.
    pub fn sharp(&mut self) {
        for _ in 0..2 {
            let (w, before) = (self.w, self.data.clone());
            let flat = |at: usize| before.get(at).is_some_and(|&v| v <= 8 || v >= 247);
            for (at, pixel) in self.data.iter_mut().enumerate() {
                if !flat(at) && (flat(at.wrapping_sub(1)) || flat(at + 1) || flat(at.wrapping_sub(w)) || flat(at + w)) {
                    *pixel = if *pixel < 128 { 0 } else { 255 };
                }
            }
        }
    }

    /// Lays the picture's rows from `from` on into a screen's `pixels` (`width` wide), its
    /// left top corner at (`x`, `y`); what does not fit is left out.
    pub fn onto(&self, pixels: &mut [u32], width: usize, x: usize, y: usize, from: usize) {
        let height = pixels.len() / width.max(1);
        let wide = self.w.min(width.saturating_sub(x));
        for (row, line) in (from..self.h).zip(y..height) {
            let grey = &self.data[row * self.w..row * self.w + wide];
            for (pixel, &v) in pixels[line * width + x..line * width + x + wide].iter_mut().zip(grey) {
                *pixel = v as u32 * 0x01_0101;
            }
        }
    }

    /// The greys of a screen's pixels.
    pub fn of(pixels: &[u32], width: usize) -> Grey {
        Grey { w: width, h: pixels.len() / width.max(1), data: pixels.iter().map(|pixel| *pixel as u8).collect() }
    }

    /// The picture as a PPM file (P6).
    pub fn ppm(&self) -> Vec<u8> {
        let mut file = format!("P6\n{} {}\n255\n", self.w, self.h).into_bytes();
        file.extend(self.data.iter().flat_map(|&v| [v, v, v]));
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that look random and are the same on every run.
    fn dice(seed: &mut u64) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 16) as usize
    }

    /// Pictures of sizes around the sixteen pixels of a step, thin ones, one of a single pixel
    /// and one of none; greys of every kind: any, those beside the steps of the four greys and
    /// of "flat", black and white with something between, nothing flat, nothing but, a narrow
    /// middle.
    fn pictures() -> Vec<(usize, Grey)> {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut pictures = Vec::new();
        for (w, h) in [(0, 0), (1, 1), (1, 9), (9, 1), (2, 2), (16, 3), (17, 5), (18, 4), (19, 7), (32, 3), (33, 6), (34, 34), (50, 20), (131, 23)] {
            for kind in 0..6 {
                let any = [0, 8, 9, 42, 43, 127, 128, 212, 213, 246, 247, 255];
                let data: Vec<u8> = (0..w * h)
                    .map(|_| match kind {
                        0 => dice(&mut seed) as u8,
                        1 => any[dice(&mut seed) % any.len()],
                        2 => [0, 255, dice(&mut seed) as u8][dice(&mut seed) % 3],
                        3 => 9 + (dice(&mut seed) % 238) as u8,
                        4 => [3, 250][dice(&mut seed) % 2],
                        _ => (dice(&mut seed) % 90) as u8 + 80,
                    })
                    .collect();
                pictures.push((kind, Grey { w, h, data }));
            }
        }
        pictures
    }

    #[test]
    fn four_greys_sixteen_at_a_time_are_those_one_by_one() {
        for (kind, picture) in pictures() {
            for crisp in [false, true] {
                // Pixel by pixel; as this processor does it (with NEON on 64-bit Arm, where the
                // tests run under qemu); and row by row without NEON, which is what does the
                // first column and the end of each row there.
                let (mut slow, mut fast, mut rows) = (picture.clone(), picture.clone(), picture.clone());
                slow.four_one_by_one(crisp);
                fast.four(crisp);
                rows.four_by(crisp, |row, around, crisp, nudges| four_cells(row, around, crisp, nudges, 0..row.len()));
                assert!(slow == fast && slow == rows, "{} x {}, kind {kind}, crisp {crisp}", picture.w, picture.h);
            }
        }
        // A picture that has lost its last pixels goes pixel by pixel, on any processor.
        let (mut short, mut slow) = (Grey { w: 20, h: 3, data: vec![100; 50] }, Grey { w: 20, h: 3, data: vec![100; 50] });
        short.four(false);
        slow.four_one_by_one(false);
        assert!(short == slow && short.data.len() == 50);
    }

    /// `scaled` as it was before it added whole rows.
    fn scaled_one_by_one(grey: &Grey, w: usize, h: usize) -> Grey {
        if (w, h) == (grey.w, grey.h) || grey.data.is_empty() {
            return grey.clone();
        }
        let ends = |n: usize, to: usize, from: usize| (n * from / to, ((n + 1) * from / to).max(n * from / to + 1).min(from));
        let mut data = Vec::with_capacity(w * h);
        for y in 0..h {
            let (top, bottom) = ends(y, h, grey.h);
            for x in 0..w {
                let (left, right) = ends(x, w, grey.w);
                let sum: u32 = (top..bottom).map(|row| grey.data[row * grey.w + left..row * grey.w + right].iter().map(|&v| v as u32).sum::<u32>()).sum();
                data.push((sum / ((bottom - top) * (right - left)) as u32) as u8);
            }
        }
        Grey { w, h, data }
    }

    #[test]
    fn a_picture_scaled_by_rows_is_the_one_scaled_pixel_by_pixel() {
        for (kind, picture) in pictures() {
            let (w, h) = (picture.w, picture.h);
            // Smaller, larger, the same, to a single pixel and to none, and one way each.
            for (to_w, to_h) in [(1, 1), (w, h), (w / 2 + 1, h / 3 + 1), (w * 2, h + 1), (w, h + 3), (w + 1, h / 2 + 1), (7, 7), (3, 300), (0, 0), (0, 5), (5, 0)] {
                assert!(picture.scaled(to_w, to_h) == scaled_one_by_one(&picture, to_w, to_h), "{w} x {h} to {to_w} x {to_h}, kind {kind}");
            }
        }
        // Many white rows in one sum: 300 rows of 255 are more than sixteen bits hold.
        assert_eq!(Grey { w: 4, h: 300, data: vec![255; 4 * 300] }.scaled(2, 1).data, [255, 255]);
    }
}
