// SPDX-License-Identifier: Apache-2.0
//! Sets a chapter's blocks as pages, the way a paperback is set: one column with wide
//! margins, lines set flush on both sides and words divided by the rules of their language, a
//! paragraph's first line drawn in, headings larger, bold and ragged with white around them,
//! lists and quotes moved in, pictures in the middle of the column. The tablet's own typeface.
//! That is the default look; what of it can be set otherwise is in `style`.
//!
//! shortcut: each line is filled by itself, not the paragraph as a whole (`paragraph-breaker`
//! does that, for several times the time); a page may end on a paragraph's first line or begin
//! with its last one.

use crate::{epub::{self, Block, Chapter, Piece}, picture, store::Place, style::{Set, Style}};
use hypher::Lang;
use std::borrow::Cow;
use ui::{Canvas, Face, Rect, Type, BLACK, WHITE};

/// One thing at its place on a page.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    /// `y` is the top of the capital letters, `gap` the white between two words; `items` are
    /// the numbers of the words' pieces (none for a list's bullet).
    Text { x: i32, y: i32, kind: Type, text: String, gap: f32, items: Vec<usize> },
    Picture { place: Rect, name: String },
}

/// A page of a book: which chapter it is of, the number of the first thing on it (see
/// [`Block`]), and what stands where.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub chapter: usize,
    pub first: usize,
    pub parts: Vec<Part>,
}

/// The column the text stands in on a page of that size (the left one of two): unless it is set
/// otherwise with a margin of a centimetre or more at the sides, white above and below (below,
/// what is left of a line adds to it), and never more than some sixty letters wide.
pub fn column(width: i32, height: i32, style: &Style) -> Rect {
    let (px, mm) = (style.px(), |set| style.get(set) * 300 * 10 / 254);
    let (sides, count) = (if style.on(Set::Sides) { mm(Set::Sides) } else { width / 11 }, 1 + two(width, height, style) as i32);
    let between = gutter(style) * (count - 1);
    let w = (width - 2 * sides - between) / count;
    let w = if style.on(Set::Sides) { w } else { w.min(30 * px) };
    // Upright these are a thirteenth and a fourteenth of the height; lying they stay as large,
    // so that the bar and the foot, when they are brought up, do not cut through a line.
    let (top, bottom) = if style.on(Set::Ends) { (mm(Set::Ends), mm(Set::Ends)) } else { (144.min(height / 6), 134.min(height / 6)) };
    Rect::new((width - w * count - between) / 2, top, w, height - top - bottom)
}

/// Whether two columns stand beside each other: only on a lying screen, upright they are too narrow.
fn two(width: i32, height: i32, style: &Style) -> bool {
    width > height && style.on(Set::Columns)
}

/// The white between two columns.
fn gutter(style: &Style) -> i32 {
    style.px() * 2
}

/// Letters of one face on a line: how wide its words are together, how many spaces it has,
/// and which piece each word begins with.
struct Run {
    face: Face,
    text: String,
    wide: i32,
    gaps: i32,
    items: Vec<usize>,
}

/// A line of a paragraph, and the number of its first piece. `full`: it is to reach the edge.
struct Line {
    runs: Vec<Run>,
    first: usize,
    full: bool,
}

impl Line {
    fn new(first: usize, full: bool) -> Self {
        Self { runs: Vec::new(), first, full }
    }

    fn wide(&self) -> i32 {
        self.runs.iter().map(|run| run.wide).sum()
    }

    fn gaps(&self) -> i32 {
        self.runs.iter().map(|run| run.gaps).sum()
    }

    fn add(&mut self, face: Face, text: &str, wide: i32, piece: usize) {
        match self.runs.last_mut() {
            Some(run) if run.face == face => {
                run.items.extend(run.text.ends_with(' ').then_some(piece));
                run.text.push_str(text);
                run.wide += wide;
            }
            _ => self.runs.push(Run { face, text: text.to_string(), wide, gaps: 0, items: vec![piece] }),
        }
    }

