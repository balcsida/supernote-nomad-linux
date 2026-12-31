// SPDX-License-Identifier: Apache-2.0
//! Comparing whole pictures, many pixels in one step. Plain Rust: on the tablet it was as fast
//! as the same loops written with NEON instructions by hand, or faster (measured 2026-12-26).

/// The first and the last place where two rows of pixels differ; nothing if they are the same.
///
/// Eight pixels at a time; only the eight that hold a difference, and what is left over at the
/// end of a row, are looked at one by one.
pub fn span(a: &[u32], b: &[u32]) -> Option<(usize, usize)> {
    assert_eq!(a.len(), b.len());
    const N: usize = 8;
    let ((whole_a, rest_a), (whole_b, rest_b)) = (a.as_chunks::<N>(), b.as_chunks::<N>());
    // Not `a != b`: in our finished programs Rust 1.99 calls the C library for that, which compares a
    // byte at a time (24 ms for a page, not 9). Written out, as a loop is slow in tests.
    let differ = |(a, b): (&[u32; N], &[u32; N])| {
        (a[0] ^ b[0]) | (a[1] ^ b[1]) | (a[2] ^ b[2]) | (a[3] ^ b[3]) | (a[4] ^ b[4]) | (a[5] ^ b[5]) | (a[6] ^ b[6]) | (a[7] ^ b[7]) != 0
    };
    let within = |chunk: usize| (chunk * N..chunk * N + N).filter(|&i| a[i] != b[i]);
    let first = match whole_a.iter().zip(whole_b).position(differ) {
        Some(chunk) => within(chunk).next()?,
        None => whole_a.len() * N + rest_a.iter().zip(rest_b).position(|(a, b)| a != b)?,
    };
    // There is a difference, so looking from the end finds one too.
    let last = match rest_a.iter().zip(rest_b).rposition(|(a, b)| a != b) {
        Some(i) => whole_a.len() * N + i,
        None => within(whole_a.iter().zip(whole_b).rposition(differ)?).last()?,
    };
    Some((first, last))
}

/// Whether two pictures are the same. Use this and not `==` for whole screens: the tablet's
/// C library compares a byte at a time, which took seven times as long (29 ms for a screen).
pub fn same(a: &[u32], b: &[u32]) -> bool {
    a.len() == b.len() && span(a, b).is_none()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Numbers that look random and are the same on every run.
    pub(crate) struct Dice(pub u64);
    impl Dice {
        pub(crate) fn roll(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        pub(crate) fn below(&mut self, most: usize) -> usize {
            (self.roll() % most.max(1) as u64) as usize
        }
    }

    /// The loop of `Canvas::update` that `span` took the place of.
    fn span_one_by_one(a: &[u32], b: &[u32]) -> Option<(usize, usize)> {
        let first = a.iter().zip(b).position(|(a, b)| a != b)?;
        Some((first, (first..a.len()).rev().find(|&x| a[x] != b[x]).unwrap_or(first)))
    }

    #[test]
    fn spans_are_found_wherever_they_lie() {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        // No pixels, one, every length around the steps of eight, and a row of the Nomad's screen.
        for length in (0..70).chain([127, 128, 129, 1404, 1872]) {
            // Rows that start at any pixel of a longer one, so not always where a number of 64
            // bits may lie.
            let row: Vec<u32> = (0..length + 3).map(|_| dice.roll() as u32).collect();
            let a = &row[dice.below(4)..][..length];
            assert_eq!((span(a, a), same(a, a)), (None, true), "{length}");
            // One difference at every place; then two, three and many at places thrown.
            let thrown: Vec<Vec<usize>> = (0..40).map(|n| (0..1 + n % 9).map(|_| dice.below(length)).collect()).collect();
            for changes in (0..length).map(|at| vec![at]).chain(thrown.into_iter().filter(|_| length > 0)) {
                let mut b = a.to_vec();
                // The lowest bit, the highest, or any: a difference in one byte of a pixel counts.
                changes.iter().for_each(|&at| b[at] ^= [1, 1 << 31, 0x0001_0000, dice.roll() as u32 | 1][dice.below(4)]);
                assert_eq!((span(a, &b), same(a, &b)), (span_one_by_one(a, &b), a == &b[..]), "{length} {changes:?}");
            }
            // A picture that is shorter is another picture.
            assert!(!same(a, &row[..length + 1]));
        }
    }
}
