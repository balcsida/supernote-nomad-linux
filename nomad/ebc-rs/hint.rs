// SPDX-License-Identifier: GPL-2.0
//! Drawing modes per pixel ("hints"), in the form the C driver for this controller takes them
//! from programs (ROCKCHIP_EBC_HINT_* in its rockchip_ebc_drm.h), so that desktops written for
//! that driver can say which windows want which greys.
//!
//! Only `core` is used: `rustc --test hint.rs` runs the tests on a PC.

/// Bits 5:4 of a hint: the greys kept, 0 = black and white, 1 = four, 2 = all sixteen.
const DEPTH: u8 = 0x30;
/// Bit 6: reach the greys that are not kept with a pattern instead of rounding.
const DITHER: u8 = 0x40;
/// Bit 7, "redraw": a grey may show as a black or white draft first and get its pass a little
/// later. Without it the grey waits as it is and its pass comes at once.
const REDRAW: u8 = 0x80;

/// What the C driver starts with: all greys, rounding, redraw.
pub(crate) const DEFAULT: u8 = 0xa0;
/// The numbers the hints are carried out with; the C driver has them as module parameters.
pub(crate) struct Tuning {
    /// The lowest of the sixteen greys that is white where only black and white are kept.
    pub(crate) threshold: u8,
    /// Where four greys are kept: the lowest grey for each of the three above black.
    pub(crate) y2_round: [u8; 3],
    /// The same for a grey with the pattern added, counted in half greys.
    pub(crate) y2_dither: [u8; 3],
    /// The pattern: 0 ordered 4x4, 1 blue noise 16x16, 2 blue noise 32x32.
    pub(crate) pattern: u8,
}

impl Tuning {
    /// Whether plain black and plain white come out of [`apply`] as they went in, under every
    /// hint: true unless a threshold sits outside the greys. `update` then skips such pixels
    /// without asking for their hints.
    pub(crate) fn keeps_black_and_white(&self) -> bool {
        (1..=15).contains(&self.threshold) && self.y2_round.iter().all(|step| (1..=15).contains(step))
    }
}

/// The three steps as the C driver's parameters hold them: one per byte of a number.
pub(crate) fn steps(packed: u32) -> [u8; 3] {
    [packed as u8, (packed >> 8) as u8, (packed >> 16) as u8]
}

/// Whether a pixel under `hint` may show a draft.
pub(crate) fn redraw(hint: u8) -> bool {
    hint & REDRAW != 0
}

/// Whether `hint` is one: no stray bits, and one of the three depths.
pub(crate) fn valid(hint: u8) -> bool {
    hint & 0x0f == 0 && hint & DEPTH != DEPTH
}

/// `hint` with black and white as its depth.
pub(crate) fn two_level(hint: u8) -> u8 {
    hint & !DEPTH
}