    /// The white between its words that makes it `room` wide, or `space` if that would tear it apart.
    fn gap(&self, room: i32, space: i32) -> f32 {
        let gap = (room - self.wide()) as f32 / self.gaps().max(1) as f32;
        if self.full && gap <= (space * WIDEST / 10) as f32 { gap } else { space as f32 }
    }
}

/// The widest white between two words, in tenths of a space: a line that needs more stays ragged.
const WIDEST: i32 = 30;
/// Up to here a line is good enough to move its next word down whole instead of dividing it. For
/// a paragraph's last word, whose end would stand alone, that is anything not torn apart.
const GOOD: i32 = 20;

/// The letters from byte `from` to byte `to` of the word that `pieces` are together: each
/// piece's share of them, without the soft hyphens.
fn cut(pieces: &[Piece], from: usize, to: usize) -> impl Iterator<Item = (usize, Face, Cow<'_, str>)> {
    let mut start = 0;
    pieces.iter().enumerate().filter_map(move |(n, piece)| {
        let (a, b) = (from.saturating_sub(start), to.saturating_sub(start).min(piece.text.len()));
        start += piece.text.len();
        let text = piece.text.get(a..b).filter(|text| !text.is_empty())?;
        Some((n, piece.face, if text.contains('\u{ad}') { text.replace('\u{ad}', "").into() } else { text.into() }))
    })
}

/// Where the word `text` may be divided: how many bytes stand before the break, and whether a
/// hyphen is drawn there. At its soft hyphens if it has any, else by the rules of `lang`; and
/// after a dash. An address is left alone: a hyphen in it would look like a part of it.
fn breaks(text: &str, lang: Option<Lang>) -> Vec<(usize, bool)> {
    let mut breaks: Vec<(usize, bool)> = text.match_indices('\u{ad}').map(|(at, _)| (at, true)).filter(|&(at, _)| text[at..].contains(|letter| letter != '\u{ad}')).collect();
    if text.contains(['/', '@', '\\', '_']) {
        return breaks;
    }
    let (rules, mut at) = (lang.filter(|_| breaks.is_empty()), 0);
    for part in text.split_inclusive(|letter: char| !letter.is_alphabetic()) {
        let run = part.trim_end_matches(|letter: char| !letter.is_alphabetic());
        if let Some(lang) = rules {
            let mut inside = at;
            for syllable in hypher::hyphenate(run, lang) {
                inside += syllable.len();
                if inside < at + run.len() {
                    breaks.push((inside, true));
                }
            }
        }
        let (before, rest) = text.split_at(at + part.len());
        at = before.len();
        let after = match part.chars().last() {
            Some('-' | '\u{2010}') => !run.is_empty() && rest.chars().take(2).filter(|letter| letter.is_alphanumeric()).count() == 2,
            Some(dash @ ('–' | '—')) => at > dash.len_utf8() && !rest.starts_with(char::is_whitespace) && rest.contains(char::is_alphanumeric),
            _ => false,
        };
        if after {
            breaks.push((at, false));
        }
    }
    breaks.sort();
    breaks
}

