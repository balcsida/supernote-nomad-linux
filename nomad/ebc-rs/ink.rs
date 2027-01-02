// SPDX-License-Identifier: GPL-2.0 OR Apache-2.0
//! The shape of a pen stroke on the panel: the pixels a round pen tip covers on its way from one
//! sample to the next. The screen driver uses it to draw ink the moment the pen reports it, and
//! the notes app and `ui` to draw the same stroke into their page, so that the two agree to the pixel.
//!
//! Only `core` is used: `rustc --test ink.rs` runs the tests on a PC.

/// Calls `dot` with x and y of every pixel that is within half a `width` of the line from `a`
/// to `b`. An odd width comes out exact, an even one a pixel wider.
pub(crate) fn segment(a: (i32, i32), b: (i32, i32), width: i32, mut dot: impl FnMut(i32, i32)) {
    let (dx, dy) = ((b.0 - a.0) as i64, (b.1 - a.1) as i64);
    let length2 = dx * dx + dy * dy;
    let (width2, reach) = (width as i64 * width as i64, width / 2);
    for y in a.1.min(b.1) - reach..=a.1.max(b.1) + reach {
        for x in a.0.min(b.0) - reach..=a.0.max(b.0) + reach {
            let (px, py) = ((x - a.0) as i64, (y - a.1) as i64);
            // Where the pixel is along the line decides what it is nearest to: an end or the
            // line itself. Distances are compared squared and times four, to stay in integers.
            let along = px * dx + py * dy;
            let near = if along <= 0 {
                4 * (px * px + py * py) <= width2
            } else if along >= length2 {
                4 * ((px - dx) * (px - dx) + (py - dy) * (py - dy)) <= width2
            } else {
                let across = px * dy - py * dx;
                4 * across * across <= width2 * length2
            };
            if near {
                dot(x, y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dots(a: (i32, i32), b: (i32, i32), width: i32) -> Vec<(i32, i32)> {
        let mut dots = Vec::new();
        segment(a, b, width, |x, y| dots.push((x, y)));
        dots.sort();
        dots
    }

    #[test]
    fn thin_lines_have_no_gaps_and_no_extras() {
        assert_eq!(dots((2, 5), (2, 5), 1), [(2, 5)]);
        assert_eq!(dots((0, 0), (3, 3), 1), [(0, 0), (1, 1), (2, 2), (3, 3)]);
        assert_eq!(dots((3, 0), (0, 0), 1), [(0, 0), (1, 0), (2, 0), (3, 0)]);
        // A shallow line: every column has a pixel, or two where the line runs between them.
        let shallow = dots((0, 0), (10, 3), 1);
        assert!((0..=10).all(|x| (1..=2).contains(&shallow.iter().filter(|d| d.0 == x).count())), "{shallow:?}");
    }

    #[test]
    fn a_dot_is_round_and_a_line_has_its_width() {
        let dot = dots((10, 10), (10, 10), 5);
        assert_eq!(dot.len(), 21); // the pixels within 2.5 of the middle
        assert!(dot.contains(&(12, 11)) && !dot.contains(&(12, 12)));
        let line = dots((0, 0), (0, 40), 3);
        assert!((5..35).all(|y| line.iter().filter(|d| d.1 == y).count() == 3));
    }

    #[test]
    fn direction_does_not_matter() {
        assert_eq!(dots((-7, 3), (20, -11), 5), dots((20, -11), (-7, 3), 5));
    }
}
