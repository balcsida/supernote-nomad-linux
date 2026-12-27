// SPDX-License-Identifier: Apache-2.0
//! The bitmaps of a notebook (`RATTA_RLE`): pairs of a colour and a run length, row after row.
//!
//! The decoder is a port of `RattaRleDecoder` and `RattaRleX2Decoder` of supernote-tool
//! (https://github.com/jya-dev/supernote-tool, Apache-2.0, Copyright (c) 2021 jya), by way of
//! `RattaRLEDecoder` in supernote-typescript (https://github.com/philips/supernote-typescript,
//! Apache-2.0). The encoder is this crate's own; tests/notebooks.rs holds it to the bytes the
//! tablets wrote.
//!
//! A pixel, decoded, is its colour byte as stored. The named ones:

/// Nothing drawn here: the layers below show through.
pub const CLEAR: u8 = 0x62;
pub const BLACK: u8 = 0x61;
pub const WHITE: u8 = 0x65;
/// The two greys of the pens, as tablets since 2023 store them: the byte is the grey itself.
pub const DARK: u8 = 0x9d;
pub const LIGHT: u8 = 0xc9;
/// The same three inks laid down by the marker.
pub const MARKER_BLACK: u8 = 0x66;
pub const MARKER_DARK: u8 = 0x9e;
pub const MARKER_LIGHT: u8 = 0xca;

/// How dark a colour byte is, 0 black to 255; nothing for "see through".
///
/// `fine` is for notebooks of format 20230015 and later (`Notebook::fine`): there every byte
/// that is not a named colour is a grey of its own, which is how the tablets smooth the edges
/// of a stroke. Before that there were four inks, and 0x63, 0x64, 0x67 and 0x68 were the greys.
pub fn grey(colour: u8, fine: bool) -> Option<u8> {
    Some(match (colour, fine) {
        (CLEAR, _) => return None,
        (BLACK | MARKER_BLACK, _) => 0,
        (WHITE, _) => 0xfe,
        (DARK | MARKER_DARK, _) | (0x63 | 0x67, false) => 0x9d,
        (LIGHT | MARKER_LIGHT, _) | (0x64 | 0x68, false) => 0xc9,
        // What the reference shows the old greys as in a newer notebook.
        (0x63, true) => 0x30,
        (0x64, true) => 0x50,
        (other, true) => other,
        (_, false) => return None,
    })
}

/// Hands every run of `data` to `run` as a colour and a length; false if the lengths do not
/// add up to `total` pixels. `blank` is for the one bitmap in which 0xff stands for 0x400
/// pixels instead of 0x4000: the white paper of old notebooks (see `Notebook::picture`).
pub fn runs(data: &[u8], total: usize, blank: bool, mut run: impl FnMut(u8, usize)) -> bool {
    let mut cursor = 0;
    let mut emit = |cursor: &mut usize, colour: u8, length: usize| {
        run(colour, length.min(total.saturating_sub(*cursor)));
        *cursor += length;
    };
    // A length with the top bit set is the upper part of a longer one, if the next pair has
    // the same colour.
    let mut held: Option<(u8, usize)> = None;
    for pair in data.chunks_exact(2) {
        let (colour, length) = (pair[0], pair[1] as usize);
        if let Some((before, upper)) = held.take() {
            let upper = ((upper & 0x7f) + 1) << 7;
            if colour == before {
                emit(&mut cursor, colour, 1 + length + upper);
                continue;
            }
            emit(&mut cursor, before, upper);
        }
        match length {
            0xff => emit(&mut cursor, colour, if blank { 0x400 } else { 0x4000 }),
            _ if length & 0x80 != 0 => held = Some((colour, length)),
            _ => emit(&mut cursor, colour, length + 1),
        }
    }
    if let Some((colour, length)) = held {
        // Left over at the end: the longest it can be and still fit.
        let room = total.saturating_sub(cursor);
        if let Some(length) = (0..8).rev().map(|i| ((length & 0x7f) + 1) << i).find(|&l| l <= room) {
            emit(&mut cursor, colour, length);
        }
    }
    cursor == total
}

/// The `total` pixels of a bitmap, one colour byte each; nothing if it does not hold that many.
pub fn decode(data: &[u8], total: usize, blank: bool) -> Option<Vec<u8>> {
    let mut pixels = Vec::with_capacity(total);
    runs(data, total, blank, |colour, length| pixels.resize(pixels.len() + length, colour)).then_some(pixels)
}

/// How many pixels at the start are the same as the first. Eight at a time: their
/// exclusive-or with eight times the first is zero while they are, and in the first eight
/// where it is not, the lowest byte that is set is the first pixel of another colour (read
/// low byte first). What is left after the last whole eight is counted pixel by pixel.
fn run(pixels: &[u8]) -> usize {
    let Some(&colour) = pixels.first() else { return 0 };
    let (whole, rest) = pixels.as_chunks::<8>();
    for (i, eight) in whole.iter().enumerate() {
        let other = u64::from_le_bytes(*eight) ^ u64::from_le_bytes([colour; 8]);
        if other != 0 {
            return i * 8 + other.trailing_zeros() as usize / 8;
        }
    }
    whole.len() * 8 + rest.iter().take_while(|&&pixel| pixel == colour).count()
}

