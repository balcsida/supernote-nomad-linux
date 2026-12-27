// SPDX-License-Identifier: Apache-2.0
//! The pen strokes of a page (`TOTALPATH`): every stroke as the line the pen went along, with
//! its pen, colour, width and pressure.
//!
//! The layout of a record is the one supernote-typescript documents in
//! `plans/vector-format-spec.md` and reads in `src/strokes.ts`
//! (https://github.com/philips/supernote-typescript, Apache-2.0), which credits
//! https://github.com/Walnut356/snlib for the outer structure. Nothing here comes from
//! Ratta's own code.
//!
//! A block is a count and then, for every stroke, a length and a record:
//!
//! ```text
//! head, 208 bytes      pen, colour, thickness, page, class, layer, kind, bounds, range, ...
//! areas                count, 24 bytes each     (kept as read)
//! points               count, two u32 each
//! pressures            count, u16 each
//! tilts                count, two i16 each
//! drawn                count, a byte each
//! two more lists       count, 8 and 4 bytes each (kept as read; empty in every sample)
//! 52 bytes             status, operation, number, then 40 bytes kept as read
//! a list, 10 bytes     (kept as read)
//! contour              count of rings; per ring a count and two f32 each
//! rest                 (kept as read; its length differs between firmwares)
//! ```
//!
//! `Stroke::record` keeps the record as it was read, and writing lays the named fields over
//! it, so a stroke that was not changed goes back byte for byte, unknown parts included.

/// The pens, as tablets of 2026 number them. Older ones: 1 the ink pen, 5 the marker.
pub mod pen {
    pub const NEEDLE: u32 = 10;
    pub const MARKER: u32 = 11;
    pub const CALLIGRAPHY: u32 = 15;
    pub const INK: u32 = 16;
}

/// The colours. The marker's are one more each (1, 158, 202); 255 is the eraser's own path.
pub mod colour {
    pub const BLACK: u32 = 0;
    pub const DARK: u32 = 157;
    pub const LIGHT: u32 = 201;
    pub const WHITE: u32 = 254;
    pub const ERASER: u32 = 255;
}

/// What a record is (`Stroke::class`): ink; a shape made from two points (a heading's box, a
/// link's frame, a ruler line); below zero an eraser's or a lasso's own path, never drawn.
pub const INK: i32 = 5000;
pub const SHAPE: i32 = 0;
pub const LASSO: i32 = -5;

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub pen: u32,
    pub colour: u32,
    /// The width of the tip, in hundredths of a pixel.
    pub thickness: u32,
    /// The page it was drawn on, from 1; pages moved since keep their old number.
    pub page: u32,
    pub class: i32,
    /// 0 the main layer, 1 to 3 the others.
    pub layer: u32,
    /// "others" for writing, "straightLine" for the ruler, "0001" the filled box behind a
    /// heading, "0000" the frame of a link, "fiveStarsSignal" a star.
    pub kind: String,
    /// The box around the ink in pixels of the page: left, top, middle x, middle y, right, bottom.
    pub bounds: [i32; 6],
    /// How many units of the pen's digitizer the page is high and wide.
    pub range: [u32; 2],
    /// Where the pen went, in those units: down from the top edge, then left from the RIGHT
    /// edge. `pixels` turns them into pixels.
    pub points: Vec<[u32; 2]>,
    /// How hard the pen pressed at each point, 0 to 4095.
    pub pressures: Vec<u16>,
    /// How the pen leaned at each point.
    pub tilts: Vec<[i16; 2]>,
    /// A 1 for each point, in every sample.
    pub drawn: Vec<u8>,
    /// 0 while the stroke is on the page; below zero once it was erased (-99), cut by the
    /// eraser (-4, its pieces follow as strokes without points), moved (-3) or deleted (-16).
    pub status: i32,
    /// The tool or action that made the record: 601 to 604 erasers and lasso, 400 a heading.
    pub operation: i32,
    /// The number of the stroke on its page, counted up from 1.
    pub number: i32,
    /// The outline of the ink as the tablet drew it: closed rings, in pixels of the page.
    pub contour: Vec<Vec<[f32; 2]>>,
    /// The record as read, or as `ink` made it; the fields above are written over it.
    pub record: Vec<u8>,
}

