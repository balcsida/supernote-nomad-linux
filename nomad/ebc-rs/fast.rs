// SPDX-License-Identifier: GPL-2.0
//! Bookkeeping for the fast path: changes to black or white that start within a few frames of
//! being drawn, whatever the rest of the panel is doing. This is what makes ink follow the pen.
//! A grey is first drawn as a draft in black or white this way, and gets its real level later
//! in a pass over the whole picture. One that goes away leaves this way too.
//!
//! The controller's lookup-table mode runs one waveform over the whole picture, so a pixel that
//! changes during a refresh would have to wait for the next one. Here the black/white waveform
//! is cut into chunks of a few frames instead, and every pixel carries its own countdown of
//! chunks. The countdown picture goes into the controller's "previous picture" input and the
//! picture of levels the pixels are heading for, and from where (`way`), into its "next picture"
//! input, with a lookup table that turns both into the right slice of the waveform. Between
//! chunks the countdowns are stepped and new pixels join. A pixel that is drawn while a chunk
//! runs gets one chunk more on its countdown, because the step after that chunk counts it too.
//!
//! Also here: what happens when the panel has come to rest. `fringe` finds the white pixels
//! around what was erased, and `kick_lut` is the table that takes the grey off them.
//!
//! Only `core` is used: `rustc --test fast.rs` runs the tests on a PC.

use crate::wbf::WORDS_PER_PHASE;

/// Whether every pixel that is to change goes to one of the four greys of the DU4 waveform
/// (0, 5, 10, 15). A byte is two pixels; one that changes counts for both.
///
/// Most of a picture does not change, so the pictures are compared sixteen pixels at a time, as
/// numbers of 64 bits read from where such a number may lie (see `still`), and only the bytes
/// of numbers that differ are looked at one by one.
pub(crate) fn four_greys(shown: &[u8], wanted: &[u8]) -> bool {
    let bytes = |shown: &[u8], wanted: &[u8]| shown.iter().zip(wanted).all(|(s, w)| s == w || ((w & 15) % 5 == 0 && (w >> 4) % 5 == 0));
    // SAFETY: Any eight bytes are a number of 64 bits, and `align_to` hands out as numbers only
    // bytes that lie inside the slice and where such a number may lie.
    let ((before_s, words_s, after_s), (before_w, words_w, after_w)) = unsafe { (shown.align_to::<u64>(), wanted.align_to::<u64>()) };
    if before_s.len() != before_w.len() || words_s.len() != words_w.len() {
        return bytes(shown, wanted); // not laid out alike: the driver's pictures always are
    }
    let alike = |(s, w): (&u64, &u64)| s == w || bytes(&s.to_ne_bytes(), &w.to_ne_bytes());
    bytes(before_s, before_w) && words_s.iter().zip(words_w).all(alike) && bytes(after_s, after_w)
}

#[cfg(test)]
#[allow(dead_code)]
mod wbf;

pub(crate) const BLACK: u8 = 0;
pub(crate) const WHITE: u8 = 15;

/// How many pairs of pixels at the start of a row have nothing to be done for them, counted
/// in whole eights. `pixels` is the row as the desktop draws it (XRGB8888, eight bytes a
/// pair), `frame` the same pixels as they were last taken over (a byte a pair): eight pairs
/// that are plain white in both, or plain black in both, stay as they are, if black and white
/// stay under every hint (`Tuning::keeps_black_and_white`). The pairs after those are for the
/// caller to look at one by one, as are all of a row for which this says 0.
///
/// The frame's eight bytes are one number, all ones for white and zero for black, and the
/// eight numbers of the pairs are and-ed together for white (a bit that is not set anywhere
/// shows) or or-ed together for black. The byte of a pixel that is no colour (`X`) is left
/// out of both.
///
/// The numbers are read from where a number of 64 bits may lie: the kernel's Rust is built
/// for processors that cannot read one from just any address ("strict-align"), so one put
/// together from eight bytes of a slice costs eight loads there, and one read like this costs
/// one. Rows that do not start at such a place are not looked at: 0.
pub(crate) fn still(pixels: &[u8], frame: &[u8]) -> usize {
    const X: u64 = 0xff00_0000_ff00_0000u64.to_le();
    // SAFETY: Any eight bytes are a number of 64 bits, and `align_to` hands out as numbers only
    // bytes that lie inside the slice and where such a number may lie.
    let ((before, pairs, _), (single, eights, _)) = unsafe { (pixels.align_to::<u64>(), frame.align_to::<u64>()) };
    if !before.is_empty() || !single.is_empty() {
        return 0;
    }
    let rests = |(&eight, row): &(&u64, &[u64])| {
        let white = eight == u64::MAX && row.iter().fold(u64::MAX, |all, pair| all & pair) | X == u64::MAX;
        white || eight == 0 && row.iter().fold(0, |any, pair| any | pair) & !X == 0
    };
    8 * eights.iter().zip(pairs.chunks_exact(8)).take_while(rests).count()
}

/// The drive codes of the controller's lookup table; 0 leaves a pixel alone.
const TO_BLACK: u32 = 1;
const TO_WHITE: u32 = 2;

/// Shortest chunk in frames. Every chunk costs a restart of the controller (2 ms measured).
const MIN_FRAMES: usize = 2;

/// Levels below this are black in the draft: a pixel that dark ink covers by a third or more,
/// so that thin strokes with soft edges show up at once. Lighter ones are white.
pub(crate) const INK: u8 = 11;

/// Lays the part of `over` that is not white onto `page`, both with `pitch` bytes a line: the
/// smallest box (of whole bytes) around everything in `over` that is not white. Says whether
/// there was anything.
pub(crate) fn overlay(page: &mut [u8], over: &[u8], pitch: usize) -> bool {
    let mut bounds: Option<(usize, usize, usize, usize)> = None;
    for (y, line) in over.chunks_exact(pitch).enumerate() {
        let (Some(first), Some(last)) = (line.iter().position(|&pair| pair != 0xff), line.iter().rposition(|&pair| pair != 0xff)) else { continue };
        bounds = Some(bounds.map_or((y, y + 1, first, last + 1), |(top, _, left, right)| (top, y + 1, left.min(first), right.max(last + 1))));
    }
    let Some((top, bottom, left, right)) = bounds else { return false };
    for y in top..bottom {
        page[y * pitch + left..y * pitch + right].copy_from_slice(&over[y * pitch + left..y * pitch + right]);
    }
    true
}

/// Level of `pixel` in a picture of 4 bits per pixel; the low half of a byte is the left pixel.
pub(crate) fn get(picture: &[u8], pixel: usize) -> u8 {
    picture[pixel / 2] >> (4 * (pixel % 2)) & 0xf
}

pub(crate) fn set(picture: &mut [u8], pixel: usize, level: u8) {
    let shift = 4 * (pixel % 2);
    let byte = &mut picture[pixel / 2];
    *byte = *byte & !(0xf << shift) | level << shift;
}

/// For a flashing pass over one area: in `prev`, the picture the controller takes for what the
/// panel shows, gives every pixel of the area (columns `x`, lines `y`, `width` pixels a line)
/// that is to stay as it is in `next` the level beside its own. One waveform table serves the
/// whole pass, and with the drive for unchanged pixels taken out of it (`wbf::leave_unchanged`)
/// the rest of the panel rests, while these pixels get their neighbour's waveform, which goes
/// through black and white like their own and ends at their level.
// shortcut: the neighbour's waveform, not the pixel's own (16 frames one way and 17 the other on
// this panel at room temperature), a table per area would need a second pass; upgrade if cleaned
// areas come out a shade off.
pub(crate) fn nudge(prev: &mut [u8], next: &[u8], width: usize, x: (usize, usize), y: (usize, usize)) {
    for line in y.0..y.1 {
        for pixel in line * width + x.0..line * width + x.1 {
            let level = get(next, pixel);
            if get(prev, pixel) == level {
                set(prev, pixel, level ^ 1);
            }
        }
    }
}