/// The bitmap of `pixels`, the way the tablets write it.
pub fn encode(mut pixels: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    while let Some(&colour) = pixels.first() {
        let mut length = run(pixels);
        pixels = &pixels[length..];
        // 0xff is the top of the scheme below: 128 times 128 pixels.
        while length >= 0x4000 {
            data.extend([colour, 0xff]);
            length -= 0x4000;
        }
        // More than 128: first how many times 128, less one, with the top bit set...
        if length >= 0x80 {
            data.extend([colour, 0x80 | ((length >> 7) - 1) as u8]);
            length &= 0x7f;
        }
        // ...then what is left, less one; nothing, if it came out even.
        if length > 0 {
            data.extend([colour, (length - 1) as u8]);
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes() {
        let codes = |data: &[u8], total| decode(data, total, false);
        // Three black, two see-through, one grey.
        assert_eq!(codes(&[0x61, 2, 0x62, 1, 0x64, 0], 6).unwrap(), [0x61, 0x61, 0x61, 0x62, 0x62, 0x64]);
        // 0x80 holds 128 for the next pair of the same colour: 1 + 3 + 128; of another colour: 128.
        assert_eq!(codes(&[0x61, 0x80, 0x61, 3], 132).unwrap(), [0x61; 132]);
        assert_eq!(codes(&[0x61, 0x80, 0x63, 3], 132).unwrap()[126..130], [0x61, 0x61, 0x63, 0x63]);
        // 0xff is 0x4000; a held length at the very end counts as it would before another colour.
        assert_eq!(codes(&[0x61, 0xff, 0x63, 0x83], 0x4000 + 512).unwrap()[0x4000 - 1..0x4000 + 1], [0x61, 0x63]);
        // On the old white paper 0xff is 0x400.
        assert_eq!(decode(&[0x62, 0xff, 0x62, 0], 0x401, true).unwrap().len(), 0x401);
        // Too short and too long are both wrong.
        assert!(codes(&[0x61, 2], 4).is_none() && codes(&[0x61, 2], 2).is_none());
    }

    #[test]
    fn greys() {
        assert_eq!([grey(CLEAR, true), grey(BLACK, true), grey(MARKER_LIGHT, false)], [None, Some(0), Some(0xc9)]);
        // A smoothed edge is a grey in a new notebook and nothing in an old one.
        assert_eq!([grey(0x4f, true), grey(0x4f, false), grey(0x63, false), grey(0x63, true)], [Some(0x4f), None, Some(0x9d), Some(0x30)]);
    }

    #[test]
    fn encodes_every_length() {
        // Every length around the corners of the scheme, alone and before another colour.
        let lengths = (1..=700).chain([0x3f7f, 0x3f80, 0x3f81, 0x3fff, 0x4000, 0x4001, 0x4080, 0x4081, 0x8000, 0x9000 + 77]);
        for length in lengths {
            let mut pixels = vec![BLACK; length];
            assert_eq!(decode(&encode(&pixels), length, false).as_ref(), Some(&pixels), "{length}");
            pixels.extend([CLEAR; 300]);
            pixels.extend([0x4f; 128]);
            assert_eq!(decode(&encode(&pixels), length + 428, false).as_ref(), Some(&pixels), "{length}");
        }
        assert_eq!(encode(&[]), []);
        // The blank page of a Nomad, as the tablet writes it: 160 full runs and 6848 pixels.
        let blank = encode(&[CLEAR; 1404 * 1872]);
        assert_eq!((blank.len(), &blank[..2], &blank[320..]), (324, &[CLEAR, 0xff][..], &[CLEAR, 0xb4, CLEAR, 0x3f][..]));
    }

    /// `encode` as it was before it looked for the end of a run eight pixels at a time.
    fn encode_one_by_one(pixels: &[u8]) -> Vec<u8> {
        let mut data = Vec::new();
        for run in pixels.chunk_by(|a, b| a == b) {
            let (colour, mut length) = (run[0], run.len());
            while length >= 0x4000 {
                data.extend([colour, 0xff]);
                length -= 0x4000;
            }
            if length >= 0x80 {
                data.extend([colour, 0x80 | ((length >> 7) - 1) as u8]);
                length &= 0x7f;
            }
            if length > 0 {
                data.extend([colour, (length - 1) as u8]);
            }
        }
        data
    }

    #[test]
    fn runs_found_eight_at_a_time_encode_as_one_by_one() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut dice = move |most: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % most as u64) as usize
        };
        for round in 0..600 {
            // Runs of every length around the eight pixels of a step and the corners of the
            // scheme, of colours that differ in one bit or in all, one after another.
            let mut pixels = Vec::new();
            for _ in 0..dice(40) {
                let length = [dice(4), dice(40), dice(300), 0x7f + dice(3), 0x3fff + dice(3), dice(0x9000)][dice(if round % 8 == 0 { 6 } else { 4 })];
                pixels.extend(std::iter::repeat_n([CLEAR, BLACK, 0x63, 0xe2, dice(256) as u8][dice(5)], length));
            }
            // From any pixel on, so that the eights do not always start where the picture does.
            let pixels = &pixels[dice(9).min(pixels.len())..];
            assert!(encode(pixels) == encode_one_by_one(pixels), "round {round}: {} pixels", pixels.len());
        }
        // No pixels, one, and a last run that ends in the middle of an eight or fills it.
        for pixels in [&[][..], &[BLACK], &[BLACK; 7], &[BLACK; 8], &[BLACK, BLACK, CLEAR], &[CLEAR, CLEAR, CLEAR, CLEAR, CLEAR, CLEAR, CLEAR, BLACK, BLACK]] {
            assert_eq!(encode(pixels), encode_one_by_one(pixels), "{pixels:?}");
        }
        assert_eq!([run(&[]), run(&[BLACK]), run(&[BLACK; 9]), run(&[CLEAR, CLEAR, CLEAR, CLEAR, CLEAR, CLEAR, CLEAR, BLACK, BLACK])], [0, 1, 9, 7]);
    }
}