/// Breaks `pieces` into lines of at most `room` pixels, the first one `indent` shorter.
/// `kind` gives the type for a piece's face, `space` is the least white between two words.
/// Widths are summed word by word, each rounded up, so a line is never drawn wider than
/// counted here. `flush`: the lines are to be stretched. `divide`: words are divided to fill
/// them; else only a word longer than a line is.
fn lines(pieces: &[Piece], kind: impl Fn(Face) -> Type, space: i32, room: i32, indent: i32, flush: bool, divide: bool) -> Vec<Line> {
    let dash = kind(Face::Regular).width("-").max(kind(Face::Bold).width("-"));
    let (mut lines, mut n) = (Vec::<Line>::new(), 0);
    while n < pieces.len() {
        // A word: this piece and those glued to it.
        let end = (n + 1..pieces.len()).find(|&next| !pieces[next].glue).unwrap_or(pieces.len());
        let word = &pieces[n..end];
        if lines.is_empty() || word[0].line {
            if let Some(line) = lines.last_mut() {
                line.full = false;
            }
            lines.push(Line::new(n, flush));
        }
        let wide = |from: usize, to: usize| cut(word, from, to).map(|(_, face, text)| kind(face).width(&text)).sum::<i32>();
        // What is still to be set of it, in bytes; once around for every line it stands on.
        let (mut from, long) = (0, word.iter().map(|piece| piece.text.len()).sum::<usize>());
        let (all, mut divided) = (wide(0, long), None);
        while from < long {
            let room = room - if lines.len() == 1 { indent } else { 0 };
            let line = lines.last_mut().unwrap();
            let (alone, gaps, filled) = (line.runs.is_empty(), line.gaps(), line.wide());
            let enough = if end < pieces.len() { GOOD } else { WIDEST };
            let left = room - filled - if alone { 0 } else { (gaps + 1) * space };
            // No letter is so narrow that more bytes than pixels fit: a book's worth of letters
            // without a space is not measured again for every line of it.
            let fits = |to: usize, more: i32| (to - from) as i32 <= left && wide(from, to) + more <= left;
            let whole = if from == 0 { all <= left } else { fits(long, 0) };
            let to = if whole {
                Some((long, false))
            } else if alone || divide && room - filled > gaps * space * enough / 10 {
                let (whole, breaks) = divided.get_or_insert_with(|| {
                    let whole: String = word.iter().map(|piece| piece.text.as_str()).collect();
                    let breaks = breaks(&whole, word[0].lang);
                    (whole, breaks)
                });
                let next = breaks.partition_point(|&(at, _)| at <= from);
                let best = breaks[next..].iter().take_while(|&&(at, hyphen)| fits(at, if hyphen { dash } else { 0 })).last().copied();
                // Longer than a line and nowhere to divide it (an address, a formula): where the line ends.
                best.or_else(|| {
                    let mut letters = whole[from..].char_indices().map(|(at, letter)| from + at + letter.len_utf8());
                    let first = letters.next().filter(|_| alone)?;
                    Some((letters.take_while(|&at| fits(at, 0)).last().unwrap_or(first), false))
                })
            } else {
                None
            };
            if let Some((to, hyphen)) = to {
                if let Some(run) = line.runs.last_mut() {
                    run.text.push(' ');
                    run.gaps += 1;
                }
                for (piece, face, text) in cut(word, from, to) {
                    line.add(face, &text, if word.len() == 1 && to - from == long { all } else { kind(face).width(&text) }, n + piece);
                }
                if let Some(run) = line.runs.last_mut().filter(|_| hyphen) {
                    run.text.push('-');
                    run.wide += kind(run.face).width("-");
                }
                from = to;
            }
            if from < long {
                lines.push(Line::new(n + cut(word, from, long).next().map_or(0, |part| part.0), flush));
            }
        }
        n = end;
    }
    if let Some(line) = lines.last_mut() {
        line.full = false;
    }
    lines
}

/// What stands above the block being set: decides the white between them.
#[derive(Clone, Copy, PartialEq)]
enum Above {
    /// Nothing, or something that brought its own white (a picture, a gap).
    Clear,
    Body,
    List,
    Quote,
    /// A heading, and the white it wants under it.
    Head(i32),
}