/// The marks of `fringe`, which `kick_lut` takes for the "previous" level: a pixel that stays
/// white beside one that turned white, and one that stays black beside one that turned black.
pub(crate) const STAYS_WHITE: u8 = 1;
pub(crate) const STAYS_BLACK: u8 = 2;

/// One bit for each of the sixteen pixels of `word` that is at `level`: the lowest of its four.
fn at_level(word: u64, level: u8) -> u64 {
    const ONES: u64 = 0x1111_1111_1111_1111;
    let differs = word ^ level as u64 * ONES;
    let differs = differs | differs >> 1;
    !(differs | differs >> 2) & ONES
}

/// Line `line` of a picture with `pitch` bytes a line, sixteen pixels at a time.
fn sixteens(picture: &[u8], pitch: usize, line: usize) -> &[[u8; 8]] {
    picture[line * pitch..(line + 1) * pitch].as_chunks().0
}

/// Notes in `rested`, the picture of the last rest, every pixel that `shown` has not white: it
/// has been dark since then, even if it is white again by the next rest (a menu that was opened
/// and closed, pages turned there and back), and `fringe` must find it as changed. Both are whole
/// lines, 16 pixels to a number.
pub(crate) fn remember(rested: &mut [u8], shown: &[u8]) {
    for (rested, shown) in rested.as_chunks_mut::<8>().0.iter_mut().zip(shown.as_chunks::<8>().0) {
        let now = u64::from_le_bytes(*shown);
        if now != u64::MAX {
            let white = at_level(now, WHITE) * 0xf;
            *rested = (u64::from_le_bytes(*rested) & white | now & !white).to_le_bytes();
        }
    }
}

/// Finds the fringe of what was taken away. Where a pixel has turned to `level` since the panel
/// last came to rest (to white: something was erased, or the page changed), the pixels beside
/// it that were at `level` and still are come out a shade off, and no waveform touches them,
/// because they do not change. From the picture `before` (at the last rest) and the picture
/// `now`, both with `pitch` bytes a line, each of the four direct neighbours (left, right,
/// above, below) of a pixel that turned to `level` gets `mark` or-ed into its place in `marks`
/// if it was at `level` and still is. Returns the lines with marks: the first, and one past
/// the last.
///
/// A line is only looked at if it or one beside it changed: a stroke of ink costs one
/// comparison of the two pictures.
// shortcut: lines are taken sixteen pixels at a time (the Nomad's 1872 are 117 of them) and what
// is left over at the end of a line is not looked at; do those pixels one by one when a panel's
// width is no multiple of 16.
// shortcut: where lines changed, each sixteen is worked out three times (for its own line and
// for the lines above and below): a page that changed all over takes 0.9 ms on a PC, some 10 ms
// on the tablet by estimate. Keep what turned for three lines at a time when that shows.
pub(crate) fn fringe(before: &[u8], now: &[u8], marks: &mut [u8], pitch: usize, level: u8, mark: u8) -> Option<(usize, usize)> {
    let lines = now.len() / pitch;
    let changed = |line: usize| line < lines && before[line * pitch..(line + 1) * pitch] != now[line * pitch..(line + 1) * pitch];
    // The pixels of a line's sixteen at `at` that have turned to `level`.
    let turned = |(before, now): (&[[u8; 8]], &[[u8; 8]]), at: usize| {
        let (before, now) = (u64::from_le_bytes(before[at]), u64::from_le_bytes(now[at]));
        if before == now { 0 } else { at_level(now, level) & !at_level(before, level) }
    };
    let row = |line: usize| (sixteens(before, pitch, line), sixteens(now, pitch, line));
    let (mut above, mut this, mut found) = (false, changed(0), None);
    for line in 0..lines {
        let below = changed(line + 1);
        if above || this || below {
            let (was, is) = row(line);
            let (up, down) = (above.then(|| row(line - 1)), below.then(|| row(line + 1)));
            let here = |at: usize| if this && at < is.len() { turned((was, is), at) } else { 0 };
            // Pixel 0 is in the lowest bits: a shift up by four moves a bit to the pixel on its right.
            let (mut left, mut mid) = (0, here(0));
            for at in 0..is.len() {
                let right = here(at + 1);
                let beside = mid << 4 | left >> 60 | mid >> 4 | right << 60 | up.map_or(0, |row| turned(row, at)) | down.map_or(0, |row| turned(row, at));
                (left, mid) = (mid, right);
                if beside == 0 {
                    continue;
                }
                let stays = beside & at_level(u64::from_le_bytes(was[at]), level) & at_level(u64::from_le_bytes(is[at]), level);
                if stays != 0 {
                    let place = &mut marks[line * pitch..(line + 1) * pitch].as_chunks_mut().0[at];
                    *place = (u64::from_le_bytes(*place) | stays * mark as u64).to_le_bytes();
                    found = Some((found.map_or(line, |(first, _)| first), line + 1));
                }
            }
        }
        (above, this) = (this, below);
    }
    found
}

/// Fills `lut` with the kick for the pixels that `fringe` marked, and returns its frames. As in
/// `chunk_lut` the "previous" level is not a level: here it is the mark, and the "next" level
/// does not matter. A pixel marked as staying white is driven towards black for `black` frames
/// and then towards white for `white` frames, which takes the fringe off it and leaves it white.
/// One marked as staying black is driven towards black for `dark` frames. Pixels without a mark
/// rest, and in the last frame all do, as at the end of every waveform of the file: a pixel
/// holds the voltage of its last frame.
// shortcut: the same frames at every temperature (the file's waveforms are three times as long at
// 0 degrees as at 25), so the kick does less on a cold panel. The file has the panel maker's own
// kick for every temperature, as the change from white to the level above it among its 32 (30 to
// 31; `wbf` keeps the even 16): at 21 to 42 degrees 1 frame towards black and 2 towards white,
// below that up to 11 pairs of one and one. Read the kick from there when the fixed one will not do.
pub(crate) fn kick_lut(black: usize, white: usize, dark: usize, lut: &mut [u32]) -> usize {
    let frames = (black + white).max(dark) + 1;
    for (frame, words) in lut.chunks_exact_mut(WORDS_PER_PHASE).take(frames).enumerate() {
        let lit = if frame < black {
            TO_BLACK
        } else if frame < black + white {
            TO_WHITE
        } else {
            0
        };
        let dim = if frame < dark { TO_BLACK } else { 0 };
        words.fill(lit << (2 * STAYS_WHITE) | dim << (2 * STAYS_BLACK));
    }
    frames
}

/// What stands in the picture of levels for a pixel on its way `from` one level to black or white:
/// every level has a drive of its own in the waveform. From black or white it is simply where the
/// pixel goes; the greys have the numbers between, 1 to 7 to white and 8 to 14 to black.
// shortcut: 14 numbers for 28 ways, so two greys next to each other share the drive of the one
// further from where they go. In the Nomad's file that is never too short, and at most 8 frames
// too long (19 below 3 degrees). Pair them by temperature if that ever leaves something to see.
fn way(from: u8, to: u8) -> u8 {
    match (from, to) {
        (BLACK | WHITE, _) => to,
        (_, WHITE) => from.div_ceil(2),
        _ => 7 + from.div_ceil(2),
    }
}

/// The level whose drive a pixel on its `way` gets, and the black or white it is heading for.
fn ends(way: u8) -> (u8, u8) {
    match way {
        BLACK => (WHITE, BLACK),
        1..=7 => (2 * way - 1, WHITE),
        8..=14 => (2 * (way - 7), BLACK),
        _ => (BLACK, WHITE),
    }
}