// The C driver's patterns, value for value (its dither_bayer_04 in rows of 16, and the two blue
// noise textures it took from https://momentsingraphics.de/BlueNoise.html, LDR_LLL1_0, >> 4).
const BAYER: [u8; 64] = [
    7, 8, 2, 10, 7, 8, 2, 10, 7, 8, 2, 10, 7, 8, 2, 10,
    12, 4, 14, 6, 12, 4, 14, 6, 12, 4, 14, 6, 12, 4, 14, 6,
    3, 11, 1, 9, 3, 11, 1, 9, 3, 11, 1, 9, 3, 11, 1, 9,
    15, 7, 13, 5, 15, 7, 13, 5, 15, 7, 13, 5, 15, 7, 13, 5,
];
const BLUE_16: [u8; 256] = [
    6, 3, 8, 10, 7, 12, 4, 11, 12, 3, 9, 5, 4, 2, 5, 15,
    1, 6, 14, 13, 2, 15, 9, 1, 2, 6, 13, 10, 12, 8, 0, 10,
    7, 11, 4, 0, 4, 10, 7, 5, 13, 8, 15, 1, 7, 3, 14, 13,
    2, 12, 9, 8, 11, 6, 3, 14, 10, 3, 0, 11, 4, 15, 9, 4,
    0, 15, 3, 5, 14, 0, 12, 1, 11, 6, 9, 12, 2, 5, 11, 6,
    13, 10, 7, 2, 13, 9, 8, 4, 15, 5, 14, 3, 7, 9, 1, 8,
    5, 12, 1, 15, 4, 2, 11, 7, 0, 2, 10, 6, 15, 11, 13, 3,
    6, 11, 9, 7, 10, 6, 14, 8, 13, 9, 12, 0, 4, 1, 14, 2,
    14, 1, 4, 0, 12, 3, 1, 12, 5, 3, 7, 13, 8, 5, 7, 9,
    13, 8, 15, 10, 14, 6, 2, 15, 10, 1, 14, 11, 3, 12, 10, 0,
    6, 11, 3, 5, 8, 11, 9, 4, 2, 8, 6, 9, 2, 15, 5, 3,
    1, 4, 13, 2, 0, 4, 14, 7, 12, 15, 0, 4, 7, 1, 14, 8,
    15, 10, 7, 12, 15, 6, 9, 0, 13, 10, 6, 13, 12, 5, 12, 10,
    1, 5, 9, 1, 10, 11, 3, 1, 5, 4, 2, 8, 10, 3, 7, 2,
    13, 14, 3, 8, 5, 14, 13, 7, 9, 15, 11, 1, 15, 6, 0, 8,
    4, 11, 0, 13, 2, 6, 0, 8, 14, 5, 0, 7, 14, 12, 9, 11,
];
const BLUE_32: [u8; 1024] = [
    9, 10, 13, 15, 9, 12, 13, 14, 8, 15, 2, 3, 15, 9, 6, 0, 15, 7, 3, 5, 4, 11, 14, 3, 7, 1, 4, 6, 9, 12, 5, 4,
    15, 5, 3, 11, 7, 4, 1, 6, 4, 10, 13, 7, 5, 2, 13, 4, 8, 10, 1, 14, 2, 13, 7, 2, 15, 9, 11, 5, 0, 13, 1, 7,
    2, 6, 1, 2, 14, 0, 10, 8, 11, 5, 0, 10, 8, 14, 11, 2, 11, 14, 12, 9, 7, 1, 10, 8, 5, 12, 2, 13, 14, 8, 3, 11,
    9, 14, 13, 8, 6, 9, 13, 2, 15, 1, 9, 14, 1, 4, 10, 6, 5, 0, 6, 4, 15, 11, 5, 0, 13, 3, 7, 10, 7, 2, 10, 14,
    1, 11, 5, 4, 12, 15, 5, 3, 7, 6, 12, 3, 6, 12, 1, 7, 13, 3, 8, 12, 0, 3, 14, 11, 6, 4, 15, 1, 4, 12, 5, 6,
    8, 0, 10, 7, 1, 11, 0, 9, 10, 14, 4, 11, 8, 15, 3, 14, 9, 15, 11, 2, 9, 6, 13, 9, 1, 10, 6, 12, 9, 0, 15, 3,
    4, 15, 9, 14, 3, 7, 4, 14, 13, 0, 8, 2, 5, 0, 10, 7, 2, 1, 5, 7, 13, 4, 7, 2, 11, 8, 14, 2, 8, 11, 13, 9,
    12, 5, 2, 13, 6, 10, 12, 1, 6, 2, 10, 14, 12, 9, 4, 12, 6, 10, 14, 10, 8, 0, 15, 1, 14, 4, 0, 13, 3, 6, 2, 7,
    14, 3, 11, 0, 8, 15, 3, 8, 11, 5, 15, 3, 7, 1, 13, 15, 0, 4, 13, 1, 3, 12, 10, 9, 5, 3, 11, 7, 15, 5, 12, 1,
    10, 6, 8, 5, 1, 12, 5, 2, 10, 9, 1, 13, 11, 5, 3, 8, 11, 8, 7, 5, 15, 6, 4, 13, 7, 15, 9, 6, 0, 10, 3, 8,
    13, 1, 13, 14, 10, 2, 7, 14, 13, 7, 6, 8, 0, 12, 9, 2, 6, 12, 2, 9, 11, 2, 8, 0, 12, 1, 10, 2, 8, 14, 15, 4,
    2, 6, 9, 4, 7, 12, 9, 0, 4, 3, 12, 2, 15, 4, 7, 10, 15, 0, 14, 5, 0, 14, 11, 5, 8, 3, 13, 12, 4, 11, 5, 0,
    12, 15, 11, 3, 1, 15, 5, 9, 13, 1, 14, 10, 6, 9, 14, 1, 4, 3, 10, 13, 8, 6, 12, 3, 15, 6, 4, 9, 1, 6, 9, 7,
    4, 9, 0, 5, 8, 13, 2, 6, 11, 7, 4, 11, 0, 3, 13, 5, 12, 7, 8, 1, 4, 2, 9, 14, 1, 10, 7, 11, 15, 3, 13, 10,
    1, 7, 14, 12, 6, 10, 3, 12, 14, 2, 8, 5, 12, 8, 2, 11, 8, 3, 11, 15, 12, 7, 0, 5, 11, 8, 0, 14, 2, 5, 0, 14,
    6, 4, 10, 2, 15, 1, 8, 5, 0, 10, 15, 4, 1, 15, 10, 0, 14, 13, 0, 5, 6, 11, 15, 9, 4, 2, 12, 5, 11, 9, 8, 12,
    11, 3, 13, 7, 4, 11, 13, 9, 7, 3, 13, 6, 14, 7, 5, 4, 6, 9, 2, 10, 13, 3, 1, 6, 13, 14, 9, 3, 7, 4, 15, 2,
    8, 1, 15, 9, 2, 6, 0, 15, 4, 11, 1, 11, 9, 3, 11, 15, 7, 3, 14, 7, 8, 4, 12, 8, 5, 0, 8, 15, 1, 13, 6, 9,
    13, 11, 5, 0, 14, 10, 8, 3, 12, 6, 8, 4, 0, 12, 1, 10, 0, 12, 5, 11, 1, 15, 13, 2, 10, 3, 6, 11, 1, 12, 3, 0,
    4, 6, 8, 11, 6, 4, 12, 1, 10, 14, 2, 15, 10, 5, 8, 13, 2, 9, 14, 0, 4, 9, 5, 7, 11, 14, 4, 12, 7, 10, 5, 14,
    10, 1, 12, 3, 13, 2, 14, 7, 5, 0, 7, 12, 3, 14, 4, 6, 4, 10, 3, 13, 10, 2, 6, 0, 15, 1, 9, 2, 5, 14, 9, 7,
    2, 15, 7, 1, 10, 8, 0, 11, 9, 13, 4, 7, 11, 0, 9, 12, 15, 1, 6, 7, 8, 14, 12, 10, 3, 7, 8, 15, 0, 3, 1, 13,
    4, 5, 9, 14, 4, 6, 15, 3, 2, 15, 10, 1, 5, 15, 7, 1, 13, 8, 11, 15, 2, 1, 4, 13, 5, 11, 13, 4, 10, 12, 8, 11,
    14, 12, 0, 3, 10, 13, 5, 9, 11, 1, 6, 13, 8, 2, 11, 3, 5, 4, 0, 9, 5, 11, 7, 9, 2, 0, 12, 6, 2, 15, 6, 0,
    8, 10, 13, 7, 11, 2, 0, 12, 6, 8, 14, 9, 3, 14, 6, 9, 14, 12, 14, 3, 10, 13, 3, 6, 15, 8, 3, 10, 7, 5, 9, 3,
    6, 2, 4, 8, 5, 15, 7, 10, 2, 4, 3, 11, 1, 12, 4, 8, 2, 7, 9, 6, 1, 7, 14, 10, 12, 5, 14, 0, 13, 13, 1, 14,
    4, 12, 15, 1, 9, 14, 3, 8, 13, 15, 0, 5, 7, 15, 0, 12, 10, 2, 0, 11, 13, 4, 0, 1, 3, 7, 9, 11, 4, 2, 8, 11,
    14, 7, 10, 0, 6, 11, 4, 0, 6, 12, 10, 9, 13, 10, 6, 3, 15, 5, 14, 7, 15, 9, 8, 11, 13, 2, 15, 1, 6, 7, 12, 0,
    2, 9, 3, 12, 5, 2, 12, 14, 9, 7, 1, 4, 2, 5, 1, 9, 13, 6, 10, 4, 3, 5, 7, 14, 5, 6, 10, 8, 12, 15, 10, 5,
    13, 5, 15, 8, 14, 7, 8, 1, 5, 3, 14, 13, 8, 15, 11, 7, 1, 8, 0, 12, 2, 12, 1, 13, 3, 1, 12, 0, 4, 3, 1, 8,
    11, 1, 4, 11, 0, 10, 15, 11, 9, 12, 7, 0, 10, 6, 3, 14, 4, 11, 14, 6, 8, 15, 4, 9, 10, 8, 5, 14, 7, 9, 13, 6,
    12, 0, 8, 6, 2, 3, 5, 2, 0, 6, 11, 4, 12, 1, 9, 12, 5, 2, 13, 9, 0, 10, 6, 0, 11, 13, 15, 2, 10, 2, 15, 3,
];