/// The pages of chapter `number` on a screen of `width` x `height`.
pub fn chapter(blocks: &[Block], number: usize, width: i32, height: i32, style: &Style) -> Vec<Sheet> {
    let (px, column) = (style.px(), column(width, height, style));
    // The deepest list keeps half of a narrow column.
    let (lead, step) = (px * style.get(Set::Lines) / 100, (px * 3 / 2).min(column.w / 8));
    let apart = lead * style.get(Set::Apart) / 100;
    let foot = column.y + column.h;
    let mut sheets = vec![Sheet { chapter: number, first: 0, parts: Vec::new() }];
    // Where the next line's capitals begin, what was set last, the number of the next thing.
    let (mut y, mut above, mut count) = (column.y, Above::Clear, 0);
    // A chapter that opens with its heading begins lower on the page, as in a printed book.
    if matches!(blocks.first(), Some(Block::Text { head: 1..=2, .. })) {
        y += column.h / 9;
    }
    let blank = |sheets: &[Sheet]| sheets.last().is_none_or(|sheet| sheet.parts.is_empty());
    // A new page, unless the last one is still empty; `first` is the number of what comes on it.
    let turn = |sheets: &mut Vec<Sheet>, y: &mut i32, first: usize| {
        if blank(sheets) {
            sheets.last_mut().unwrap().first = first;
        } else {
            sheets.push(Sheet { chapter: number, first, parts: Vec::new() });
            *y = column.y;
        }
    };
    for block in blocks {
        match block {
            Block::Text { pieces, head, indent, mark } => {
                let (kind_px, line, before, after) = match head {
                    0 => (px, lead, 0, 0),
                    1 => (px * 8 / 5, px * 2, lead * 3 / 2, lead),
                    2 => (px * 13 / 10, px * 17 / 10, lead * 5 / 4, lead / 2),
                    _ => (px * 11 / 10, lead, lead, lead / 4),
                };
                // Without the book's bold and italics a heading is still one.
                let kind = |face| Type { face: if *head > 0 || style.on(Set::Faces) { face } else { Face::Regular }, px: kind_px };
                let (regular, bold) = (Type { face: Face::Regular, px: kind_px }, Type { face: Face::Bold, px: kind_px });
                let class = match (*head > 0, !mark.is_empty(), *indent > 0) {
                    (true, ..) => Above::Head(after),
                    (_, true, _) => Above::List,
                    (_, _, true) => Above::Quote,
                    _ => Above::Body,
                };
                let white = match (above, class) {
                    (Above::Clear, _) => 0,
                    (_, Above::Head(_)) => before,
                    (Above::Head(after), _) => after,
                    (was, is) if was == is => apart,
                    _ => apart.max(lead / 2),
                };
                let left = column.x + *indent as i32 * step;
                let drawn_in = if above == Above::Body && class == Above::Body { px.min(column.w / 8) } else { 0 };
                let (space, room) = (regular.width(" ").max(bold.width(" ")), column.x + column.w - left);
                let lines = lines(pieces, kind, space, room, drawn_in, *head == 0 && style.on(Set::Flush), *head == 0 && style.on(Set::Divide));
                // A heading stays with the two lines that follow it.
                let together = if *head > 0 { lines.len() as i32 * line + after + lead } else { 0 };
                if !blank(&sheets) && y + white + together + kind_px > foot {
                    turn(&mut sheets, &mut y, count);
                }
                if !blank(&sheets) {
                    y += white;
                }
                for (n, text) in lines.into_iter().enumerate() {
                    if y + kind_px > foot {
                        turn(&mut sheets, &mut y, count + text.first);
                    }
                    let parts = &mut sheets.last_mut().unwrap().parts;
                    if n == 0 && !mark.is_empty() {
                        parts.push(Part::Text { x: left - regular.width(mark) - px * 2 / 5, y, kind: regular, text: mark.clone(), gap: space as f32, items: Vec::new() });
                    }
                    let drawn_in = if n == 0 { drawn_in } else { 0 };
                    let gap = text.gap(room - drawn_in, space);
                    let mut x = (left + drawn_in) as f32;
                    for run in text.runs {
                        parts.push(Part::Text { x: x.round() as i32, y, kind: kind(run.face), text: run.text, gap, items: run.items.iter().map(|piece| count + piece).collect() });
                        x += run.wide as f32 + run.gaps as f32 * gap;
                    }
                    y += line;
                }
                above = class;
            }
            Block::Picture { name, w, h } => {
                // A picture made for a screen of 150 dots an inch is drawn twice as large here.
                let (w, h) = picture::within(*w, *h, (column.w as usize, column.h as usize), 2);
                let white = if blank(&sheets) { 0 } else { lead / 2 };
                if y + white + h as i32 > foot {
                    turn(&mut sheets, &mut y, count);
                }
                let top = y + if blank(&sheets) { 0 } else { white };
                let place = Rect::new(column.x + (column.w - w as i32) / 2, top, w as i32, h as i32);
                sheets.last_mut().unwrap().parts.push(Part::Picture { place, name: name.clone() });
                (y, above) = (top + h as i32 + lead * 3 / 4, Above::Clear);
            }
            Block::Gap => {
                if !blank(&sheets) {
                    y += lead;
                }
                above = Above::Clear;
            }
        }
        count += block.count();
    }
    sheets.retain(|sheet| !sheet.parts.is_empty());
    if !two(width, height, style) {
        return sheets;
    }
    // What was set so far are columns: every second one moves over to stand beside the one before.
    let mut columns = sheets.into_iter();
    std::iter::from_fn(|| {
        let mut sheet = columns.next()?;
        for mut part in columns.next().into_iter().flat_map(|right| right.parts) {
            match &mut part {
                Part::Text { x, .. } => *x += column.w + gutter(style),
                Part::Picture { place, .. } => place.x += column.w + gutter(style),
            }
            sheet.parts.push(part);
        }
        Some(sheet)
    }).collect()
}

