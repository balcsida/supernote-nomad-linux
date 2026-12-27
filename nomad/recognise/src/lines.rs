//! Finds the lines of writing among the strokes of a page, and cuts long lines into pieces.
use crate::{picture::bounds, Points};

struct Run {
    strokes: Vec<usize>,
    area: [f32; 4],
    /// The height half of the ink lies above, about the middle of the small letters: of the
    /// first strokes and of the last, since a line may slope.
    first: f32,
    last: f32,
}

fn median(mut values: Vec<f32>) -> f32 {
    if values.is_empty() { return 0.0 }
    let half = values.len() / 2;
    *values.select_nth_unstable_by(half, f32::total_cmp).1
}

fn run(strokes: &[&Points], numbers: Vec<usize>) -> Run {
    let area = bounds(numbers.iter().map(|&i| strokes[i])).unwrap_or_default();
    let mid = |some: &[usize]| median(some.iter().flat_map(|&i| strokes[i]).map(|p| p.1).collect());
    let few = numbers.len().min(4);
    let (first, last) = (mid(&numbers[..few]), mid(&numbers[numbers.len() - few..]));
    Run { strokes: numbers, area, first, last }
}

/// How far apart two spans are; negative if they overlap.
fn gap(a: (f32, f32), b: (f32, f32)) -> f32 { a.0.max(b.0) - a.1.min(b.1) }

/// Whether `next`, to the right of or written after `run`, stands at the same height.
fn level(run: &Run, next: &Run, h: f32) -> bool {
    let tall = (run.area[3] - run.area[1]).min(next.area[3] - next.area[1]);
    (run.last - next.first).abs() < 0.6 * tall.max(h)
        || -gap((run.area[1], run.area[3]), (next.area[1], next.area[3])) > 0.6 * tall.max(0.5 * h)
}

/// The usual height of a pen stroke that is part of writing.
fn letter(strokes: &[&Points]) -> f32 {
    let tall = strokes.iter().filter_map(|s| bounds([*s])).map(|[_, t, _, b]| b - t).filter(|h| *h > 8.0).collect();
    median(tall).max(12.0)
}

/// The numbers of the strokes of each line of writing, top to bottom. Rules, frames and big
/// drawings are left out. `strokes` must be in the order they were written in.
pub fn lines(strokes: &[&Points]) -> Vec<Vec<usize>> {
    let h = letter(strokes);
    // Strokes written one after the other next to each other: about a word each.
    let mut runs: Vec<Run> = vec![];
    let mut marks: Vec<Run> = vec![];
    for (i, stroke) in strokes.iter().enumerate() {
        let Some([l, t, r, b]) = bounds([*stroke]) else { continue };
        let (wide, tall) = (r - l, b - t);
        if tall > 5.0 * h || (wide > 4.0 * h && tall < wide * 0.08) { continue }
        let one = run(strokes, vec![i]);
        if tall < 0.45 * h && wide < 0.8 * h { marks.push(one); continue }
        match runs.last_mut() {
            Some(last) if gap((last.area[0], last.area[2]), (l, r)) < 0.6 * h && level(last, &one, h) => {
                last.strokes.push(i);
                *last = run(strokes, std::mem::take(&mut last.strokes));
            }
            _ => runs.push(one),
        }
    }
    // Runs that stand next to each other at the same height are one line.
    runs.sort_by(|a, b| a.area[0].total_cmp(&b.area[0]));
    let mut found: Vec<Vec<Run>> = vec![];
    for one in runs {
        let far = |line: &Vec<Run>| {
            // The nearest runs to the left, not the whole line, so that a line may slope.
            line.iter().rev().take(4).filter_map(|other| {
                let across = gap((other.area[0], other.area[2]), (one.area[0], one.area[2]));
                let up = (other.last - one.first).abs();
                (across < 5.0 * h && level(other, &one, h)).then_some(up + across.max(0.0) * 0.1)
            }).min_by(f32::total_cmp)
        };
        let best = found.iter().enumerate().filter_map(|(n, line)| Some((far(line)?, n))).min_by(|a, b| a.0.total_cmp(&b.0));
        match best { Some((_, n)) => found[n].push(one), None => found.push(vec![one]) }
    }
    // Dots, accents, commas and the bar of a T go to the writing they are closest to. So does
    // a "line" as small as that: it is a part of a letter drawn high or low.
    let small = |line: &Vec<Run>| line.iter().map(|r| r.area[2]).fold(f32::MIN, f32::max) - line.iter().map(|r| r.area[0]).fold(f32::MAX, f32::min) < 1.5 * h;
    let (specks, mut found): (Vec<_>, Vec<_>) = found.into_iter().partition(small);
    let mut left: Vec<Vec<Run>> = vec![];
    for (loose, speck) in marks.into_iter().map(|m| (true, vec![m])).chain(specks.into_iter().map(|s| (false, s))) {
        let area = bounds(speck.iter().flat_map(|r| r.strokes.iter().map(|&i| strokes[i]))).unwrap_or_default();
        let number = speck[0].strokes[0];
        let near = found.iter().enumerate().flat_map(|(n, line)| line.iter().map(move |r| (n, r))).map(|(n, r)| {
            let across = gap((r.area[0], r.area[2]), (area[0], area[2])).max(0.0);
            // A mark above its letters is likelier than one below them.
            let up = (r.area[1] - area[3]).max(0.0) + (area[1] - r.area[3]).max(0.0) * 1.5;
            // It was most likely written soon after them, too.
            let later = r.strokes.iter().map(|s| s.abs_diff(number)).min().unwrap_or(0).min(20);
            (across + 2.0 * up + later as f32 * 0.05 * h, n)
        }).min_by(|a, b| a.0.total_cmp(&b.0));
        match near {
            Some((far, n)) if far < if loose { 3.0 } else { 1.0 } * h => found[n].extend(speck),
            _ if loose => {}
            _ => left.push(speck),
        }
    }
    found.append(&mut left);
    let mut out: Vec<(f32, f32, Vec<usize>)> = found.into_iter().map(|line| {
        let left = line.iter().map(|r| r.area[0]).fold(f32::MAX, f32::min);
        let mid = median(line.iter().map(|r| r.first).collect());
        let mut numbers: Vec<usize> = line.into_iter().flat_map(|r| r.strokes).collect();
        numbers.sort_unstable();
        (mid, left, numbers)
    }).collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    out.into_iter().map(|line| line.2).collect()
}

