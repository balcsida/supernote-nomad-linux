// SPDX-License-Identifier: GPL-2.0
//! Reader for PVI ".wbf" e-ink waveform files.
//!
//! Only `core` is used, so the same file builds inside the kernel module and as a normal test
//! (`rustc --test wbf.rs`).
//!
//! File layout (all offsets from the start of the file):
//!   0x04  u32  file size
//!   0x10  u8   mode version (decides which waveform each mode number is)
//!   0x20  u24  offset of the mode table
//!   0x25  u8   number of modes - 1
//!   0x26  u8   number of temperature ranges - 1
//!   0x30  u8[] lower bound of each temperature range in degrees C, plus the upper end
//! The mode table holds one 4-byte pointer (u24 offset + u8 sum of its bytes) per mode to a table
//! with one such pointer per temperature range, which points to the run-length coded waveform.
//! A decoded waveform is, per phase (= one panel frame), 32 x 32 two-bit drive codes at index
//! `next * 32 + prev`, four codes per byte starting at the low bits.

/// Mode numbers of mode version 0x19 / 0x43.
// shortcut: other mode versions number their modes differently and are refused in `Wbf::new`,
// add their tables when a panel with such a file shows up.
#[allow(dead_code)]
pub(crate) mod mode {
    pub(crate) const INIT: usize = 0;
    pub(crate) const DU: usize = 1;
    pub(crate) const GC16: usize = 2;
    pub(crate) const GL16: usize = 3;
    pub(crate) const GLR16: usize = 4;
    pub(crate) const GLD16: usize = 5;
    pub(crate) const A2: usize = 6;
    pub(crate) const DU4: usize = 7;
}

/// Words per phase in the lookup table of the Rockchip EBC: one `u32` per next grey level, with
/// the code for previous level `p` in bits `2p+1:2p`.
pub(crate) const WORDS_PER_PHASE: usize = 16;

const CODES_PER_PHASE: usize = 32 * 32;

pub(crate) struct Wbf<'a> {
    data: &'a [u8],
}

impl<'a> Wbf<'a> {
    /// Returns `None` unless `data` starts with a complete file of a known mode version.
    pub(crate) fn new(data: &'a [u8]) -> Option<Self> {
        let size = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?) as usize;
        let wbf = Self { data: data.get(..size)? };
        match *wbf.data.get(0x10)? {
            0x19 | 0x43 => {}
            _ => return None,
        }
        // The last bound of the temperature table must exist.
        wbf.data.get(0x30 + wbf.temp_ranges())?;
        Some(wbf)
    }

    pub(crate) fn modes(&self) -> usize {
        self.data[0x25] as usize + 1
    }

    pub(crate) fn temp_ranges(&self) -> usize {
        self.data[0x26] as usize + 1
    }

    /// Index of the temperature range for `celsius`, clamped to the ranges the file has.
    pub(crate) fn temp_index(&self, celsius: i32) -> usize {
        let bounds = &self.data[0x30..0x30 + self.temp_ranges()];
        bounds.iter().rposition(|&low| celsius >= low as i32).unwrap_or(0)
    }

    /// Follows the checksummed pointer at `at`.
    fn pointer(&self, at: usize) -> Option<usize> {
        let p = self.data.get(at..at + 4)?;
        if p[0].wrapping_add(p[1]).wrapping_add(p[2]) != p[3] {
            return None;
        }
        Some(p[0] as usize | (p[1] as usize) << 8 | (p[2] as usize) << 16)
    }

    /// Writes waveform `mode` for temperature range `temp` into `lut` in the EBC's format,
    /// keeping the 16 grey levels the controller knows (the even ones of the file's 32).
    ///
    /// Returns the number of phases, or `None` if the file is damaged or `lut` is too short.
    pub(crate) fn ebc_lut(&self, mode: usize, temp: usize, lut: &mut [u32]) -> Option<usize> {
        if mode >= self.modes() || temp >= self.temp_ranges() {
            return None;
        }
        let d = self.data;
        let mode_table = d[0x20] as usize | (d[0x21] as usize) << 8 | (d[0x22] as usize) << 16;
        let temp_table = self.pointer(mode_table + 4 * mode)?;
        let mut at = self.pointer(temp_table + 4 * temp)?;

        lut.fill(0);
        let mut code_index = 0; // position in the decoded stream, in two-bit codes
        let mut repeat = true;
        loop {
            let mut byte = *d.get(at)?;
            at += 1;
            if byte == 0xff {
                break;
            }
            if byte == 0xfc {
                repeat = !repeat;
                byte = *d.get(at)?;
                at += 1;
            }
            let mut copies = 1;
            if repeat {
                copies += *d.get(at)? as usize;
                at += 1;
            }
            for _ in 0..copies {
                for i in 0..4 {
                    let (phase, entry) = (code_index / CODES_PER_PHASE, code_index % CODES_PER_PHASE);
                    let (next, prev) = (entry / 32, entry % 32);
                    if next % 2 == 0 && prev % 2 == 0 {
                        let code = (byte >> (2 * i)) as u32 & 3;
                        // `prev` is twice the 4-bit level, which is also its bit position.
                        *lut.get_mut(phase * WORDS_PER_PHASE + next / 2)? |= code << prev;
                    }
                    code_index += 1;
                }
            }
        }
        if code_index == 0 || code_index % CODES_PER_PHASE != 0 {
            return None;
        }
        Some(code_index / CODES_PER_PHASE)
    }
}