/// The grey (0 black to 15 white) to show for `level` at column `x` of line `y` under `hint`,
/// worked out as the C driver does it.
pub(crate) fn apply(hint: u8, level: u8, x: usize, y: usize, t: &Tuning) -> u8 {
    let count = |v: u8, at: [u8; 3]| 5 * at.iter().filter(|&&a| v >= a).count() as u8;
    match (hint & DEPTH, hint & DITHER != 0) {
        (0x20, _) => level,
        (0x00, false) => 15 * (level >= t.threshold) as u8,
        (0x10, false) => count(level, t.y2_round),
        // The C driver's sums put white dots into black with its own patterns and defaults (a
        // pattern value of 15 lifts black over the threshold); text reads better without them.
        _ if level == 0 || level == 15 => level,
        (depth, _) => {
            let pattern = match t.pattern {
                0 => BAYER[(y & 3) * 16 + (x & 15)],
                1 => BLUE_16[(y & 15) * 16 + (x & 15)],
                _ => BLUE_32[(y & 31) * 32 + (x & 31)],
            };
            let lit = (level + pattern).saturating_sub(8).min(15);
            if depth == 0 { 15 * (lit >= t.threshold) as u8 } else { count(2 * lit, t.y2_dither) }
        }
    }
}

/// Fills `map`, one hint per pixel of a picture `width` wide, with `default` and then the
/// rectangles in turn (hint, x1, y1, x2, y2; the second corner not included). Parts outside the
/// picture are left out.
pub(crate) fn fill(map: &mut [u8], width: usize, default: u8, rects: impl Iterator<Item = (u8, [i32; 4])>) {
    map.fill(default);
    let height = map.len() / width;
    let within = |v: i32, size: usize| (v.max(0) as usize).min(size);
    for (hint, [x1, y1, x2, y2]) in rects {
        let (x1, x2) = (within(x1, width), within(x2, width));
        for line in within(y1, height)..within(y2, height) {
            if x1 < x2 {
                map[line * width + x1..line * width + x2].fill(hint);
            }
        }
    }
}