/// Splits a line at its widest gaps until no piece is wider than `widest` (or has no gap left).
/// Pieces come from left to right; each holds places in `strokes`.
pub fn pieces(strokes: &[&Points], widest: f32) -> Vec<Vec<usize>> {
    let edges: Vec<(f32, f32)> = strokes.iter().map(|s| bounds([*s]).map_or((0.0, 0.0), |[l, _, r, _]| (l, r))).collect();
    let mut order: Vec<usize> = (0..strokes.len()).filter(|&i| !strokes[i].is_empty()).collect();
    order.sort_by(|&a, &b| edges[a].0.total_cmp(&edges[b].0));
    let mut out = vec![];
    let mut todo = vec![order];
    while let Some(order) = todo.pop() {
        let Some(&first) = order.first() else { continue };
        let left = edges[first].0;
        let right = order.iter().map(|&i| edges[i].1).fold(left, f32::max);
        let (mut reach, mut best) = (edges[first].1, (0.0, 0));
        if right - left > widest {
            for (n, &i) in order.iter().enumerate().skip(1) {
                let (l, r) = edges[i];
                // A gap near the middle counts for more than the same gap near an end.
                let side = ((l - left).min(right - l) / (right - left) * 4.0).min(1.0);
                if (l - reach) * side > best.0 { best = ((l - reach) * side, n) }
                reach = reach.max(r);
            }
        }
        if best.1 == 0 { out.push(order); continue }
        todo.push(order[best.1..].to_vec());
        todo.push(order[..best.1].to_vec());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of `n` upright "letters" from (x, y), 40 high and 30 apart.
    fn row(x: f32, y: f32, n: usize) -> Vec<Vec<(f32, f32)>> {
        (0..n).map(|i| { let x = x + i as f32 * 30.0; vec![(x, y), (x + 5.0, y + 40.0), (x + 20.0, y + 10.0)] }).collect()
    }
    fn view(strokes: &[Vec<(f32, f32)>]) -> Vec<&Points> { strokes.iter().map(|s| &s[..]).collect() }

    #[test]
    fn two_lines_a_late_accent_and_a_rule() {
        let mut page = row(100.0, 100.0, 5);
        page.extend(row(100.0, 200.0, 4));
        page.push(vec![(165.0, 80.0), (172.0, 74.0)]); // an accent over the first line, written last
        page.push(vec![(90.0, 260.0), (700.0, 262.0)]); // a rule under the second
        assert_eq!(lines(&view(&page)), [vec![0, 1, 2, 3, 4, 9], vec![5, 6, 7, 8]]);
    }

    #[test]
    fn a_sloping_line_stays_one_and_columns_part() {
        let mut page: Vec<_> = (0..12).flat_map(|i| row(50.0 + i as f32 * 60.0, 300.0 + i as f32 * 8.0, 2)).collect();
        assert_eq!(lines(&view(&page)).len(), 1);
        page.extend(row(1200.0, 300.0, 3));
        assert_eq!(lines(&view(&page)).len(), 2);
        assert!(lines(&[]).is_empty());
    }

    #[test]
    fn long_lines_are_cut_at_gaps() {
        let mut line = row(0.0, 0.0, 5);
        line.extend(row(250.0, 0.0, 5));
        assert_eq!(pieces(&view(&line), 200.0), [vec![0, 1, 2, 3, 4], vec![5, 6, 7, 8, 9]]);
        assert_eq!(pieces(&view(&line), 1000.0).len(), 1);
        assert_eq!(pieces(&[&[(0.0, 0.0), (900.0, 5.0)]], 100.0).len(), 1); // nothing to cut at
    }
}