/// Takes out of `lut` the drive for pixels that stay at their level, so a pass moves only the
/// pixels that change. As the file has it, most waveforms push such a pixel away and back
/// (GL16: all but white), which shows as a blink of everything dark on every pass.
pub(crate) fn leave_unchanged(lut: &mut [u32]) {
    for (i, word) in lut.iter_mut().enumerate() {
        *word &= !(3 << (2 * (i % WORDS_PER_PHASE))); // the word of level n, the code of level n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_pixels_lose_their_drive_and_no_other() {
        let mut lut = [u32::MAX; 2 * WORDS_PER_PHASE];
        leave_unchanged(&mut lut);
        for (i, word) in lut.iter().enumerate() {
            assert_eq!(*word, !(3 << (2 * (i % 16))), "word {i}");
        }
    }

    /// What `leave_unchanged` is for, on a real file when `WBF_FILE` is set: prints how many
    /// levels each waveform drives although they stay.
    #[test]
    fn real_file_drives_unchanged_pixels() {
        let Ok(file) = std::env::var("WBF_FILE") else { return };
        let data = std::fs::read(file).unwrap();
        let wbf = Wbf::new(&data).unwrap();
        let mut lut = vec![0u32; 256 * WORDS_PER_PHASE];
        for mode in 0..wbf.modes() {
            let phases = wbf.ebc_lut(mode, wbf.temp_ranges() / 2, &mut lut).unwrap();
            let driven = (0..16).filter(|n| (0..phases).any(|p| lut[p * WORDS_PER_PHASE + n] >> (2 * n) & 3 != 0)).count();
            let reached: Vec<usize> = (0..16).filter(|n| (0..phases).any(|p| lut[p * WORDS_PER_PHASE + n] != 0)).collect();
            println!("mode {mode}: {phases} phases, {driven} of 16 levels driven while unchanged, levels it leads to: {reached:?}");
        }
    }

    /// A file with one mode, two temperature ranges (0.. and 20.. degrees) and, for the second
    /// range, one phase that drives "previous 2, next 4" (4-bit levels 1 and 2) with code 2.
    fn sample() -> [u8; 0x60] {
        let mut f = [0u8; 0x60];
        f[4] = 0x60; // file size
        f[0x10] = 0x19;
        f[0x20] = 0x40; // mode table
        f[0x26] = 1; // two temperature ranges
        f[0x30..0x33].copy_from_slice(&[0, 20, 50]);
        f[0x40..0x44].copy_from_slice(&[0x44, 0, 0, 0x44]); // mode 0 -> temperature table
        f[0x44..0x48].copy_from_slice(&[0x50, 0, 0, 0x50]); // range 0 -> waveform (one empty phase)
        f[0x48..0x4c].copy_from_slice(&[0x53, 0, 0, 0x53]); // range 1 -> waveform
        f[0x50..0x53].copy_from_slice(&[0x00, 0xff, 0xff]); // 256 zero bytes, end
        // Entry next 4, prev 2 is code index 4 * 32 + 2 = 130: byte 32, third code in it.
        // 32 zero bytes, then literal mode with one byte 0x20, back to runs: 223 zero bytes, end.
        f[0x53..0x5c].copy_from_slice(&[0x00, 31, 0xfc, 0x20, 0xfc, 0x00, 222, 0xff, 0]);
        f
    }

    #[test]
    fn decodes_sample() {
        let f = sample();
        let wbf = Wbf::new(&f).unwrap();
        assert_eq!((wbf.modes(), wbf.temp_ranges()), (1, 2));
        assert_eq!([-5, 0, 19, 20, 49, 80].map(|t| wbf.temp_index(t)), [0, 0, 0, 1, 1, 1]);

        let mut lut = [!0u32; 2 * WORDS_PER_PHASE];
        assert_eq!(wbf.ebc_lut(0, 0, &mut lut), Some(1));
        assert!(lut.iter().all(|&w| w == 0));
        assert_eq!(wbf.ebc_lut(0, 1, &mut lut), Some(1));
        let mut expected = [0u32; 2 * WORDS_PER_PHASE];
        expected[2] = 2 << (2 * 1); // next level 2, previous level 1
        assert_eq!(lut, expected);
    }

    #[test]
    fn refuses_damage() {
        let f = sample();
        let mut lut = [0u32; WORDS_PER_PHASE];
        assert!(Wbf::new(&f[..0x5f]).is_none()); // shorter than its size field
        let mut bad = f;
        bad[0x10] = 0x12; // unknown mode version
        assert!(Wbf::new(&bad).is_none());
        let mut bad = f;
        bad[0x4b] += 1; // pointer checksum
        assert_eq!(Wbf::new(&bad).unwrap().ebc_lut(0, 1, &mut lut), None);
        let mut bad = f;
        bad[0x59] = 221; // waveform one byte short of a whole phase
        assert_eq!(Wbf::new(&bad).unwrap().ebc_lut(0, 1, &mut lut), None);
        let mut bad = f;
        bad[0x5a] = 0; // no end marker before the end of the file
        bad[0x5b] = 0;
        assert_eq!(Wbf::new(&bad).unwrap().ebc_lut(0, 1, &mut lut), None);
        assert_eq!(Wbf::new(&f).unwrap().ebc_lut(1, 0, &mut lut), None); // no such mode
        assert_eq!(Wbf::new(&f).unwrap().ebc_lut(0, 1, &mut lut[..2]), None); // table too short
    }

    /// Compares every mode and temperature range of a real file with a reference decode, when
    /// `WBF_FILE` and `WBF_EXPECTED` (see tools/wbf-expected.py) are set.
    #[test]
    fn matches_reference_decode() {
        let (Ok(file), Ok(expected)) = (std::env::var("WBF_FILE"), std::env::var("WBF_EXPECTED")) else {
            return;
        };
        let data = std::fs::read(file).unwrap();
        let expected = std::fs::read(expected).unwrap();
        let mut words = expected.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap()));
        let wbf = Wbf::new(&data).unwrap();
        let mut lut = vec![0u32; 256 * WORDS_PER_PHASE];
        for mode in 0..wbf.modes() {
            for temp in 0..wbf.temp_ranges() {
                let phases = wbf.ebc_lut(mode, temp, &mut lut).unwrap();
                assert_eq!(words.next(), Some(phases as u32), "mode {mode} temp {temp}");
                for (i, &word) in lut[..phases * WORDS_PER_PHASE].iter().enumerate() {
                    assert_eq!(words.next(), Some(word), "mode {mode} temp {temp} word {i}");
                }
            }
        }
        assert_eq!(words.next(), None);
    }
}