#[cfg(test)]
const C_DEFAULTS: Tuning = Tuning { threshold: 7, y2_round: [12, 8, 4], y2_dither: [22, 15, 7], pattern: 0 };
#[cfg(test)]
fn tile() -> impl Iterator<Item = (usize, usize)> {
    (0..32).flat_map(|x| (0..32).map(move |y| (x, y)))
}

#[test]
fn which_bytes_are_hints() {
    assert!([0x00, 0x10, 0x20, 0x40, 0x80, 0xa0, 0xd0].into_iter().all(valid));
    assert!(![0x30, 0xb0, 0x01, 0xa8].into_iter().any(valid));
    assert_eq!(two_level(0xe0), 0xc0);
    assert!(redraw(0xa0) && !redraw(0x20));
    assert_eq!(steps(0x04080c), [12, 8, 4]);
}

#[test]
fn black_and_white_survive_every_hint() {
    for pattern in 0..3 {
        let t = Tuning { pattern, ..C_DEFAULTS };
        for hint in (0..=255u8).filter(|&h| valid(h)) {
            for (x, y) in tile() {
                assert_eq!(apply(hint, 0, x, y, &t), 0, "{hint:#x}");
                assert_eq!(apply(hint, 15, x, y, &t), 15, "{hint:#x}");
            }
        }
    }
}