const HEAD: usize = 208;
/// The parts after the head up to the contour: whether a count leads them, and the size of an
/// entry (or of the whole part).
const PARTS: [(bool, usize); 10] =
    [(true, 24), (true, 8), (true, 2), (true, 4), (true, 1), (true, 8), (true, 4), (false, 52), (true, 4), (false, 10)];

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// Where each of PARTS starts in a record, then the contour, then the rest.
fn cuts(record: &[u8]) -> Option<[usize; 12]> {
    let (mut cuts, mut at) = ([0; 12], HEAD);
    let counted = |at: usize, size: usize| at.checked_add(4)?.checked_add((u32_at(record, at)? as usize).checked_mul(size)?);
    for (i, &(count, size)) in PARTS.iter().enumerate() {
        cuts[i] = at;
        at = if count { counted(at, size)? } else { at + size };
    }
    cuts[10] = at;
    let rings = u32_at(record, at)?;
    at += 4;
    for _ in 0..rings {
        at = counted(at, 8)?;
    }
    cuts[11] = at;
    (at <= record.len()).then_some(cuts)
}

fn le<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    bytes[at..at + N].try_into().unwrap()
}

/// The entries of the counted list at `at`, `N` bytes each. `cuts` has checked that they are there.
fn list<const N: usize>(record: &[u8], at: usize) -> impl Iterator<Item = [u8; N]> + '_ {
    let count = u32_at(record, at).unwrap_or(0) as usize;
    record[at + 4..at + 4 + count * N].chunks_exact(N).map(|entry| entry.try_into().unwrap())
}

fn count(out: &mut Vec<u8>, count: usize) {
    out.extend((count as u32).to_le_bytes());
}

/// How many digitizer units a page of `size` pixels is high and wide. The four known pages
/// are the table Ratta publishes (docs.supernote.com, "Coordinate System", as quoted by the
/// reference); the samples agree with it.
fn range(size: (usize, usize)) -> [u32; 2] {
    match size {
        (1404, 1872) => [15819, 11864],
        (1872, 1404) => [11864, 15819],
        (1920, 2560) => [21632, 16224],
        (2560, 1920) => [16224, 21632],
        (width, height) => [(height * 845 / 100) as u32, (width * 845 / 100) as u32],
    }
}