/// All the pages of a book.
pub fn book(chapters: &[Chapter], width: i32, height: i32, style: &Style) -> Vec<Sheet> {
    chapters.iter().enumerate().flat_map(|(number, one)| chapter(&one.blocks, number, width, height, style)).collect()
}

/// The page that `place` (a chapter and the number of a thing in it) is on.
pub fn find(sheets: &[Sheet], place: Place) -> usize {
    sheets.iter().rposition(|sheet| (sheet.chapter, sheet.first) <= place).unwrap_or(0)
}

/// The words on a page: where each stands, from the top of its capitals to the line it stands
/// on, and the number of its piece.
pub fn words(sheet: &Sheet) -> Vec<(Rect, usize)> {
    let mut words = Vec::new();
    for part in &sheet.parts {
        if let Part::Text { x, y, kind, text, gap, items } = part {
            let mut pen = *x as f32;
            for (word, &item) in text.split(' ').zip(items) {
                let (at, wide) = (pen.round() as i32, kind.width(word));
                words.push((Rect::new(at, *y, wide, kind.cap()), item));
                pen += wide as f32 + gap;
            }
        }
    }
    words
}

/// What a chapter's words from piece `from` to piece `to` say, whole words at both ends, a line
/// for each paragraph.
pub fn said(blocks: &[Block], from: usize, to: usize) -> String {
    let (mut count, mut lines) = (0, Vec::new());
    for block in blocks {
        if let Block::Text { pieces, .. } = block {
            if from < count + pieces.len() && to >= count {
                let (mut a, mut b) = (from.saturating_sub(count), (to - count).min(pieces.len() - 1) + 1);
                while a > 0 && pieces[a].glue {
                    a -= 1;
                }
                while b < pieces.len() && pieces[b].glue {
                    b += 1;
                }
                lines.push(epub::words(&pieces[a..b]));
            }
        }
        count += block.count();
    }
    lines.join("\n")
}

/// Draws a page into a screen's white `pixels`. `file` gives a picture's file from the book;
/// without `smooth` letters have no grey edges, which the panel is slower to show.
pub fn draw(pixels: &mut [u32], width: i32, sheet: &Sheet, smooth: bool, file: &mut dyn FnMut(&str) -> Option<Vec<u8>>) {
    let mut canvas = Canvas::new(pixels, width, pixels.len() as i32 / width);
    for part in &sheet.parts {
        if let Part::Text { x, y, kind, text, gap, .. } = part {
            let mut pen = *x as f32;
            for word in text.split(' ') {
                let at = pen.round() as i32;
                pen += (canvas.text(word, at, *y, *kind, BLACK) - at) as f32 + gap;
            }
        }
    }
    if !smooth {
        pixels.iter_mut().for_each(|pixel| *pixel = if *pixel & 255 < 128 { BLACK } else { WHITE });
    }
    for part in &sheet.parts {
        if let Part::Picture { place, name } = part {
            if let Some(picture) = file(name).and_then(|file| picture::decode(&file)) {
                let mut picture = picture.scaled(place.w as usize, place.h as usize);
                picture.four(false);
                picture.onto(pixels, width as usize, place.x as usize, place.y as usize, 0);
            }
        }
    }
}