#[test]
fn only_the_greys_kept_come_out() {
    for level in 0..16 {
        assert_eq!(apply(0x20, level, 1, 2, &C_DEFAULTS), level);
        assert_eq!(apply(0x00, level, 1, 2, &C_DEFAULTS), if level >= 7 { 15 } else { 0 });
        assert_eq!(apply(0x00, level, 1, 2, &Tuning { threshold: 12, ..C_DEFAULTS }), if level >= 12 { 15 } else { 0 });
        for pattern in 0..3 {
            let t = Tuning { pattern, ..C_DEFAULTS };
            for (x, y) in tile() {
                assert!([0, 15].contains(&apply(0x40, level, x, y, &t)));
                assert!([0, 5, 10, 15].contains(&apply(0x10, level, x, y, &t)));
                assert!([0, 5, 10, 15].contains(&apply(0x50, level, x, y, &t)));
            }
        }
    }
    // The C driver's steps: 4, 8 and 12; and ones a user moved.
    assert_eq!([3, 4, 7, 8, 11, 12].map(|l| apply(0x10, l, 0, 0, &C_DEFAULTS)), [0, 5, 5, 10, 10, 15]);
    let moved = Tuning { y2_round: steps(0x02030e), ..C_DEFAULTS };
    assert_eq!([1, 2, 3, 13, 14].map(|l| apply(0x10, l, 0, 0, &moved)), [0, 5, 10, 10, 15]);
}

#[test]
fn a_pattern_follows_its_grey() {
    // Sum over one tile of each pattern: brighter greys never come out darker, and the pattern
    // is about as bright as the grey itself (the C driver's sums lean a little to the bright).
    for pattern in 0..3 {
        let t = Tuning { pattern, ..C_DEFAULTS };
        for hint in [0x40, 0x50] {
            let mut last = 0;
            for level in 0..16 {
                let sum: i32 = tile().map(|(x, y)| apply(hint, level, x, y, &t) as i32).sum();
                assert!(sum >= last, "{pattern} {hint:#x} {level}");
                assert!((sum - 1024 * level as i32).abs() <= 2 * 1024, "{pattern} {hint:#x} {level}: {sum}");
                last = sum;
            }
        }
    }
    // The threshold moves the brightness of a two-level pattern too, as the C driver's slider does.
    let white = |threshold| tile().filter(|&(x, y)| apply(0x40, 8, x, y, &Tuning { threshold, ..C_DEFAULTS }) == 15).count();
    assert!(white(4) > white(7) && white(7) > white(11));
}

#[test]
fn rectangles_over_the_default() {
    let mut map = [0u8; 4 * 3];
    // The second lies over the first; the third pokes out on every side; the last two are empty.
    let rects = [(0x10, [0, 0, 2, 2]), (0x40, [1, 1, 3, 2]), (0x80, [3, -5, 99, 99]), (0x50, [2, 0, 2, 3]), (0x50, [3, 2, 1, 0])];
    fill(&mut map, 4, 0x20, rects.into_iter());
    assert_eq!(map, [0x10, 0x10, 0x20, 0x80, 0x10, 0x40, 0x40, 0x80, 0x20, 0x20, 0x20, 0x80]);
}

#[test]
fn black_and_white_stay_under_every_hint() {
    let tuning = |threshold, round: [u8; 3]| Tuning { threshold, y2_round: round, y2_dither: [8, 16, 24], pattern: 2 };
    for t in [tuning(8, [4, 8, 12]), tuning(1, [1, 1, 1]), tuning(15, [15, 15, 15]), C_DEFAULTS] {
        assert!(t.keeps_black_and_white());
        for hint in 0..=255u8 {
            for (x, y) in [(0, 0), (5, 7), (33, 18)] {
                assert_eq!((apply(hint, 0, x, y, &t), apply(hint, 15, x, y, &t)), (0, 15), "hint {hint:#x}");
            }
        }
    }
    // A threshold outside the greys turns black white or white black: no skipping then.
    for t in [tuning(0, [4, 8, 12]), tuning(16, [4, 8, 12]), tuning(8, [0, 8, 12]), tuning(8, [4, 8, 16])] {
        assert!(!t.keeps_black_and_white());
    }
    assert_eq!((apply(0x00, 0, 0, 0, &tuning(0, [4, 8, 12])), apply(0x10, 15, 0, 0, &tuning(8, [4, 8, 16]))), (15, 10));
}