/// An ink record with nothing in it, for a page of `size` pixels: what `ink` lays its fields
/// over. Every value is the one the reference documents as the same in all strokes, and the
/// end is the longest form seen, the one tablets of late 2026 write.
fn template(size: (usize, usize)) -> Vec<u8> {
    let mut record = vec![0; HEAD];
    for (at, value) in [(12, 10), (20, 32), (24, u32::MAX), (124, 26), (188, 1)] {
        record[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    record[136..149].copy_from_slice(b"superNoteNote");
    let ints = |record: &mut Vec<u8>, values: &[i32]| values.iter().for_each(|value| record.extend(value.to_le_bytes()));
    ints(&mut record, &[0; 7]); // seven empty lists: areas, points, pressures, tilts, drawn and two more
    ints(&mut record, &[0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 1, 1]); // status, operation, number; never moved
    ints(&mut record, &[0]);
    record.extend([0; 10]);
    ints(&mut record, &[0]); // the contour
    ints(&mut record, &[1, -1, -1, -1, -1]); // one ring, with no ring before, after, inside or around it
    ints(&mut record, &[-1]);
    record.extend(1f64.to_le_bytes());
    ints(&mut record, &[0]);
    record.push(0);
    ints(&mut record, &[0, size.0 as i32, size.1 as i32, 0]);
    record.push(0);
    record.extend(b"\x04\0\0\0none\x04\0\0\0none\0\0\0\0");
    ints(&mut record, &[3, 2, 0, 0, 0, 0]);
    record.extend([0; 5]);
    record
}

/// The outline of a line `half` a width to each side of `line`.
// shortcut: one width all along, flat ends and corners between whole pixels, where a tablet
// stores the edge of the ink it drew (wider where the pen pressed harder, round ends, whole
// pixels); upgrade when a tablet shows our strokes thinner or shorter than we drew them.
fn outline(line: &[(f32, f32)], half: f32) -> Vec<[f32; 2]> {
    let last = line.len().saturating_sub(1);
    let side = |sign: f32| {
        move |i: usize| {
            let (before, after) = (line[i.saturating_sub(1)], line[(i + 1).min(last)]);
            let (dx, dy) = (after.0 - before.0, after.1 - before.1);
            let length = (dx * dx + dy * dy).sqrt();
            // A dot has no direction: a square around it.
            let (nx, ny) = if length > 0.0 { (-dy / length, dx / length) } else { (0.0, 1.0) };
            [line[i].0 + sign * half * nx, line[i].1 + sign * half * ny]
        }
    };
    match line {
        [] => Vec::new(),
        [(x, y)] => [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(dx, dy)| [x + half * dx, y + half * dy]).to_vec(),
        _ => (0..=last).map(side(1.0)).chain((0..=last).rev().map(side(-1.0))).collect(),
    }
}

impl Stroke {
    /// A new stroke of ink on a page of `size` pixels (as the page is stored, see
    /// `Notebook::page_size`): `points` are x, y in pixels and the pressure, 0 to 4095.
    /// `page` and `number` are 1 until the caller says otherwise.
    pub fn ink(size: (usize, usize), pen: u32, colour: u32, thickness: u32, points: &[(f32, f32, u16)]) -> Stroke {
        let range = range(size);
        let unit = range[0] as f32 / size.1 as f32;
        // How wide a tablet draws a pen, for its set width: the old ink pen wider, the newer
        // one and the calligraphy pen narrower (the middle of the outlines of 11,000 strokes
        // of tablets of 2026; supernote-typescript's width tables say much the same).
        let drawn = match pen {
            1 => 1.6,
            pen::CALLIGRAPHY => 0.42,
            pen::INK => 0.76,
            _ => 1.0,
        };
        let half = thickness as f32 / 200.0 * drawn;
        let line: Vec<(f32, f32)> = points.iter().map(|&(x, y, _)| (x, y)).collect();
        let most = |pick: fn(&(f32, f32)) -> f32, most: fn(f32, f32) -> f32| line.iter().map(pick).reduce(most).unwrap_or(0.0);
        let (left, top) = ((most(|p| p.0, f32::min) - half).round() as i32, (most(|p| p.1, f32::min) - half).round() as i32);
        let (right, bottom) = ((most(|p| p.0, f32::max) + half).round() as i32, (most(|p| p.1, f32::max) + half).round() as i32);
        Stroke {
            pen,
            colour,
            thickness,
            page: 1,
            class: INK,
            layer: 0,
            kind: "others".into(),
            bounds: [left, top, (left + right) / 2, (top + bottom) / 2, right, bottom],
            range,
            points: line.iter().map(|&(x, y)| [(y * unit).round() as i32 as u32, ((size.0 as f32 - x) * unit).round() as i32 as u32]).collect(),
            pressures: points.iter().map(|point| point.2).collect(),
            tilts: vec![[0, 0]; points.len()],
            drawn: vec![1; points.len()],
            status: 0,
            operation: 0,
            number: 1,
            contour: vec![outline(&line, half)],
            record: template(size),
        }
    }

    /// The points in pixels of the page as it is stored, `size` wide and high.
    pub fn pixels(&self, size: (usize, usize)) -> Vec<(f32, f32)> {
        let unit = self.range[0].max(1) as f32 / size.1 as f32;
        // A point left of or above the page's edge is stored as a negative number.
        self.points.iter().map(|&[down, left]| (size.0 as f32 - left as i32 as f32 / unit, down as i32 as f32 / unit)).collect()
    }

    /// Whether a tablet draws this record: ink or a shape that is still on the page, and not
    /// the path of an eraser, a lasso or the frame of a link. (The rule of the reference.)
    pub fn shown(&self) -> bool {
        self.status >= 0 && self.class >= 0 && self.pen != 4 && self.colour != colour::ERASER && self.kind != "0000"
    }

    /// Takes a record apart; nothing if it is not laid out as the reference documents.
    pub fn decode(record: &[u8]) -> Option<Stroke> {
        let cuts = cuts(record)?;
        let (int, uint) = (|at| i32::from_le_bytes(le(record, at)), |at| u32::from_le_bytes(le(record, at)));
        let kind = &record[48..100];
        let (mut contour, mut at) = (Vec::new(), cuts[10] + 4);
        while at < cuts[11] {
            let ring: Vec<[f32; 2]> = list::<8>(record, at).map(|p| [f32::from_le_bytes(le(&p, 0)), f32::from_le_bytes(le(&p, 4))]).collect();
            at += 4 + 8 * ring.len();
            contour.push(ring);
        }
        Some(Stroke {
            pen: uint(0),
            colour: uint(4),
            thickness: uint(8),
            page: uint(28),
            class: int(40),
            layer: uint(44),
            kind: String::from_utf8_lossy(kind.split(|&b| b == 0).next().unwrap_or_default()).into_owned(),
            bounds: core::array::from_fn(|i| int(100 + 4 * i)),
            range: [uint(128), uint(132)],
            points: list::<8>(record, cuts[1]).map(|p| [u32::from_le_bytes(le(&p, 0)), u32::from_le_bytes(le(&p, 4))]).collect(),
            pressures: list::<2>(record, cuts[2]).map(u16::from_le_bytes).collect(),
            tilts: list::<4>(record, cuts[3]).map(|t| [i16::from_le_bytes(le(&t, 0)), i16::from_le_bytes(le(&t, 2))]).collect(),
            drawn: record[cuts[4] + 4..cuts[5]].to_vec(),
            status: int(cuts[7]),
            operation: int(cuts[7] + 4),
            number: int(cuts[7] + 8),
            contour,
            record: record.to_vec(),
        })
    }

    /// The record: `record` with the fields laid over it. A `record` that is none (empty, say,
    /// in a stroke put together by hand) counts as a new stroke's.
    pub fn encode(&self) -> Vec<u8> {
        let blank;
        let (base, cuts) = match cuts(&self.record) {
            Some(cuts) => (&self.record, cuts),
            None => {
                let side = |units: u32| units as usize * 100 / 845;
                blank = template((side(self.range[1]), side(self.range[0])));
                (&blank, cuts(&blank).unwrap())
            }
        };
        let mut out = base[..HEAD].to_vec();
        let head = [(0, self.pen), (4, self.colour), (8, self.thickness), (28, self.page), (40, self.class as u32), (44, self.layer)];
        let bounds = self.bounds.iter().enumerate().map(|(i, &bound)| (100 + 4 * i, bound as u32));
        for (at, value) in head.into_iter().chain(bounds).chain([(128, self.range[0]), (132, self.range[1])]) {
            out[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        // The kind is text that ends in a zero byte, 52 bytes with it. What follows the zero
        // is whatever the tablet's memory held, and stays while the kind does.
        let kind = &self.kind.as_bytes()[..self.kind.len().min(51)];
        if out[48..100].split(|&byte| byte == 0).next() != Some(kind) {
            out[48..100].fill(0);
            out[48..48 + kind.len()].copy_from_slice(kind);
        }
        out.extend(&base[cuts[0]..cuts[1]]);
        count(&mut out, self.points.len());
        self.points.iter().flatten().for_each(|value| out.extend(value.to_le_bytes()));
        count(&mut out, self.pressures.len());
        self.pressures.iter().for_each(|value| out.extend(value.to_le_bytes()));
        count(&mut out, self.tilts.len());
        self.tilts.iter().flatten().for_each(|value| out.extend(value.to_le_bytes()));
        count(&mut out, self.drawn.len());
        out.extend(&self.drawn);
        out.extend(&base[cuts[5]..cuts[7]]);
        [self.status, self.operation, self.number].iter().for_each(|value| out.extend(value.to_le_bytes()));
        out.extend(&base[cuts[7] + 12..cuts[10]]);
        count(&mut out, self.contour.len());
        for ring in &self.contour {
            count(&mut out, ring.len());
            ring.iter().flatten().for_each(|value| out.extend(value.to_le_bytes()));
        }
        out.extend(&base[cuts[11]..]);
        out
    }
}

/// The strokes of a `TOTALPATH` block; nothing unless every record of it can be taken apart.
pub fn decode(block: &[u8]) -> Option<Vec<Stroke>> {
    let (mut strokes, mut at) = (Vec::new(), 4usize);
    for _ in 0..u32_at(block, 0)? {
        let end = (at + 4).checked_add(u32_at(block, at)? as usize)?;
        strokes.push(Stroke::decode(block.get(at + 4..end)?)?);
        at = end;
    }
    (at == block.len()).then_some(strokes)
}

/// The `TOTALPATH` block of `strokes`.
pub fn encode(strokes: &[Stroke]) -> Vec<u8> {
    let mut block = (strokes.len() as u32).to_le_bytes().to_vec();
    for stroke in strokes {
        let record = stroke.encode();
        count(&mut block, record.len());
        block.extend(record);
    }
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_beyond_the_edge_is_negative_not_huge() {
        let mut s = Stroke::ink((1404, 1872), 1, 0, 300, &[(10.0, 10.0, 1000), (20.0, 20.0, 1000)]);
        s.points[0] = [(-5i32) as u32, s.points[0][1]];
        let y = s.pixels((1404, 1872))[0].1;
        assert!((-1.0..=0.0).contains(&y), "{y}");
    }

    #[test]
    fn a_new_stroke_there_and_back() {
        let size = (1404, 1872);
        let mut stroke = Stroke::ink(size, pen::NEEDLE, colour::BLACK, 500, &[(100.0, 200.0, 900), (300.0, 200.0, 2000), (300.0, 400.0, 4095)]);
        (stroke.page, stroke.number) = (3, 7);
        let block = encode(&[stroke.clone(), stroke.clone()]);
        let read = decode(&block).unwrap();
        assert_eq!(read.len(), 2);
        // Everything but the record itself, which is the template before and the whole after.
        assert_eq!(Stroke { record: stroke.record.clone(), ..read[0].clone() }, stroke);
        assert_eq!(read[0].encode(), stroke.encode());
        // The layout, byte for byte where the reference names the place.
        let record = stroke.encode();
        assert_eq!(record.len(), 208 + 4 + (4 + 24) + (4 + 6) + (4 + 12) + (4 + 3) + 8 + 52 + 4 + 10 + (4 + 4 + 48) + 20 + 17 + 4 + 13 + 20 + 4 + 20 + 5);
        assert_eq!(&record[..12], [10, 0, 0, 0, 0, 0, 0, 0, 0xf4, 1, 0, 0]);
        assert_eq!((&record[28..32], &record[40..44], &record[48..55]), (&[3, 0, 0, 0][..], &5000i32.to_le_bytes()[..], &b"others\0"[..]));
        assert_eq!(&record[128..136], [0xcb, 0x3d, 0, 0, 0x58, 0x2e, 0, 0]); // 15819 and 11864
        assert_eq!(&record[208..216], [0, 0, 0, 0, 3, 0, 0, 0]); // no areas, three points
        // Pixels come back to within a digitizer unit (an eighth of a pixel).
        let pixels = read[0].pixels(size);
        for (got, want) in pixels.iter().zip([(100.0, 200.0), (300.0, 200.0), (300.0, 400.0)]) {
            assert!((got.0 - want.0).abs() < 0.13 && (got.1 - want.1).abs() < 0.13, "{got:?} {want:?}");
        }
        // The box is the line and half its width; the outline goes around the line.
        assert_eq!(stroke.bounds, [98, 198, 200, 300, 303, 403]);
        assert_eq!(stroke.contour[0].len(), 6);
        assert!(stroke.contour[0].iter().all(|&[x, y]| (97.0..304.0).contains(&x) && (197.0..404.0).contains(&y)));
        // The ink pen is drawn narrower than it is set.
        assert_eq!(Stroke::ink(size, pen::INK, 0, 500, &[(100.0, 200.0, 0), (300.0, 200.0, 0)]).bounds, [98, 198, 200, 200, 302, 202]);
        assert!(stroke.shown() && !Stroke { status: -99, ..stroke.clone() }.shown() && !Stroke { colour: colour::ERASER, ..stroke.clone() }.shown());
    }

    #[test]
    fn the_other_pages() {
        // A Manta page, and a dot.
        let dot = Stroke::ink((1920, 2560), pen::NEEDLE, colour::DARK, 200, &[(10.0, 20.0, 100)]);
        assert_eq!(dot.range, [21632, 16224]);
        assert_eq!(dot.contour[0], [[9.0, 19.0], [11.0, 19.0], [11.0, 21.0], [9.0, 21.0]]);
        let at = dot.pixels((1920, 2560))[0];
        assert!((at.0 - 10.0).abs() < 0.13 && (at.1 - 20.0).abs() < 0.13, "{at:?}");
        // A stroke put together by hand has no record: it is written as a new one.
        let bare = Stroke { record: Vec::new(), ..dot.clone() };
        assert_eq!(bare.encode(), dot.encode());
        // The kind is cut to what fits.
        let long = Stroke { kind: "k".repeat(80), ..dot.clone() };
        assert_eq!(Stroke::decode(&long.encode()).unwrap().kind, "k".repeat(51));
        // What a tablet left behind the kind stays, until the kind changes.
        let mut record = dot.encode();
        record[60] = 7;
        let read = Stroke::decode(&record).unwrap();
        assert_eq!((read.kind.as_str(), read.encode() == record), ("others", true));
        assert_eq!(Stroke { kind: "straightLine".into(), ..read }.encode()[48..62], *b"straightLine\0\0");
    }

    #[test]
    fn broken_blocks() {
        let stroke = Stroke::ink((1404, 1872), pen::INK, 0, 500, &[(1.0, 2.0, 3)]);
        let block = encode(&[stroke]);
        assert!(decode(&block).is_some());
        assert_eq!(decode(&[0, 0, 0, 0]), Some(Vec::new()));
        // Cut short anywhere, or with something left over: not a block we know.
        for length in 0..block.len() {
            assert_eq!(decode(&block[..length]), None, "{length}");
        }
        assert_eq!(decode(&[&block[..], &[0]].concat()), None);
        // A count of points that runs past the end, and one too large to add up.
        for count in [5u32, u32::MAX] {
            let mut broken = block.clone();
            broken[8 + 212..8 + 216].copy_from_slice(&count.to_le_bytes());
            assert_eq!(decode(&broken), None);
        }
    }

    /// A stroke of `ink` against the tablets' own records of the same line, part by part,
    /// over the notebooks in $SUPERNOTE_FIXTURES (see tests/notebooks.rs). Held to the records
    /// that end the way the newest tablets end them, as `template` does.
    #[test]
    fn new_ink_is_like_theirs() {
        let names = ["head", "areas", "points", "pressures", "tilts", "drawn", "list a", "list b", "52 bytes", "list c", "10 bytes", "contour", "rest"];
        let (mut same, mut newest, mut all, mut inked) = ([0usize; 13], 0usize, 0usize, Vec::new());
        let folders = std::env::var("SUPERNOTE_FIXTURES").unwrap_or_default();
        for folder in folders.split(':').filter(|folder| !folder.is_empty()) {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let Ok(notebook) = crate::Notebook::read(&std::fs::read(entry.path()).unwrap_or_default()) else { continue };
                for (index, page) in notebook.pages.iter().enumerate() {
                    let size = notebook.page_size(index);
                    let ink = |stroke: &&Stroke| stroke.class == INK && stroke.kind == "others" && stroke.status == 0 && !stroke.points.is_empty();
                    for theirs in page.strokes().unwrap_or_default().iter().filter(ink) {
                        let line: Vec<(f32, f32, u16)> = theirs.pixels(size).iter().zip(&theirs.pressures).map(|(&(x, y), &pressure)| (x, y, pressure)).collect();
                        let mut ours = Stroke::ink(size, theirs.pen, theirs.colour, theirs.thickness, &line);
                        (ours.page, ours.number, ours.layer) = (theirs.page, theirs.number, theirs.layer);
                        // How much ink the two outlines enclose (the shoelace formula).
                        let area = |ring: &Vec<[f32; 2]>| (0..ring.len()).map(|i| (ring[i], ring[(i + 1) % ring.len()])).map(|(a, b)| (a[0] * b[1] - b[0] * a[1]) as f64).sum::<f64>().abs() / 2.0;
                        let areas = (area(&ours.contour[0]), theirs.contour.first().map_or(0.0, area));
                        let (ours, theirs) = (ours.encode(), &theirs.record);
                        let (a, b) = (cuts(&ours).unwrap(), cuts(theirs).unwrap());
                        let part = |record: &[u8], cuts: &[usize; 12], i: usize| {
                            let ends = [&[0][..], &cuts[..], &[record.len()]].concat();
                            record[ends[i]..ends[i + 1]].to_vec()
                        };
                        all += 1;
                        // One ring around the ink, and the end of the newest tablets.
                        if u32_at(theirs, b[10]) != Some(1) || part(theirs, &b, 12).len() != part(&ours, &a, 12).len() {
                            continue;
                        }
                        newest += 1;
                        inked.push(areas.0 / areas.1.max(0.001));
                        for i in 0..13 {
                            let (mut mine, mut device) = (part(&ours, &a, i), part(theirs, &b, i));
                            if i == 0 {
                                // Not the box around the ink (ours is around the line,
                                // theirs around the ink), nor what lies behind the kind.
                                mine[55..124].fill(0);
                                device[55..124].fill(0);
                            }
                            // The points, to within a unit.
                            let unit = |bytes: &[u8]| u32::from_le_bytes(le(bytes, 0));
                            let near = i == 2 && mine.len() == device.len() && mine.chunks(4).zip(device.chunks(4)).all(|(m, d)| unit(m).abs_diff(unit(d)) <= 1);
                            same[i] += usize::from(mine == device || near);
                            // Tilts we have none, the outline is our own, and a few of
                            // theirs have areas, an operation, a last byte set, a point not
                            // drawn, or points off the page (which wrap around in theirs).
                            assert!(mine == device || near || [1, 2, 4, 5, 8, 10, 11].contains(&i), "{}", names[i]);
                        }
                    }
                }
            }
        }
        println!("new_ink_is_like_theirs: {newest} of {all} ink strokes are of the newest tablets and have one ring");
        if newest > 0 {
            names.iter().zip(same).for_each(|(name, same)| println!("new_ink_is_like_theirs:   {name}: {same} the same"));
            inked.sort_by(f64::total_cmp);
            let middle = inked[inked.len() / 2];
            println!("new_ink_is_like_theirs:   our outline encloses {middle:.2} times the area of theirs, for the stroke in the middle");
            assert!((0.7..1.4).contains(&middle));
            assert!(same[2] * 1000 >= newest * 999);
        }
    }
}