/// The level that a pixel is heading for, from its countdown and what the picture of levels says.
pub(crate) fn heading(countdown: u8, level: u8) -> u8 {
    if countdown == 0 { level } else { ends(level).1 }
}

/// Frames per chunk and chunks per change for a waveform of `phases` frames; the countdown has
/// four bits, and its highest value is kept for pixels that join while a chunk runs.
pub(crate) fn chunking(phases: usize) -> (usize, u8) {
    let frames = phases.div_ceil(14).max(MIN_FRAMES);
    (frames, phases.div_ceil(frames) as u8)
}

/// Fills `lut` with one chunk of the black/white waveform `du`, both in the controller's format:
/// per phase one word per "next" level, with the code for "previous" level `p` in bits
/// `2p+1:2p`. In `lut` the "previous" level is the countdown and the "next" one the `way`.
///
/// The countdown above `chunks` is that of a pixel which set off while a chunk was running. If
/// the controller is given such a pixel during that chunk (the driver does that for the pen's
/// ink), it drives it for the rest of the chunk as the waveform's first frame would, and the
/// whole waveform follows: the pixel starts within a frame, for up to `frames` frames of drive
/// more than the waveform has.
pub(crate) fn chunk_lut(du: &[u32], frames: usize, chunks: u8, lut: &mut [u32]) {
    lut.fill(0);
    for (frame, words) in lut.chunks_exact_mut(WORDS_PER_PHASE).take(frames).enumerate() {
        for countdown in 1..=chunks as usize + 1 {
            let phase = if countdown > chunks as usize { 0 } else { (chunks as usize - countdown) * frames + frame };
            // The last chunk may reach past the end of the waveform: no drive there.
            let Some(du) = du.get(phase * WORDS_PER_PHASE..(phase + 1) * WORDS_PER_PHASE) else { continue };
            for (way, word) in words.iter_mut().enumerate() {
                let (from, to) = ends(way as u8);
                *word |= (du[to as usize] >> (2 * from) & 3) << (2 * countdown);
            }
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Start {
    /// The pixel shows what is wanted.
    Rests,
    /// Countdown set; `shown` now holds the pixel's `way` to black or white.
    Fast,
    /// The pixel needs a pass with the 16-grey waveform: it shows the draft of the grey that is
    /// wanted, or may not show one.
    Slow,
}

/// Decides what happens to a `pixel` without a countdown. Where no `draft` is allowed, a grey
/// waits for its pass without showing black or white first.
pub(crate) fn start(countdown: &mut [u8], shown: &mut [u8], wanted: &[u8], pixel: usize, chunks: u8, draft: bool) -> Start {
    let (from, to) = (get(shown, pixel), get(wanted, pixel));
    if from == to {
        return Start::Rests;
    }
    if !draft && to != BLACK && to != WHITE {
        return Start::Slow;
    }
    let draft = if to < INK { BLACK } else { WHITE };
    if from == draft {
        return Start::Slow;
    }
    set(shown, pixel, way(from, draft));
    set(countdown, pixel, chunks);
    Start::Fast
}

/// Steps the countdowns after a chunk, in columns `x.0..x.1` of lines `y.0..y.1` of pictures
/// with `pitch` bytes per line. A pixel that arrives and is wanted differently by now sets off
/// again at once; `draft` tells whether it may show a draft. Returns how many pixels are still
/// on their way, whether one needs a pass, and whether one of those may not show a draft.
///
/// Sixteen pixels in a step. A countdown is four bits, so sixteen of them are one number of
/// 64 bits (read from where such a number may lie, see `still`), and:
///
/// - the number is zero where no pixel is on its way, which is most of the picture;
/// - `counting` has the lowest bit of each countdown that is not zero (the four bits or-ed
///   down onto it), and taking it off the number steps all sixteen at once: no countdown
///   borrows from its neighbour, because only those that are at least one are stepped;
/// - a countdown that was counting and is zero now has arrived: only those pixels are looked
///   at one by one.
///
/// The bytes of a line before and after its whole numbers, and all of a picture that does not
/// start where a number may lie (the driver's does), are stepped the same way a byte at a time.
pub(crate) fn advance(
    countdown: &mut [u8],
    shown: &mut [u8],
    wanted: &[u8],
    pitch: usize,
    x: (usize, usize),
    y: (usize, usize),
    chunks: u8,
    draft: impl Fn(usize) -> bool,
) -> (usize, bool, bool) {
    const LOWEST: u64 = 0x1111_1111_1111_1111;
    let counting = |countdowns: u64| {
        let pairs = countdowns | countdowns >> 1;
        (pairs | pairs >> 2) & LOWEST
    };
    // A number of countdowns after the step, how many of them go on, and those that arrived.
    let step = |countdowns: u64| {
        let stepping = counting(countdowns);
        let stepped = countdowns - stepping;
        let arrived = stepping & !counting(stepped);
        (stepped, (stepping.count_ones() - arrived.count_ones()) as usize, arrived)
    };
    let (mut running, mut slow, mut bare) = (0, false, false);
    // Sends on the pixels that `arrived` in a number, which has the pixels from `first` on.
    let mut land = |countdown: &mut [u8], shown: &mut [u8], first: usize, mut arrived: u64| {
        while arrived != 0 {
            let pixel = first + arrived.trailing_zeros() as usize / 4;
            arrived &= arrived - 1;
            let level = ends(get(shown, pixel)).1;
            set(shown, pixel, level);
            let draft = draft(pixel);
            match start(countdown, shown, wanted, pixel, chunks, draft) {
                Start::Fast => running += 1,
                Start::Slow => (slow, bare) = (true, bare || !draft),
                Start::Rests => {}
            }
        }
    };
    let fits = countdown.as_ptr().align_offset(8) == 0;
    let mut going = 0;
    for line in y.0..y.1 {
        let (from, to) = (line * pitch + x.0 / 2, line * pitch + x.1.div_ceil(2));
        // Where the line's whole numbers start and end; nowhere, if none may be read.
        let first = if fits { from.next_multiple_of(8).min(to) } else { to };
        let last = (to - to % 8).max(first);
        for byte in (from..first).chain(last..to) {
            let (stepped, more, arrived) = step(countdown[byte] as u64);
            countdown[byte] = stepped as u8;
            going += more;
            land(countdown, shown, 2 * byte, arrived);
        }
        for byte in (first..last).step_by(8) {
            let place = &mut countdown[byte..byte + 8];
            // SAFETY: `place` is eight bytes inside `countdown` (the slice above), at a multiple
            // of eight from its start, which is where a number of 64 bits may lie (`fits`).
            let word = u64::from_le(unsafe { place.as_ptr().cast::<u64>().read() });
            if word == 0 {
                continue;
            }
            let (stepped, more, arrived) = step(word);
            // SAFETY: As for the read.
            unsafe { place.as_mut_ptr().cast::<u64>().write(stepped.to_le()) };
            going += more;
            if arrived != 0 {
                land(countdown, shown, 2 * byte, arrived);
            }
        }
    }
    (going + running, slow, bare)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_sizes() {
        // Waveform lengths of the Nomad's file: 25 degrees, 21 degrees, 0 degrees, 43 degrees.
        assert_eq!([22, 25, 73, 12].map(chunking), [(2, 11), (2, 13), (6, 13), (2, 6)]);
    }

    #[test]
    fn nibbles() {
        let mut picture = [0xffu8; 2];
        set(&mut picture, 2, 3);
        set(&mut picture, 1, 0);
        assert_eq!(picture, [0x0f, 0xf3]);
        assert_eq!([0, 1, 2, 3].map(|p| get(&picture, p)), [15, 0, 3, 15]);
    }

    /// Plays the role of the controller for a four-pixel panel and records the drive codes each
    /// pixel gets while pixels are redrawn at awkward moments.
    #[test]
    fn every_pixel_gets_whole_waveforms() {
        // A waveform of 5 phases: 4 frames of drive (code 1 to black, 2 to white), then rest.
        const PHASES: usize = 5;
        let mut du = [0u32; PHASES * WORDS_PER_PHASE];
        for phase in 0..PHASES - 1 {
            du[phase * WORDS_PER_PHASE + BLACK as usize] = 1 << (2 * WHITE);
            du[phase * WORDS_PER_PHASE + WHITE as usize] = 2 << (2 * BLACK);
        }
        let (frames, chunks) = chunking(PHASES);
        assert_eq!((frames, chunks), (2, 3));
        let mut lut = [0u32; 2 * WORDS_PER_PHASE];
        chunk_lut(&du, frames, chunks, &mut lut);

        // The pictures, and the two things the screen driver keeps about them.
        struct Panel {
            countdown: [u8; 2],
            shown: [u8; 2],
            wanted: [u8; 2],
            running: usize,
            slow: bool,
            chunks: u8,
            /// The controller is running a chunk with the pictures as they were at its start.
            flying: bool,
        }
        impl Panel {
            /// What the screen driver does when a pixel is redrawn.
            fn draw(&mut self, pixel: usize, level: u8) {
                set(&mut self.wanted, pixel, level);
                if get(&self.countdown, pixel) == 0 {
                    match start(&mut self.countdown, &mut self.shown, &self.wanted, pixel, self.chunks + self.flying as u8, true) {
                        Start::Fast => self.running += 1,
                        Start::Slow => self.slow = true,
                        Start::Rests => {}
                    }
                }
            }
        }
        let mut p = Panel { countdown: [0; 2], shown: [0xff; 2], wanted: [0xff; 2], running: 0, slow: false, chunks, flying: false };
        let mut codes: [Vec<u32>; 4] = Default::default();
        for chunk in 0..14 {
            match chunk {
                0 => p.draw(0, BLACK),
                1 => {
                    p.draw(0, WHITE); // changes its mind half-way
                    p.draw(1, BLACK); // joins while pixel 0 is busy
                    p.draw(2, 8); // a grey: drawn black for now
                    p.draw(3, BLACK);
                }
                2 => p.draw(3, WHITE), // there ...
                3 => p.draw(3, BLACK), // ... and back before it arrived
                8 => {
                    assert!(p.slow); // pixel 2 has arrived at its draft
                    p.slow = false;
                    p.draw(0, 12); // a light grey on white: nothing to draft
                    assert!(p.slow);
                    p.draw(1, 12); // a light grey on black: drawn white for now
                }
                _ => {}
            }
            // The controller works on copies made when the chunk starts.
            let (countdown, shown) = (p.countdown, p.shown);
            p.flying = true;
            if chunk == 9 {
                p.draw(3, WHITE); // drawn while the chunk runs: starts with the next one
            }
            for frame in 0..frames {
                for (pixel, codes) in codes.iter_mut().enumerate() {
                    let word = lut[frame * WORDS_PER_PHASE + get(&shown, pixel) as usize];
                    codes.push(word >> (2 * get(&countdown, pixel)) & 3);
                }
            }
            p.flying = false;
            let counted = (0..4).filter(|&pixel| get(&p.countdown, pixel) != 0).count();
            assert_eq!(p.running, counted, "chunk {chunk}");
            let (running, slow, _) = advance(&mut p.countdown, &mut p.shown, &p.wanted, 2, (0, 4), (0, 1), chunks, |_| true);
            p.running = running;
            p.slow |= slow;
        }
        let Panel { countdown, shown, wanted, running, slow, .. } = p;
        let drive = |codes: &[u32]| codes.iter().copied().filter(|&c| c != 0).collect::<Vec<_>>();
        assert_eq!(running, 0);
        assert_eq!(drive(&codes[0]), [1, 1, 1, 1, 2, 2, 2, 2]); // to black completely, then back
        assert_eq!(&codes[0][..12], [1, 1, 1, 1, 0, 0, 2, 2, 2, 2, 0, 0]);
        assert_eq!(&codes[1][..8], [0, 0, 1, 1, 1, 1, 0, 0]); // one chunk later, same waveform
        assert_eq!(drive(&codes[1]), [1, 1, 1, 1, 2, 2, 2, 2]);
        assert_eq!(drive(&codes[2]), [1, 1, 1, 1]);
        assert_eq!(drive(&codes[3]), [1, 1, 1, 1, 2, 2, 2, 2]); // black once, although wanted white in between
        assert_eq!(&codes[3][18..24], [0, 0, 2, 2, 2, 2]); // nothing in chunk 9, all of it from chunk 10 on
        assert!(slow);
        assert_eq!(shown, [0xff, 0xf0]); // the drafts of
        assert_eq!(wanted, [0xcc, 0xf8]); // these
        assert_eq!(countdown, [0, 0]);
    }

    #[test]
    fn ink_that_joins_a_running_chunk_is_driven_at_once() {
        // The waveform of the test above: 4 frames of drive, then rest.
        let mut du = [0u32; 5 * WORDS_PER_PHASE];
        for phase in 0..4 {
            du[phase * WORDS_PER_PHASE + BLACK as usize] = 1 << (2 * WHITE);
            du[phase * WORDS_PER_PHASE + WHITE as usize] = 2 << (2 * BLACK);
        }
        let (frames, chunks) = chunking(5);
        let mut lut = [0u32; 2 * WORDS_PER_PHASE];
        chunk_lut(&du, frames, chunks, &mut lut);
        let code = |frame: usize, countdown: &[u8], shown: &[u8], pixel: usize| lut[frame * WORDS_PER_PHASE + get(shown, pixel) as usize] >> (2 * get(countdown, pixel)) & 3;
        // A chunk is running. Pixel 0 is to be black: it sets off with one chunk more to count.
        let (mut countdown, mut shown, wanted) = ([0u8; 1], [0xffu8; 1], [0xf0u8; 1]);
        assert_eq!(start(&mut countdown, &mut shown, &wanted, 0, chunks + 1, true), Start::Fast);
        // The controller gets its level before its countdown, and may read in between: no drive.
        assert_eq!((code(1, &[0], &shown, 0), code(0, &[0], &shown, 0)), (0, 0));
        // It is given the pixel before the chunk's second frame; the first saw the old pictures.
        let mut codes = vec![0, code(1, &countdown, &shown, 0)];
        // The neighbour in the same byte rests at white and is left alone.
        assert_eq!(code(1, &countdown, &shown, 1), 0);
        while advance(&mut countdown, &mut shown, &wanted, 1, (0, 2), (0, 1), chunks, |_| true).0 > 0 {
            codes.extend((0..frames).map(|frame| code(frame, &countdown, &shown, 0)));
        }
        // Driven from the frame it joined in, then the whole waveform: one frame more than that has.
        assert_eq!(codes, [0, 1, 1, 1, 1, 1, 0, 0]);
    }

    /// A picture that goes away: its greys have to go with its black, not at the next pass.
    #[test]
    fn a_grey_sets_off_at_once_with_the_drive_of_its_own_level() {
        // A waveform of 8 phases: on the way to white, the lighter a pixel is the longer it goes
        // towards black first; on the way to black, the darker it is the later it sets off.
        const PHASES: usize = 8;
        let drive = |from: u8, to: u8, phase: usize| match (phase, to) {
            (7.., _) => 0,
            (_, WHITE) => if phase < from as usize / 3 { TO_BLACK } else { TO_WHITE },
            _ => if phase < (WHITE - from) as usize / 3 { 0 } else { TO_BLACK },
        };
        let mut du = [0u32; PHASES * WORDS_PER_PHASE];
        for (phase, words) in du.chunks_exact_mut(WORDS_PER_PHASE).enumerate() {
            for from in 0..16 {
                words[WHITE as usize] |= drive(from, WHITE, phase) << (2 * from);
                words[BLACK as usize] |= drive(from, BLACK, phase) << (2 * from);
            }
        }
        let (frames, chunks) = chunking(PHASES);
        let mut lut = [0u32; 2 * WORDS_PER_PHASE];
        chunk_lut(&du, frames, chunks, &mut lut);
        // Two greys share a drive: that of the one further from where they go.
        for (from, to, like) in (1..15).flat_map(|grey| [(grey, WHITE, (grey - 1) | 1), (grey, BLACK, (grey + 1) & !1)]) {
            let (mut countdown, mut shown, wanted) = ([0u8; 1], [0xf0 | from], [0xf0 | to]);
            assert_eq!(start(&mut countdown, &mut shown, &wanted, 0, chunks, true), Start::Fast, "{from} to {to}");
            assert_eq!(heading(get(&countdown, 0), get(&shown, 0)), to, "{from} to {to}");
            let mut codes = vec![];
            loop {
                codes.extend((0..frames).map(|frame| lut[frame * WORDS_PER_PHASE + get(&shown, 0) as usize] >> (2 * get(&countdown, 0)) & 3));
                let (running, slow, _) = advance(&mut countdown, &mut shown, &wanted, 1, (0, 2), (0, 1), chunks, |_| true);
                assert!(!slow, "{from} to {to}: nothing is left for a pass");
                if running == 0 {
                    break;
                }
            }
            assert_eq!(codes, (0..PHASES).map(|phase| drive(like, to, phase)).collect::<Vec<_>>(), "{from} to {to}");
            assert_eq!(shown, wanted, "{from} to {to}");
        }
        // To another grey: its draft at once, and the grey itself at the next pass.
        let (mut countdown, mut shown, wanted) = ([0u8; 1], [0xf8u8; 1], [0xfcu8; 1]);
        assert_eq!(start(&mut countdown, &mut shown, &wanted, 0, 1, true), Start::Fast);
        assert_eq!(advance(&mut countdown, &mut shown, &wanted, 1, (0, 2), (0, 1), 1, |_| true), (0, true, false));
        assert_eq!(shown, [0xff]);
    }

    #[test]
    fn an_area_to_clean_looks_changed_and_nothing_else_does() {
        // Four pixels a line, three lines; white but for a black and a grey pixel in line 1.
        let mut next = [0xffu8; 6];
        set(&mut next, 5, BLACK);
        set(&mut next, 6, 8);
        let mut prev = next;
        set(&mut prev, 7, BLACK); // this one changes anyway: black to white
        nudge(&mut prev, &next, 4, (1, 4), (1, 2));
        // Line 1, columns 1 to 3: each stays where it is going and starts one level beside it.
        assert_eq!([4, 5, 6, 7].map(|pixel| get(&prev, pixel)), [WHITE, 1, 9, BLACK]);
        // The lines above and below and column 0 rest.
        assert_eq!((prev[0], prev[1], prev[4], prev[5]), (0xff, 0xff, 0xff, 0xff));
    }

    #[test]
    fn a_grey_without_a_draft_waits_as_it_is() {
        let (mut countdown, mut shown, mut wanted) = ([0u8; 1], [0xffu8; 1], [0xffu8; 1]);
        set(&mut wanted, 0, 8);
        set(&mut wanted, 1, BLACK);
        assert!(matches!(start(&mut countdown, &mut shown, &wanted, 0, 3, false), Start::Slow));
        assert_eq!((countdown, shown), ([0], [0xff]), "nothing drawn, nothing counted");
        // Black and white are no drafts: they go at once either way.
        assert!(matches!(start(&mut countdown, &mut shown, &wanted, 1, 3, false), Start::Fast));
        // With a draft the grey sets off as black or white.
        assert!(matches!(start(&mut countdown, &mut shown, &wanted, 0, 3, true), Start::Fast));
        assert_eq!(get(&shown, 0), BLACK);
        // A pixel that arrives at black while a grey without a draft is wanted says so.
        let (mut countdown, mut shown) = ([0x01u8; 1], [0xf0u8; 1]);
        assert_eq!(advance(&mut countdown, &mut shown, &wanted, 1, (0, 2), (0, 1), 3, |_| false), (0, true, true));
        let (mut countdown, mut shown) = ([0x01u8; 1], [0xf0u8; 1]);
        assert_eq!(advance(&mut countdown, &mut shown, &wanted, 1, (0, 2), (0, 1), 3, |_| true), (0, true, false));
    }

    #[test]
    fn four_greys_looks_only_at_what_changes() {
        assert!(four_greys(&[0x37, 0x00, 0xff], &[0x37, 0x5a, 0x0f]));
        assert!(!four_greys(&[0x00], &[0x57])); // 7 is none of the four
        assert!(!four_greys(&[0x00], &[0x65]));
    }

    /// The pixels of a picture that have `mark`.
    fn marked(marks: &[u8], mark: u8) -> Vec<usize> {
        (0..2 * marks.len()).filter(|&pixel| get(marks, pixel) == mark).collect()
    }

    /// `fringe` for white on pictures of 16 pixels a line: the marked pixels and the lines.
    fn white_fringe(before: &[u8], now: &[u8]) -> (Vec<usize>, Option<(usize, usize)>) {
        let mut marks = vec![0u8; now.len()];
        let lines = fringe(before, now, &mut marks, 8, WHITE, STAYS_WHITE);
        assert!(marks.iter().all(|byte| byte & 0xee == 0), "nothing but the mark is written");
        (marked(&marks, STAYS_WHITE), lines)
    }

    #[test]
    fn white_beside_what_was_erased_is_marked() {
        // Three lines of 16 pixels. Pixel 5 of line 1 (an odd one: the high half of its byte) is
        // erased; the pixel above it is black and stays so.
        let mut before = [0xffu8; 24];
        set(&mut before, 16 + 5, BLACK);
        set(&mut before, 5, BLACK);
        let mut now = before;
        set(&mut now, 16 + 5, WHITE);
        // Left, right and below; not above (black), not the erased pixel itself.
        assert_eq!(white_fringe(&before, &now), (vec![16 + 4, 16 + 6, 32 + 5], Some((1, 3))));
        // The same for an even pixel, the low half of a byte.
        let (mut before, mut now) = ([0xffu8; 24], [0xffu8; 24]);
        set(&mut before, 16 + 4, 3);
        set(&mut now, 16 + 4, WHITE);
        assert_eq!(white_fringe(&before, &now), (vec![4, 16 + 3, 16 + 5, 32 + 4], Some((0, 3))));
    }

    #[test]
    fn the_fringe_stops_at_the_edges() {
        // The four corners of a picture of 16 by 3 pixels are erased: two neighbours each, and
        // none on the far side of the picture or at the other end of the next line.
        let mut before = [0xffu8; 24];
        for corner in [0, 15, 32, 47] {
            set(&mut before, corner, BLACK);
        }
        assert_eq!(white_fringe(&before, &[0xff; 24]), (vec![1, 14, 16, 31, 33, 46], Some((0, 3))));
        // Two sixteens a line, 32 pixels: the neighbour in the other sixteen is found, both ways
        // (pixel 15 ends the first of line 0, pixel 48 starts the second of line 1).
        let (mut before, mut marks) = ([0xffu8; 32], [0u8; 32]);
        set(&mut before, 15, BLACK);
        set(&mut before, 48, BLACK);
        assert_eq!(fringe(&before, &[0xff; 32], &mut marks, 16, WHITE, STAYS_WHITE), Some((0, 2)));
        // Left, right, and the one below 15 that is also the one left of 48; above 48 is 16.
        assert_eq!(marked(&marks, STAYS_WHITE), [14, 16, 47, 49]);
    }

    #[test]
    fn white_between_two_erased_pixels_is_marked_once() {
        let mut before = [0xffu8; 8];
        set(&mut before, 6, BLACK);
        set(&mut before, 8, 9);
        // 7 has an erased pixel on either side; 6 and 8 turned white themselves.
        assert_eq!(white_fringe(&before, &[0xff; 8]), (vec![5, 7, 9], Some((0, 1))));
        // Two erased pixels side by side mark only the white around the pair.
        let mut before = [0xffu8; 8];
        set(&mut before, 6, BLACK);
        set(&mut before, 7, BLACK);
        assert_eq!(white_fringe(&before, &[0xff; 8]).0, [5, 8]);
    }

    #[test]
    fn what_came_and_went_between_two_rests_is_remembered() {
        let white = [0xffu8; 24];
        let mut menu = white;
        set(&mut menu, 17, BLACK);
        set(&mut menu, 30, 5);
        let mut rested = white;
        let (marks, _) = white_fringe(&rested, &white);
        assert!(marks.is_empty(), "without the memory nothing seems to have happened");
        remember(&mut rested, &menu);
        remember(&mut rested, &white);
        assert_eq!(rested, menu, "white takes nothing back");
        let (marks, _) = white_fringe(&rested, &white);
        assert!(marks.contains(&16) && marks.contains(&18) && marks.contains(&29) && marks.contains(&31), "{marks:?}");
        assert!(!marks.contains(&17), "the pixel itself was driven all the way");
    }

    #[test]
    fn nothing_is_marked_unless_something_turned_white() {
        let mut page = [0xffu8; 24];
        set(&mut page, 20, BLACK);
        set(&mut page, 21, 7);
        assert_eq!(white_fringe(&page, &page), (vec![], None));
        // The pen writes: white turns black, and nothing turns white.
        let mut inked = page;
        for pixel in [3, 4, 19, 22, 35, 36] {
            set(&mut inked, pixel, BLACK);
        }
        assert_eq!(white_fringe(&page, &inked), (vec![], None));
        // A grey takes the place of ink, and white turns grey.
        let mut greyed = page;
        set(&mut greyed, 20, 12);
        set(&mut greyed, 4, 14);
        assert_eq!(white_fringe(&page, &greyed), (vec![], None));
        // A neighbour that is drawn on while the pixel beside it is erased is not kept white.
        let mut swapped = page;
        set(&mut swapped, 20, WHITE);
        set(&mut swapped, 19, BLACK);
        assert_eq!(white_fringe(&page, &swapped), (vec![4, 36], Some((0, 3))));
    }

    #[test]
    fn black_beside_new_black_is_marked_with_its_own_mark() {
        let (mut before, mut marks) = ([0xffu8; 8], [0u8; 8]);
        set(&mut before, 4, BLACK);
        let mut now = before;
        set(&mut now, 5, BLACK);
        set(&mut now, 9, BLACK);
        assert_eq!(fringe(&before, &now, &mut marks, 8, BLACK, STAYS_BLACK), Some((0, 1)));
        assert_eq!(marked(&marks, STAYS_BLACK), [4]);
        // Both kinds of mark live in one picture.
        set(&mut now, 12, 5);
        set(&mut before, 12, 5);
        set(&mut before, 13, 5);
        assert_eq!(fringe(&before, &now, &mut marks, 8, WHITE, STAYS_WHITE), Some((0, 1)));
        assert_eq!((marked(&marks, STAYS_BLACK), marked(&marks, STAYS_WHITE)), (vec![4], vec![14]));
    }

    /// Numbers that look random, the same on every run.
    fn noise(seed: &mut u64) -> u64 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *seed >> 33
    }

    #[test]
    fn the_fringe_is_what_a_look_at_every_pixel_finds() {
        // 48 pixels a line, 9 lines, mostly white and black with some greys; a third of the
        // lines do not change.
        let (width, lines, mut seed) = (48, 9, 1);
        for round in 0..200 {
            let level = |seed: &mut u64| [WHITE, WHITE, WHITE, BLACK, BLACK, 14, 1, 8][noise(seed) as usize % 8];
            let before: Vec<u8> = (0..width * lines / 2).map(|_| level(&mut seed) | level(&mut seed) << 4).collect();
            let mut now = before.clone();
            for pixel in 0..width * lines {
                if (pixel / width) % 3 != round % 3 && noise(&mut seed) % 4 == 0 {
                    set(&mut now, pixel, level(&mut seed));
                }
            }
            for (level, mark) in [(WHITE, STAYS_WHITE), (BLACK, STAYS_BLACK)] {
                let turned = |pixel: usize| get(&now, pixel) == level && get(&before, pixel) != level;
                let expected: Vec<usize> = (0..width * lines)
                    .filter(|&pixel| {
                        let (column, line) = (pixel % width, pixel / width);
                        get(&now, pixel) == level
                            && get(&before, pixel) == level
                            && (column > 0 && turned(pixel - 1)
                                || column + 1 < width && turned(pixel + 1)
                                || line > 0 && turned(pixel - width)
                                || line + 1 < lines && turned(pixel + width))
                    })
                    .collect();
                let mut marks = vec![0u8; now.len()];
                let found = fringe(&before, &now, &mut marks, width / 2, level, mark);
                assert_eq!(marked(&marks, mark), expected, "round {round}, level {level}");
                assert_eq!(found, expected.first().map(|first| (first / width, expected[expected.len() - 1] / width + 1)));
            }
        }
    }

    /// Plays the controller for the kick: the codes a pixel with `mark` gets, frame by frame,
    /// whatever its "next" level.
    fn kicked(lut: &[u32], frames: usize, mark: u8) -> Vec<u32> {
        let codes = |next: usize| (0..frames).map(|frame| lut[frame * WORDS_PER_PHASE + next] >> (2 * mark) & 3).collect::<Vec<_>>();
        for next in 1..WORDS_PER_PHASE {
            assert_eq!(codes(next), codes(0), "next level {next}");
        }
        codes(0)
    }

    #[test]
    fn the_kick_drives_marked_pixels_and_no_others() {
        let mut lut = [u32::MAX; 16 * WORDS_PER_PHASE];
        // One frame towards black, four towards white, and a frame of rest.
        assert_eq!(kick_lut(1, 4, 0, &mut lut), 6);
        assert_eq!(kicked(&lut, 6, STAYS_WHITE), [TO_BLACK, TO_WHITE, TO_WHITE, TO_WHITE, TO_WHITE, 0]);
        for mark in (0..16).filter(|&mark| mark != STAYS_WHITE) {
            assert_eq!(kicked(&lut, 6, mark), [0; 6], "mark {mark}");
        }
        assert!(lut[6 * WORDS_PER_PHASE..].iter().all(|&word| word == u32::MAX), "nothing written past the kick");
        // With the kick for black: two frames towards black, at rest while the other goes on.
        assert_eq!(kick_lut(2, 3, 2, &mut lut), 6);
        assert_eq!(kicked(&lut, 6, STAYS_WHITE), [TO_BLACK, TO_BLACK, TO_WHITE, TO_WHITE, TO_WHITE, 0]);
        assert_eq!(kicked(&lut, 6, STAYS_BLACK), [TO_BLACK, TO_BLACK, 0, 0, 0, 0]);
        assert_eq!(kicked(&lut, 6, 0), [0; 6]);
        assert_eq!(kicked(&lut, 6, 3), [0; 6]);
        // The kick for black alone, and none at all: a frame of rest.
        assert_eq!(kick_lut(0, 0, 3, &mut lut), 4);
        assert_eq!((kicked(&lut, 4, STAYS_BLACK), kicked(&lut, 4, STAYS_WHITE)), (vec![TO_BLACK, TO_BLACK, TO_BLACK, 0], vec![0; 4]));
        assert_eq!(kick_lut(0, 0, 0, &mut lut), 1);
        assert!(lut[..WORDS_PER_PHASE].iter().all(|&word| word == 0));
    }

    /// From the pictures to the drive: what each pixel of a small panel gets when ink is erased.
    #[test]
    fn erasing_kicks_the_white_around_it_and_writing_kicks_nothing() {
        let page = [0xffu8; 16];
        let mut written = page;
        for pixel in [16 + 7, 16 + 8] {
            set(&mut written, pixel, BLACK);
        }
        let mut lut = [0u32; 6 * WORDS_PER_PHASE];
        let frames = kick_lut(1, 4, 0, &mut lut);
        let drive = |before: &[u8], now: &[u8]| {
            let mut marks = [0u8; 16];
            fringe(before, now, &mut marks, 8, WHITE, STAYS_WHITE);
            // The controller: the marks are its "previous" picture, the picture shown its "next".
            let codes = |pixel: usize| (0..frames).map(|frame| lut[frame * WORDS_PER_PHASE + get(now, pixel) as usize] >> (2 * get(&marks, pixel)) & 3).collect::<Vec<_>>();
            (0..32).filter(|&pixel| codes(pixel) != [0; 6]).map(|pixel| (pixel, codes(pixel))).collect::<Vec<_>>()
        };
        assert_eq!(drive(&page, &written), []);
        let kick = vec![TO_BLACK, TO_WHITE, TO_WHITE, TO_WHITE, TO_WHITE, 0];
        assert_eq!(drive(&written, &page), [7, 8, 16 + 6, 16 + 9].map(|pixel| (pixel, kick.clone())));
    }

    /// The codes of the kick are the file's: on a real file when `WBF_FILE` is set, the first
    /// frame of the black/white waveform drives white to black and black to white with them.
    #[test]
    fn real_file_agrees_on_the_drive_codes() {
        let Ok(file) = std::env::var("WBF_FILE") else { return };
        let data = std::fs::read(file).unwrap();
        let waveforms = wbf::Wbf::new(&data).unwrap();
        let mut lut = vec![0u32; 256 * WORDS_PER_PHASE];
        for temp in 0..waveforms.temp_ranges() {
            waveforms.ebc_lut(wbf::mode::DU, temp, &mut lut).unwrap();
            assert_eq!(lut[BLACK as usize] >> (2 * WHITE) & 3, TO_BLACK, "range {temp}");
            assert_eq!(lut[WHITE as usize] >> (2 * BLACK) & 3, TO_WHITE, "range {temp}");
        }
    }

    /// How long `fringe` takes on the Nomad's picture (shown with `--nocapture`; build with `-O`).
    #[test]
fn a_label_is_laid_on_the_page_and_the_rest_of_the_page_stays() {
    // 8 pixels a line (4 bytes), 5 lines; the page is all dark grey.
    let mut page = [0x33u8; 20];
    // Nothing but white: nothing is laid on.
    assert!(!overlay(&mut page, &[0xff; 20], 4) && page == [0x33; 20]);
    // A label on lines 1 to 2, bytes 1 to 2: its box goes on whole, white inside it too.
    let mut over = [0xffu8; 20];
    (over[5], over[10]) = (0x0f, 0xf0);
    assert!(overlay(&mut page, &over, 4));
    assert_eq!(page, [0x33, 0x33, 0x33, 0x33, 0x33, 0x0f, 0xff, 0x33, 0x33, 0xff, 0xf0, 0x33, 0x33, 0x33, 0x33, 0x33, 0x33, 0x33, 0x33, 0x33]);
}

#[test]
    fn fringe_speed() {
        let (pitch, lines, mut seed) = (936, 1404, 7);
        // A page of text, roughly: runs of black on white in every third line.
        let mut page = vec![0xffu8; pitch * lines];
        for line in (0..lines).filter(|line| line % 3 != 0) {
            let mut pixel = line * 2 * pitch + noise(&mut seed) as usize % 40;
            while pixel + 12 < (line + 1) * 2 * pitch {
                (pixel..pixel + 1 + noise(&mut seed) as usize % 5).for_each(|pixel| set(&mut page, pixel, BLACK));
                pixel += 6 + noise(&mut seed) as usize % 20;
            }
        }
        let blank = vec![0xffu8; pitch * lines];
        // A word rubbed out: 300 by 60 pixels of the page turn white.
        let mut rubbed = page.clone();
        for line in 600..660 {
            rubbed[line * pitch + 300..line * pitch + 450].fill(0xff);
        }
        let mut marks = vec![0u8; pitch * lines];
        for (name, before, now) in [("ink written", &blank, &page), ("a word erased", &page, &rubbed), ("the whole page erased", &page, &blank), ("nothing", &page, &page)] {
            marks.fill(0);
            let start = std::time::Instant::now();
            let mut found = None;
            for _ in 0..20 {
                found = fringe(before, now, &mut marks, pitch, WHITE, STAYS_WHITE);
            }
            let took = start.elapsed() / 20;
            println!("{name}: {took:?}, lines {found:?}, {} pixels marked", marked(&marks, STAYS_WHITE).len());
        }
    }

    /// Numbers that look random and are the same on every run, and pictures made of them.
    struct Dice(u64);
    impl Dice {
        fn below(&mut self, most: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % most.max(1) as u64) as usize
        }

        /// `length` bytes that start `off` bytes after a place where a number of 64 bits may
        /// lie (they are `bytes(..)[range]`); each half of a byte is one of `levels`.
        fn picture(&mut self, length: usize, off: usize, levels: &[u8]) -> (Vec<u64>, core::ops::Range<usize>) {
            let mut words = vec![0u64; (length + off).div_ceil(8) + 1];
            bytes(&mut words).iter_mut().for_each(|byte| *byte = levels[self.below(levels.len())] | levels[self.below(levels.len())] << 4);
            (words, off..off + length)
        }
    }

    fn bytes(words: &mut [u64]) -> &mut [u8] {
        // SAFETY: A number of 64 bits is eight bytes, and a byte may lie anywhere.
        unsafe { words.align_to_mut::<u8>().1 }
    }

    /// `advance` as it was before it took sixteen pixels in a step: what it is held to.
    fn advance_one_by_one(
        countdown: &mut [u8],
        shown: &mut [u8],
        wanted: &[u8],
        pitch: usize,
        x: (usize, usize),
        y: (usize, usize),
        chunks: u8,
        draft: impl Fn(usize) -> bool,
    ) -> (usize, bool, bool) {
        let (mut running, mut slow, mut bare) = (0, false, false);
        for line in y.0..y.1 {
            for byte in line * pitch + x.0 / 2..line * pitch + x.1.div_ceil(2) {
                if countdown[byte] == 0 {
                    continue;
                }
                for pixel in [2 * byte, 2 * byte + 1] {
                    let left = get(countdown, pixel);
                    if left == 0 {
                        continue;
                    }
                    set(countdown, pixel, left - 1);
                    if left > 1 {
                        running += 1;
                        continue;
                    }
                    let level = ends(get(shown, pixel)).1;
                    set(shown, pixel, level);
                    let draft = draft(pixel);
                    match start(countdown, shown, wanted, pixel, chunks, draft) {
                        Start::Fast => running += 1,
                        Start::Slow => (slow, bare) = (true, bare || !draft),
                        Start::Rests => {}
                    }
                }
            }
        }
        (running, slow, bare)
    }

    #[test]
    fn sixteen_countdowns_in_a_step_are_stepped_as_one_by_one() {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        for round in 0..6000 {
            // Lines of every length around the eight bytes of a number, also none and one byte.
            let (pitch, lines) = (1 + dice.below(40), 1 + dice.below(6));
            // Nothing on its way, a few pixels, most pixels; many about to arrive.
            let counts: &[u8] = [&[0][..], &[0, 0, 0, 0, 0, 0, 1, 8], &[0, 1, 2, 3, 4, 8, 12, 13, 14, 15], &[1, 1, 1, 2, 0]][round % 4];
            // Two rounds of three start where a number may lie, the third wherever.
            let off = [0, 0, dice.below(8)][round % 3];
            let (mut countdown, part) = dice.picture(pitch * lines, off, counts);
            let (mut shown, _) = dice.picture(pitch * lines, 0, &[0, 15, 15, 0, 3, 8]);
            let (mut wanted, _) = dice.picture(pitch * lines, 0, &[0, 15, 15, 0, 3, 12]);
            let (countdown, shown, wanted) = (&mut bytes(&mut countdown)[part], &mut bytes(&mut shown)[..pitch * lines], &bytes(&mut wanted)[..pitch * lines]);
            // Any rectangle, also an empty one and a single pixel.
            let (left, top) = (dice.below(2 * pitch), dice.below(lines));
            let (x, y) = ((left, left + dice.below(2 * pitch - left + 1)), (top, top + dice.below(lines - top + 1)));
            let (chunks, drafts) = (1 + dice.below(13) as u8, dice.below(3));
            let draft = |pixel: usize| drafts == 0 || drafts == 1 && pixel % 3 == 0;
            let (mut slow_countdown, mut slow_shown) = (countdown.to_vec(), shown.to_vec());
            let slow = advance_one_by_one(&mut slow_countdown, &mut slow_shown, wanted, pitch, x, y, chunks, draft);
            let wide = advance(countdown, shown, wanted, pitch, x, y, chunks, draft);
            assert_eq!((wide, &*countdown, &*shown), (slow, &slow_countdown[..], &slow_shown[..]), "round {round}: {pitch} x {lines}, {x:?} {y:?}, off {off}");
        }
        // The Nomad's own picture, every pixel on its way and a third about to arrive.
        let (pitch, lines) = (936, 4);
        let (mut countdown, part) = dice.picture(pitch * lines, 0, &[1, 2, 13]);
        let (mut shown, mut wanted) = (vec![0xf0u8; pitch * lines], vec![0x0fu8; pitch * lines]);
        wanted[pitch..2 * pitch].fill(0x3c);
        let countdown = &mut bytes(&mut countdown)[part];
        let (mut slow_countdown, mut slow_shown) = (countdown.to_vec(), shown.clone());
        let slow = advance_one_by_one(&mut slow_countdown, &mut slow_shown, &wanted, pitch, (0, 2 * pitch), (0, lines), 11, |pixel| pixel % 2 == 0);
        let wide = advance(countdown, &mut shown, &wanted, pitch, (0, 2 * pitch), (0, lines), 11, |pixel| pixel % 2 == 0);
        assert_eq!((wide, &*countdown, &shown), (slow, &slow_countdown[..], &slow_shown));
        assert!(wide.0 > pitch * lines && wide.1 && wide.2, "pixels go on, set off again, and wait for a pass: {wide:?}");
    }

    #[test]
    fn still_counts_the_pairs_update_would_skip() {
        const X: u64 = 0xff00_0000_ff00_0000;
        let mut dice = Dice(77);
        let mut most = 0;
        for round in 0..30_000 {
            let (pairs, off) = (dice.below(70), [0, 0, 0, dice.below(8)][round % 4]);
            // A frame of stretches of white and of black with a grey now and then. The row is
            // drawn the same but for one bit of a pair now and then, or all white, or all
            // black; what is in the byte that is no colour does not count.
            let (mut frame, part) = dice.picture(pairs + 9, off, &[0]);
            let frame = &mut bytes(&mut frame)[part];
            let mut level = [0xff, 0][round / 5 % 2];
            for byte in frame.iter_mut() {
                level = [level, level, level, level, level, level, level, level, 0xff, 0, 0x7f][dice.below(if round % 3 == 0 { 8 } else { 11 })];
                *byte = level;
            }
            let mut row = vec![0u64; pairs];
            for (pair, &level) in row.iter_mut().zip(frame.iter()) {
                let colour = [level as u64 * 0x01_0101, 0x00ff_ffff, 0][[0, 0, 0, 1, 2][round % 5]];
                let other = if dice.below(40) == 0 { 1 << dice.below(64) } else { 0 };
                *pair = ((colour << 32 | colour) ^ other & !X | [0, X, 0x5500_0000_aa00_0000][dice.below(3)]).to_le();
            }
            // What `Panel::update` skips pair by pair.
            let rests = |pair: usize| {
                let word = u64::from_le(row[pair]) | X;
                word == u64::MAX && frame[pair] == 0xff || word == X && frame[pair] == 0
            };
            // SAFETY: A number of 64 bits is eight bytes, and a byte may lie anywhere.
            let pixels = unsafe { row.align_to::<u8>().1 };
            for cut in [0, 1, 9] {
                let frame = &frame[..frame.len() - cut.min(frame.len())];
                // The whole eights at the start that rest and are of one colour, if the frame
                // starts where a number may lie.
                let eights = (0..pairs.min(frame.len()) / 8).take_while(|eight| (8 * eight..8 * eight + 8).all(|pair| rests(pair) && frame[pair] == frame[8 * eight]));
                let slow = if off % 8 == 0 { 8 * eights.count() } else { 0 };
                assert_eq!(still(pixels, frame), slow, "round {round}: {pairs} pairs, off {off}, cut {cut}");
                most = most.max(slow);
            }
            // A row that does not start where a number may lie is left to the plain way.
            assert_eq!(still(&pixels[pixels.len().min(4)..], frame), 0);
        }
        assert_eq!(most, 64, "rows that rest from end to end were among them");
        // No pairs, no frame, fewer than eight: nothing to skip.
        assert_eq!((still(&[], &[]), still(&[], &[0xff; 8]), still(bytes(&mut [u64::MAX; 7]), &[0xff; 7])), (0, 0, 0));
    }

    #[test]
    fn four_greys_sixteen_at_a_time_says_what_one_by_one_says() {
        // `four_greys` as it was before it compared whole numbers.
        let one_by_one = |shown: &[u8], wanted: &[u8]| shown.iter().zip(wanted).all(|(s, w)| s == w || ((w & 15) % 5 == 0 && (w >> 4) % 5 == 0));
        let mut dice = Dice(5);
        let mut said = [0; 2];
        for round in 0..6000 {
            // Every length around the eight bytes of a number, also none and one; half of them
            // start where a number may lie.
            let (length, off) = (dice.below(60), [0, dice.below(8)][round % 2]);
            let (mut shown, part) = dice.picture(length, off, &[0, 5, 10, 15, 7]);
            let mut wanted = shown.clone();
            for _ in 0..dice.below(4) {
                let at = dice.below(length + off);
                bytes(&mut wanted)[at] = [0x00, 0x5a, 0xf5, 0xff, 0x57, 0x75, 0x11][dice.below(if round % 2 == 0 { 4 } else { 7 })];
            }
            let (shown, wanted) = (&bytes(&mut shown)[part.clone()], &bytes(&mut wanted)[part]);
            assert_eq!(four_greys(shown, wanted), one_by_one(shown, wanted), "round {round}");
            said[four_greys(shown, wanted) as usize] += 1;
            // Pictures that do not start alike, and one shorter than the other.
            let (later, shorter) = (&shown[length.min(1)..], &wanted[..length - length.min(1)]);
            assert_eq!(four_greys(later, shorter), one_by_one(later, shorter), "round {round}");
            assert_eq!(four_greys(shown, shorter), one_by_one(shown, shorter), "round {round}");
        }
        assert!(said[0] > 500 && said[1] > 500, "both answers were among them: {said:?}");
    }
}
