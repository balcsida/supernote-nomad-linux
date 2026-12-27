// SPDX-License-Identifier: Apache-2.0
//! The notebook: pages of layers of pen strokes, marks on them (titles, keywords, links, text),
//! undo and redo, and the file it is kept in.
//! Nothing here knows about the screen: `cargo test` runs on a PC.

use std::{fs, io, path::Path, rc::Rc};

pub type Point = (i32, i32);
/// Left, top, right, bottom; the last two are just outside.
pub type Rect = (i32, i32, i32, i32);

/// The layers a page can have besides its background.
pub const LAYERS: usize = 4;
/// How many changes undo remembers.
const UNDO: usize = 200;

/// How a pen makes its line: one width; wider the harder it is pressed; one width and see-through
/// (what is under it stays readable); wide or thin with the direction, like a cut nib.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Pen {
    #[default]
    Fine,
    Ink,
    Marker,
    Nib,
}

const PENS: [(Pen, &str); 3] = [(Pen::Ink, "ink"), (Pen::Marker, "marker"), (Pen::Nib, "nib")];

/// One stroke of the pen. Points are pixels of the page held upright, 1404 wide and 1872 high,
/// whichever way the screen is turned.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stroke {
    pub pen: Pen,
    /// The width of the tip in pixels: of the whole line, or what the pen was set to.
    pub width: i32,
    /// 0 black to 255 white.
    pub grey: u8,
    /// A star drawn by hand, which the list of stars shows.
    pub star: bool,
    pub points: Vec<Point>,
    /// The width at each point, for a line that changes its width; else empty.
    pub widths: Vec<i32>,
}

impl Stroke {
    /// The width of the line where it arrives at point `i`.
    pub fn width_at(&self, i: usize) -> i32 {
        self.widths.get(i).copied().unwrap_or(self.width)
    }

    fn reach(&self) -> i32 {
        self.widths.iter().copied().max().unwrap_or(self.width) / 2
    }

    /// The same stroke with every point moved by `map` and its widths times `scale`.
    fn moved(&self, map: &dyn Fn(Point) -> Point, scale: f32) -> Stroke {
        let scaled = |width: i32| odd(width as f32 * scale);
        Stroke {
            points: self.points.iter().map(|&at| map(at)).collect(),
            widths: self.widths.iter().map(|&w| scaled(w)).collect(),
            width: scaled(self.width),
            ..self.clone()
        }
    }
}

/// The nearest odd width that is not wider: the pen's line has a middle pixel.
pub fn odd(width: f32) -> i32 {
    ((width.round() as i32).max(1) - 1) | 1
}

/// How wide a cut nib set to `width` draws when it comes to `at` along `line`: thin along its
/// cut, which points up and to the right. Nothing if it has not moved.
pub fn nib(width: i32, line: &[Point], at: Point) -> Option<i32> {
    let back = line.iter().rev().nth(2).or(line.first()).copied().unwrap_or(at);
    let (dx, dy) = ((at.0 - back.0) as f32, (at.1 - back.1) as f32);
    (dx != 0.0 || dy != 0.0).then(|| odd(width as f32 * (0.25 + 0.75 * (dx + dy).abs() / (dx.hypot(dy) * 2f32.sqrt()))))
}

/// The smallest rectangle around `strokes`, ink and all.
pub fn bounds<'a>(strokes: impl IntoIterator<Item = &'a Stroke>) -> Option<Rect> {
    let mut around: Option<Rect> = None;
    for stroke in strokes {
        let reach = stroke.reach();
        for &(x, y) in &stroke.points {
            let b = (x - reach, y - reach, x + reach + 1, y + reach + 1);
            around = Some(around.map_or(b, |a| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))));
        }
    }
    around
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A page of this notebook, by its `id`.
    Page(u32),
    /// Another notebook, by its path.
    File(String),
    Web(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A heading, shown in the table of contents; the number says how it is set off.
    Title(u8),
    Keyword(String),
    Link(Target),
    /// Typed text, and how many pixels a dot of its letters is.
    Text(i32, String),
}

/// Something said about a part of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub area: Rect,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub name: String,
    pub hidden: bool,
    pub strokes: Vec<Rc<Stroke>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Stays with the page when pages are moved; links point at it.
    pub id: u32,
    /// The name of the lines printed on the page; empty for blank paper.
    pub template: String,
    /// The page of the Supernote notebook that lies under this one.
    pub paper: Option<usize>,
    /// The pen strokes of that page were made strokes of this one (when the eraser or the
    /// lasso first came to it): the paper is shown without them.
    pub taken: bool,
    /// The template or paper is not shown.
    pub bare: bool,
    /// From the bottom one up; there is always one.
    pub layers: Vec<Layer>,
    /// The layer that is written on.
    pub layer: usize,
    pub marks: Vec<Mark>,
}

impl Page {
    fn new(id: u32) -> Self {
        let main = Layer { name: "Main".into(), hidden: false, strokes: Vec::new() };
        Self { id, template: String::new(), paper: None, taken: false, bare: false, layers: vec![main], layer: 0, marks: Vec::new() }
    }

    /// The strokes of the layer that is written on.
    pub fn strokes(&self) -> &Vec<Rc<Stroke>> {
        &self.layers[self.layer].strokes
    }

    fn strokes_mut(&mut self) -> &mut Vec<Rc<Stroke>> {
        &mut self.layers[self.layer].strokes
    }

    /// Nothing was written or marked on it.
    pub fn is_empty(&self) -> bool {
        self.marks.is_empty() && self.layers.iter().all(|layer| layer.strokes.is_empty())
    }
}

/// A change that undo can take back.
enum Edit {
    /// A page as it was before the change; after undo, as it was after it.
    Page(usize, Page),
    /// A page put in at a place (true) or taken out of it.
    Pages(usize, Page, bool),
    Move(usize, usize),
    /// Changes that are one step for undo.
    Many(Vec<Edit>),
}

pub struct Book {
    pub pages: Vec<Page>,
    /// A Supernote notebook whose pages lie under these.
    pub paper: Option<String>,
    /// The Supernote copy of this notebook that was last written next to it (`App::copy`):
    /// that file's `fingerprint`, and this book's text's (without this) when it was made.
    pub copy: Option<(u64, u64)>,
    /// The `print` of the Supernote notebook as it was when the pages were laid on its
    /// pages: only into that one can what was written here be written (`App::write_back`).
    pub laid: Option<u64>,
    /// The page that is open.
    pub page: usize,
    /// The id of the next new page.
    next: u32,
    undone: Vec<Edit>,
    done: Vec<Edit>,
}

impl Book {
    pub fn new() -> Self {
        Self { pages: vec![Page::new(1)], paper: None, copy: None, laid: None, page: 0, next: 2, undone: Vec::new(), done: Vec::new() }
    }

    pub fn open(&self) -> &Page {
        &self.pages[self.page]
    }

    /// Does `edit` (forward) or takes it back, and opens the page it changed.
    fn flip(&mut self, edit: &mut Edit, forward: bool) {
        match edit {
            Edit::Page(at, saved) => {
                core::mem::swap(&mut self.pages[*at], saved);
                self.page = *at;
            }
            Edit::Pages(at, page, insert) if *insert == forward => {
                self.pages.insert(*at, page.clone());
                self.page = *at;
            }
            Edit::Pages(at, ..) => {
                self.pages.remove(*at);
                self.page = (*at).min(self.pages.len() - 1);
            }
            Edit::Move(from, to) => {
                let (from, to) = if forward { (*from, *to) } else { (*to, *from) };
                let page = self.pages.remove(from);
                self.pages.insert(to, page);
                self.page = to;
            }
            // (The page that is open stays open.)
            Edit::Many(edits) => {
                let open = self.page;
                match forward {
                    true => edits.iter_mut().for_each(|edit| self.flip(edit, true)),
                    false => edits.iter_mut().rev().for_each(|edit| self.flip(edit, false)),
                }
                self.page = open;
            }
        }
    }

    /// Remembers a change that was just made.
    fn commit(&mut self, edit: Edit) {
        self.done.push(edit);
        if self.done.len() > UNDO {
            self.done.remove(0);
        }
        self.undone.clear();
    }

    /// Does a change to the list of pages and remembers it.
    fn arrange(&mut self, mut edit: Edit) {
        self.flip(&mut edit, true);
        self.commit(edit);
    }

    /// The open page, to change it: how it is now is remembered for undo. A change that is
    /// `joined` to the one before (the next bit of one rub with the eraser) is not a step of its own.
    pub fn edit(&mut self, joined: bool) -> &mut Page {
        if !joined {
            self.commit(Edit::Page(self.page, self.pages[self.page].clone()));
        }
        &mut self.pages[self.page]
    }

    /// Takes the last change back and opens its page; false if there is none.
    pub fn undo(&mut self) -> bool {
        let Some(mut edit) = self.done.pop() else { return false };
        self.flip(&mut edit, false);
        self.undone.push(edit);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(mut edit) = self.undone.pop() else { return false };
        self.flip(&mut edit, true);
        self.done.push(edit);
        true
    }

    /// Adds a stroke to the open page.
    pub fn draw(&mut self, stroke: Stroke) {
        self.edit(false).strokes_mut().push(Rc::new(stroke));
    }

    /// Rubs out every stroke of the open layer that comes within `reach` pixels of `at`; says
    /// whether there was one.
    pub fn erase(&mut self, at: Point, reach: i32, joined: bool) -> bool {
        let hit = |stroke: &Rc<Stroke>| {
            // A stroke of a single point is a line from that point to itself.
            let ends = stroke.points.iter().zip(stroke.points.iter().skip(1).chain(stroke.points.last()));
            ends.enumerate().any(|(i, (&a, &b))| {
                let reach = (reach + stroke.width_at(i + 1) / 2) as i64;
                distance2(a, b, at) <= reach * reach
            })
        };
        let any = self.open().strokes().iter().any(hit);
        if any {
            self.edit(joined).strokes_mut().retain(|stroke| !hit(stroke));
        }
        any
    }

    /// Rubs out the ink of the open layer within `reach` pixels of the way from `from` to `to`,
    /// and no more: what is left of a stroke stays, in pieces. Says whether there was any.
    pub fn rub(&mut self, from: Point, to: Point, reach: i32, joined: bool) -> bool {
        let near = |stroke: &Stroke| {
            let by = reach + stroke.reach() + 1;
            bounds([stroke]).is_some_and(|(l, t, r, b)| {
                from.0.max(to.0) + by >= l && from.0.min(to.0) - by < r && from.1.max(to.1) + by >= t && from.1.min(to.1) - by < b
            })
        };
        let mut left: Vec<Rc<Stroke>> = Vec::new();
        let mut any = false;
        for stroke in self.open().strokes() {
            let fine = if near(stroke) { resample(stroke) } else { Stroke::default() };
            let gone = |i: usize| {
                let reach = (reach + fine.width_at(i) / 2) as i64;
                distance2(from, to, fine.points[i]) <= reach * reach
            };
            if !(0..fine.points.len()).any(gone) {
                left.push(stroke.clone());
                continue;
            }
            any = true;
            let mut piece: Option<Stroke> = None;
            for i in 0..fine.points.len() {
                if gone(i) {
                    left.extend(piece.take().map(Rc::new));
                    continue;
                }
                let piece = piece.get_or_insert_with(|| Stroke { points: Vec::new(), widths: Vec::new(), star: false, ..fine.clone() });
                piece.points.push(fine.points[i]);
                piece.widths.extend(fine.widths.get(i));
            }
            left.extend(piece.map(Rc::new));
        }
        if any {
            *self.edit(joined).strokes_mut() = left;
        }
        any
    }

    /// Which strokes of the open layer lie inside the closed line `around`, by most of their points.
    pub fn inside(&self, around: &[Point]) -> Vec<usize> {
        let most = |stroke: &Stroke| 2 * stroke.points.iter().filter(|&&at| within(around, at)).count() > stroke.points.len();
        self.open().strokes().iter().enumerate().filter(|(_, stroke)| most(stroke)).map(|(i, _)| i).collect()
    }

    /// Takes the strokes `which` of the open layer away; `joined` as for `edit`.
    pub fn remove(&mut self, which: &[usize], joined: bool) {
        let mut place = 0..;
        self.edit(joined).strokes_mut().retain(|_| !which.contains(&place.next().unwrap_or(0)));
    }

    /// Takes everything written on the open layer away; false if it is empty.
    pub fn clear(&mut self) -> bool {
        let any = !self.open().strokes().is_empty();
        if any {
            self.edit(false).strokes_mut().clear();
        }
        any
    }

    /// Moves every point of the strokes `which` of the open layer by `map`; their widths grow
    /// by `scale`.
    pub fn transform(&mut self, which: &[usize], map: &dyn Fn(Point) -> Point, scale: f32) {
        let strokes = self.edit(false).strokes_mut();
        for &i in which {
            strokes[i] = Rc::new(strokes[i].moved(map, scale));
        }
    }

    /// Adds `strokes` to the open layer, moved by `by`; says which ones they are there.
    pub fn paste(&mut self, strokes: &[Rc<Stroke>], by: Point) -> Vec<usize> {
        let onto = self.edit(false).strokes_mut();
        onto.extend(strokes.iter().map(|stroke| Rc::new(stroke.moved(&|(x, y)| (x + by.0, y + by.1), 1.0))));
        (onto.len() - strokes.len()..onto.len()).collect()
    }

    /// A new layer above the others, which is then written on; false if there is no room.
    pub fn add_layer(&mut self) -> bool {
        let layers = &self.open().layers;
        let room = layers.len() < LAYERS;
        if room {
            // The first number no layer has.
            let name = (1..).map(|n| format!("Layer {n}")).find(|name| layers.iter().all(|l| l.name != *name)).unwrap_or_default();
            let page = self.edit(false);
            page.layers.push(Layer { name, hidden: false, strokes: Vec::new() });
            page.layer = page.layers.len() - 1;
        }
        room
    }

    /// Takes a layer away with all that is on it; the last one stays.
    pub fn drop_layer(&mut self, layer: usize) -> bool {
        let can = self.open().layers.len() > 1 && layer < self.open().layers.len();
        if can {
            let page = self.edit(false);
            page.layers.remove(layer);
            page.layer = (page.layer - (page.layer > layer) as usize).min(page.layers.len() - 1);
        }
        can
    }

    /// Swaps a layer with the one above (`up`) or below it.
    pub fn move_layer(&mut self, layer: usize, up: bool) -> bool {
        let other = if up { layer + 1 } else { layer.wrapping_sub(1) };
        let can = layer.max(other) < self.open().layers.len();
        if can {
            let page = self.edit(false);
            page.layers.swap(layer, other);
            // The one written on stays the same one.
            page.layer = if page.layer == layer { other } else if page.layer == other { layer } else { page.layer };
        }
        can
    }

    /// A new empty page at place `at`, with the lines of the open one, and opens it.
    pub fn insert(&mut self, at: usize) {
        let mut page = Page::new(self.next);
        page.template = self.open().template.clone();
        self.next += 1;
        self.arrange(Edit::Pages(at.min(self.pages.len()), page, true));
    }

    /// Puts a copy of `page` in at place `at`, and opens it.
    pub fn put(&mut self, at: usize, page: &Page) {
        let page = Page { id: self.next, ..page.clone() };
        self.next += 1;
        self.arrange(Edit::Pages(at.min(self.pages.len()), page, true));
    }

    /// Takes page `at` out of the book; the last page stays.
    pub fn delete(&mut self, at: usize) -> bool {
        let can = self.pages.len() > 1 && at < self.pages.len();
        if can {
            self.arrange(Edit::Pages(at, self.pages[at].clone(), false));
        }
        can
    }

    /// Moves page `from` to place `to`.
    pub fn shift(&mut self, from: usize, to: usize) -> bool {
        let can = from != to && from.max(to) < self.pages.len();
        if can {
            self.arrange(Edit::Move(from, to));
        }
        can
    }

    /// Prints the lines `template` on the open page, or on every page: one step for undo.
    pub fn set_template(&mut self, template: &str, all: bool) {
        let open = self.page;
        let pages = if all { 0..self.pages.len() } else { open..open + 1 };
        let edits = pages.map(|at| Edit::Page(at, Page { template: template.into(), ..self.pages[at].clone() })).collect();
        self.arrange(Edit::Many(edits));
    }

    /// Opens the page `by` pages on. Going on from the last page adds a new one, unless the last
    /// is still empty. Says whether another page is open now.
    // shortcut: the page added this way is not a step for undo; it goes away by deleting it.
    pub fn turn(&mut self, by: isize) -> bool {
        let to = self.page.saturating_add_signed(by);
        if to == self.pages.len() && (!self.open().is_empty() || self.open().paper.is_some()) {
            let mut page = Page::new(self.next);
            page.template = self.open().template.clone();
            self.next += 1;
            self.pages.push(page);
        }
        let to = to.min(self.pages.len() - 1);
        core::mem::replace(&mut self.page, to) != to
    }

    /// Where the page with `id` is now.
    pub fn find(&self, id: u32) -> Option<usize> {
        self.pages.iter().position(|page| page.id == id)
    }

    /// The whole book as text, a line for each thing: "page" and what it is like, "layer" with
    /// + or - (shown or hidden) and its name, "stroke" with the width, what is special about it
    /// and the points, then the page's marks. Before them "paper" and a path, if there is paper,
    /// and "laid" with that file's `print`. Undo is not kept.
    pub fn to_text(&self) -> String {
        let mut text = String::from("notes 3\n");
        self.paper.iter().for_each(|paper| text.push_str(&format!("paper {paper}\n")));
        self.laid.iter().for_each(|note| text.push_str(&format!("laid {note:016x}\n")));
        self.copy.iter().for_each(|(note, book)| text.push_str(&format!("copy {note:016x} {book:016x}\n")));
        let corners = |(l, t, r, b): Rect| format!("{l},{t} {r},{b}");
        let line = |text: &str| text.replace(['\n', '\r'], " ");
        for page in &self.pages {
            text.push_str(&format!("page id={}", page.id));
            if !page.template.is_empty() {
                text.push_str(&format!(" template={}", page.template));
            }
            page.paper.iter().for_each(|paper| text.push_str(&format!(" paper={paper}{}", if page.taken { " taken" } else { "" })));
            if page.layer != 0 {
                text.push_str(&format!(" layer={}", page.layer));
            }
            text.push_str(if page.bare { " bare\n" } else { "\n" });
            for layer in &page.layers {
                text.push_str(&format!("layer {} {}\n", if layer.hidden { '-' } else { '+' }, line(&layer.name)));
                for stroke in &layer.strokes {
                    text.push_str(&format!("stroke {}", stroke.width));
                    PENS.iter().filter(|(pen, _)| *pen == stroke.pen).for_each(|(_, name)| text.push_str(&format!(" {name}")));
                    if stroke.grey != 0 {
                        text.push_str(&format!(" grey={:02x}", stroke.grey));
                    }
                    text.push_str(if stroke.star { " star" } else { "" });
                    for (i, (x, y)) in stroke.points.iter().enumerate() {
                        text.push_str(&format!(" {x},{y}"));
                        stroke.widths.get(i).iter().for_each(|width| text.push_str(&format!(",{width}")));
                    }
                    text.push('\n');
                }
            }
            for mark in &page.marks {
                let area = corners(mark.area);
                text.push_str(&match &mark.what {
                    What::Title(style) => format!("title {style} {area}\n"),
                    What::Keyword(word) => format!("keyword {area} {}\n", line(word)),
                    What::Link(Target::Page(id)) => format!("link {area} page {id}\n"),
                    What::Link(Target::File(path)) => format!("link {area} file {}\n", line(path)),
                    What::Link(Target::Web(address)) => format!("link {area} web {}\n", line(address)),
                    What::Text(scale, typed) => format!("text {scale} {area} {}\n", typed.replace('\\', "\\\\").replace('\n', "\\n")),
                });
            }
        }
        text
    }

    /// Reads what `to_text` wrote, now or in an older version of this program.
    pub fn from_text(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        // "notes 1" had its points in pixels of the screen lying on its side; it and "notes 2"
        // had one layer of black strokes of one width on each page, and paper page for page.
        let (old, upright): (bool, fn(Point) -> Point) = match lines.next()? {
            "notes 1" => (true, |(x, y)| (1403 - y, x)),
            "notes 2" => (true, |at| at),
            "notes 3" => (false, |at| at),
            _ => return None,
        };
        let pair = |word: &str| {
            let (x, y) = word.split_once(',')?;
            Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?))
        };
        let area = |a: &str, b: &str| Some((pair(a)?.0, pair(a)?.1, pair(b)?.0, pair(b)?.1));
        let (mut pages, mut paper, mut copy, mut laid): (Vec<Page>, _, _, _) = (Vec::new(), None, None, None);
        // The page's first "layer" line describes the layer the page starts with.
        let mut layered = false;
        for line in lines {
            let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
            let mut words = rest.split(' ').filter(|word| !word.is_empty());
            match kind {
                "paper" => paper = Some(rest.to_string()),
                "laid" => laid = Some(u64::from_str_radix(rest, 16).ok()?),
                "copy" => {
                    let mut print = || u64::from_str_radix(words.next()?, 16).ok();
                    copy = Some((print()?, print()?));
                }
                "page" => {
                    let mut page = Page::new(pages.len() as u32 + 1);
                    for word in words {
                        match word.split_once('=') {
                            Some(("id", id)) => page.id = id.parse().ok()?,
                            Some(("template", name)) => page.template = name.into(),
                            Some(("paper", index)) => page.paper = Some(index.parse().ok()?),
                            Some(("layer", index)) => page.layer = index.parse().ok()?,
                            None if word == "bare" => page.bare = true,
                            None if word == "taken" => page.taken = true,
                            _ => return None,
                        }
                    }
                    if old && paper.is_some() {
                        page.paper = Some(pages.len());
                    }
                    pages.push(page);
                    layered = false;
                }
                "layer" => {
                    let (shown, name) = rest.split_once(' ').unwrap_or((rest, ""));
                    let layer = Layer { name: name.into(), hidden: [("+", false), ("-", true)].iter().find(|(s, _)| *s == shown)?.1, strokes: Vec::new() };
                    let layers = &mut pages.last_mut()?.layers;
                    match core::mem::replace(&mut layered, true) {
                        true => layers.push(layer),
                        false => layers[0] = layer,
                    }
                }
                "stroke" => {
                    let mut stroke = Stroke { width: words.next()?.parse().ok()?, ..Stroke::default() };
                    for word in words {
                        let mut numbers = word.split(',');
                        match (numbers.next()?, numbers.next(), numbers.next()) {
                            ("star", None, _) => stroke.star = true,
                            (name, None, _) => match name.strip_prefix("grey=") {
                                Some(grey) => stroke.grey = u8::from_str_radix(grey, 16).ok()?,
                                None => stroke.pen = PENS.iter().find(|(_, pen)| *pen == name)?.0,
                            },
                            (x, Some(y), width) => {
                                stroke.points.push(upright((x.parse().ok()?, y.parse().ok()?)));
                                if let Some(width) = width {
                                    stroke.widths.push(width.parse().ok()?);
                                }
                            }
                        }
                    }
                    if !stroke.widths.is_empty() && stroke.widths.len() != stroke.points.len() {
                        return None;
                    }
                    pages.last_mut()?.layers.last_mut()?.strokes.push(Rc::new(stroke));
                }
                "title" | "keyword" | "link" | "text" => {
                    // A number first for some, then two corners, then words to the end of the line.
                    let numbered = matches!(kind, "title" | "text");
                    let mut parts = rest.splitn(if numbered { 4 } else { 3 }, ' ');
                    let number: i32 = if numbered { parts.next()?.parse().ok()? } else { 0 };
                    let area = area(parts.next()?, parts.next()?)?;
                    let said = parts.next().unwrap_or("");
                    let what = match kind {
                        "title" => What::Title(number as u8),
                        "keyword" => What::Keyword(said.into()),
                        "text" => {
                            // A backslash before a letter it stands for: n a new line, itself.
                            let (mut typed, mut letters) = (String::new(), said.chars());
                            while let Some(letter) = letters.next() {
                                typed.push(match letter {
                                    '\\' => match letters.next()? {
                                        'n' => '\n',
                                        other => other,
                                    },
                                    other => other,
                                });
                            }
                            What::Text(number, typed)
                        }
                        _ => What::Link(match said.split_once(' ')? {
                            ("page", id) => Target::Page(id.parse().ok()?),
                            ("file", path) => Target::File(path.into()),
                            ("web", address) => Target::Web(address.into()),
                            _ => return None,
                        }),
                    };
                    pages.last_mut()?.marks.push(Mark { area, what });
                }
                _ => return None,
            }
        }
        if pages.is_empty() || pages.iter().any(|page| page.layer >= page.layers.len()) {
            return None;
        }
        let next = pages.iter().map(|page| page.id).max().unwrap_or(0) + 1;
        Some(Self { pages, paper, copy, laid, page: 0, next, undone: Vec::new(), done: Vec::new() })
    }

    /// Lays the `papers` pages of a Supernote notebook under the book's pages, page for page,
    /// when it is first opened as paper.
    pub fn lay_paper(&mut self, papers: usize) {
        while self.pages.len() < papers {
            self.pages.push(Page::new(self.next));
            self.next += 1;
        }
        self.pages.iter_mut().take(papers).enumerate().for_each(|(i, page)| page.paper = Some(i));
    }

    /// Writes the book to `path`, by way of a second file, so that a crash half-way leaves the
    /// old one.
    // shortcut: the whole book is written at every change. A notebook of 10,000 strokes is
    // 14 MB of text, which takes a tenth of a second to make on a PC and several times that
    // on the tablet, after every stroke. Write only the pages that changed (a file a page,
    // or changes appended) when notebooks get that large.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let fresh = path.with_extension("new");
        fs::write(&fresh, self.to_text())?;
        fs::rename(fresh, path)
    }
}

/// A number that is another one for other bytes (FNV-1a): to see whether a file is still the
/// one that was written, not to keep anyone from making it so.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |print, &byte| (print ^ byte as u64).wrapping_mul(0x100_0000_01b3))
}

/// A `fingerprint` for a file of many megabytes, which that one takes a moment for: eight
/// bytes at a step (mixed as rustc's FxHasher mixes them), then the rest and the length.
pub fn print(bytes: &[u8]) -> u64 {
    let words = bytes.chunks_exact(8);
    let rest = fingerprint(words.remainder()) ^ bytes.len() as u64;
    words.fold(rest, |print, word| (print.rotate_left(5) ^ u64::from_le_bytes(word.try_into().unwrap())).wrapping_mul(0x517c_c1b7_2722_0a95))
}

/// The squared distance from `p` to the line from `a` to `b`, rounded down.
fn distance2(a: Point, b: Point, p: Point) -> i64 {
    let (dx, dy) = ((b.0 - a.0) as i64, (b.1 - a.1) as i64);
    let (px, py) = ((p.0 - a.0) as i64, (p.1 - a.1) as i64);
    let (length2, along) = (dx * dx + dy * dy, px * dx + py * dy);
    if along <= 0 {
        px * px + py * py
    } else if along >= length2 {
        (px - dx) * (px - dx) + (py - dy) * (py - dy)
    } else {
        let across = px * dy - py * dx;
        across * across / length2
    }
}

/// `stroke` with points added so that no two are more than a few pixels apart: the eraser
/// takes points away, and a long straight line has only its ends.
fn resample(stroke: &Stroke) -> Stroke {
    const STEP: i32 = 4;
    let mut fine = Stroke { points: Vec::new(), widths: Vec::new(), ..stroke.clone() };
    for (i, &to) in stroke.points.iter().enumerate() {
        let from = stroke.points[i.saturating_sub(1)];
        let steps = ((to.0 - from.0).abs().max((to.1 - from.1).abs()) + STEP - 1) / STEP;
        for step in 1..steps {
            fine.points.push((from.0 + (to.0 - from.0) * step / steps, from.1 + (to.1 - from.1) * step / steps));
            fine.widths.extend(stroke.widths.get(i));
        }
        fine.points.push(to);
        fine.widths.extend(stroke.widths.get(i));
    }
    fine
}

/// Whether `p` is inside the closed line through `around`.
fn within(around: &[Point], p: Point) -> bool {
    // Count the sides that a line from `p` to the right crosses.
    let crosses = |(a, b): (&Point, &Point)| {
        let (dy, side) = ((b.1 - a.1) as i64, (p.0 - a.0) as i64 * (b.1 - a.1) as i64 - (b.0 - a.0) as i64 * (p.1 - a.1) as i64);
        (a.1 > p.1) != (b.1 > p.1) && (side < 0) == (dy > 0)
    };
    around.iter().zip(around.iter().cycle().skip(1)).filter(|&ends| crosses(ends)).count() % 2 == 1
}

/// The points of `line` that matter for its shape: those further than `slack` from the straight
/// line between the ones kept around them.
fn corners(line: &[Point], slack: i64, kept: &mut Vec<Point>) {
    let (Some(&first), Some(&last)) = (line.first(), line.last()) else { return };
    let far = (1..line.len().saturating_sub(1)).max_by_key(|&i| distance2(first, last, line[i]));
    match far.filter(|&i| distance2(first, last, line[i]) > slack * slack) {
        Some(i) => {
            corners(&line[..=i], slack, kept);
            corners(&line[i..], slack, kept);
        }
        None => kept.push(first),
    }
}

/// Whether a stroke is a star with five points drawn in one go: a closed line of five straight
/// parts that turns twice around, sharply each time.
pub fn is_star(points: &[Point]) -> bool {
    let Some((l, t, r, b)) = bounds([&Stroke { points: points.to_vec(), ..Stroke::default() }]) else { return false };
    let size = (r - l).max(b - t) as i64;
    let (first, last) = (points[0], points[points.len() - 1]);
    if size < 40 || (r - l).min(b - t) as i64 * 2 < size || distance2(first, first, last) > size * size / 9 {
        return false;
    }
    let mut kept = Vec::new();
    corners(points, size / 10, &mut kept);
    // The turn at each corner, the one where the line closes too.
    let n = kept.len();
    let turn = |i: usize| {
        let (a, b, c) = (kept[i], kept[(i + 1) % n], kept[(i + 2) % n]);
        let (u, v) = (((b.0 - a.0) as f64, (b.1 - a.1) as f64), ((c.0 - b.0) as f64, (c.1 - b.1) as f64));
        (u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1).to_degrees()
    };
    let turns: Vec<f64> = (0..n).map(turn).collect();
    let around = turns.iter().sum::<f64>().abs();
    (620.0..=820.0).contains(&around) && turns.iter().filter(|turn| turn.abs() > 100.0).count() == 5
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(y: i32) -> Stroke {
        Stroke { width: 3, points: vec![(10, y), (50, y), (90, y)], ..Stroke::default() }
    }

    fn on(book: &Book, page: usize) -> Vec<Stroke> {
        book.pages[page].strokes().iter().map(|stroke| (**stroke).clone()).collect()
    }

    #[test]
    fn draw_erase_undo_redo() {
        let mut book = Book::new();
        [100, 200, 300].into_iter().for_each(|y| book.draw(line(y)));
        assert!(!book.erase((50, 150), 10, false)); // between two lines
        assert!(book.erase((70, 205), 10, false)); // on the middle one, between two of its points
        assert_eq!(on(&book, 0), [line(100), line(300)]);
        assert!(book.undo());
        assert_eq!(on(&book, 0), [line(100), line(200), line(300)]); // back in its place
        assert!(book.undo());
        assert_eq!(on(&book, 0), [line(100), line(200)]);
        assert!(book.redo() && book.redo() && !book.redo());
        assert_eq!(on(&book, 0), [line(100), line(300)]);
        book.draw(Stroke { width: 9, points: vec![(500, 500)], ..Stroke::default() }); // a dot
        assert!(book.erase((503, 500), 2, false));
        // One rub over two lines is one step.
        assert!(book.erase((50, 100), 5, false) && book.erase((50, 300), 5, true));
        assert!(book.undo());
        assert_eq!(on(&book, 0), [line(100), line(300)]);
        assert!((0..6).all(|_| book.undo()) && !book.undo());
        assert!(book.pages[0].is_empty());
    }

    #[test]
    fn rubbing_leaves_the_rest() {
        let mut book = Book::new();
        // A long line of two points, one that changes its width, and one out of reach.
        book.draw(Stroke { width: 3, points: vec![(100, 100), (500, 100)], ..Stroke::default() });
        book.draw(Stroke { width: 5, points: vec![(100, 200), (300, 200)], widths: vec![3, 9], pen: Pen::Ink, ..Stroke::default() });
        book.draw(line(900));
        assert!(!book.rub((300, 150), (300, 150), 10, false));
        assert!(book.rub((300, 90), (300, 110), 10, false));
        let left = on(&book, 0);
        assert_eq!(left.len(), 4);
        // Two pieces, which end where the eraser's edge was, and keep the line's ends.
        assert_eq!((left[0].points[0], left[1].points.last()), ((100, 100), Some(&(500, 100))));
        let gap = (left[0].points.last().unwrap().0, left[1].points[0].0);
        assert!((284..290).contains(&gap.0) && (311..=316).contains(&gap.1), "{gap:?}");
        assert_eq!((&left[2], &left[3]), (&on(&book, 0)[2], &line(900)));
        // The widths go with the points; rubbing an end leaves one piece.
        assert!(book.rub((300, 200), (300, 200), 6, true));
        let left = on(&book, 0);
        assert_eq!((left.len(), left[2].pen, left[2].widths.len() == left[2].points.len()), (4, Pen::Ink, true));
        assert!(left[2].points.iter().all(|at| at.0 < 290) && left[2].widths[0] == 3);
        assert!(book.undo() && on(&book, 0).len() == 3);
    }

    #[test]
    fn pages() {
        let mut book = Book::new();
        assert!(!book.turn(1) && !book.turn(-1)); // no second empty page, nothing before the first
        book.draw(line(1));
        assert!(book.turn(1) && book.page == 1 && book.pages.len() == 2);
        assert!(!book.turn(1)); // the new page is still empty
        book.draw(line(2));
        assert!(book.turn(-1) && book.page == 0);
        assert!(book.undo() && book.page == 1 && book.pages[1].is_empty()); // undo opens the page it changes
        assert!(book.redo());

        // Put in, copy, move and take out; each can be taken back.
        let ids = |book: &Book| book.pages.iter().map(|page| page.id).collect::<Vec<_>>();
        book.set_template("ruled", false);
        book.insert(1);
        assert_eq!((ids(&book), book.page, &book.open().template[..]), (vec![1, 3, 2], 1, "ruled"));
        book.put(1, &book.pages[0].clone());
        assert_eq!((ids(&book), book.page, on(&book, 1)), (vec![1, 4, 3, 2], 1, vec![line(1)]));
        assert!(book.shift(3, 0) && !book.shift(0, 4) && !book.shift(2, 2));
        assert_eq!((ids(&book), book.page, book.find(3)), (vec![2, 1, 4, 3], 0, Some(3)));
        assert!(book.delete(1));
        assert_eq!((ids(&book), book.page), (vec![2, 4, 3], 1));
        assert!(book.undo() && ids(&book) == [2, 1, 4, 3] && book.page == 1 && on(&book, 1) == [line(1)]);
        assert!(book.undo() && ids(&book) == [1, 4, 3, 2] && book.page == 3);
        assert!(book.undo() && book.undo() && ids(&book) == [1, 2]);
        assert!((0..4).all(|_| book.redo()) && ids(&book) == [2, 4, 3]);
        // The last page stays.
        assert!(book.delete(0) && book.delete(0) && !book.delete(0) && ids(&book) == [3]);

        // Lines for every page are one step.
        let mut book = Book::new();
        book.draw(line(1));
        book.turn(1);
        book.set_template("grid", true);
        assert!(book.pages.iter().all(|page| page.template == "grid") && book.page == 1);
        assert!(book.undo() && book.pages.iter().all(|page| page.template.is_empty()) && book.page == 1);
    }

    #[test]
    fn layers() {
        let mut book = Book::new();
        book.draw(line(100));
        assert!(book.add_layer() && book.open().layer == 1);
        book.draw(line(200));
        assert_eq!(book.open().layers.iter().map(|l| &l.name[..]).collect::<Vec<_>>(), ["Main", "Layer 1"]);
        // Erasing only reaches the layer that is written on.
        assert!(!book.erase((50, 100), 5, false) && book.erase((50, 200), 5, false) && book.undo());
        assert!(book.move_layer(1, false) && book.open().layer == 0 && on(&book, 0) == [line(200)]);
        assert!(!book.move_layer(1, true) && !book.move_layer(0, false));
        assert!((0..2).all(|_| book.add_layer()) && !book.add_layer() && book.open().layer == 3);
        assert_eq!(book.open().layers[3].name, "Layer 3");
        assert!(book.drop_layer(0) && book.open().layer == 2 && book.open().layers[0].name == "Main");
        assert!((0..2).all(|_| book.drop_layer(0)) && !book.drop_layer(0) && book.open().layer == 0);
    }

    #[test]
    fn selections() {
        let mut book = Book::new();
        [100, 200, 300].into_iter().for_each(|y| book.draw(line(y)));
        // A loop around the first two lines; the third is outside it.
        let around = [(0, 50), (200, 50), (200, 250), (0, 250)];
        assert_eq!(book.inside(&around), [0, 1]);
        assert!(within(&around, (1, 51)) && !within(&around, (201, 100)) && !within(&around, (100, 251)));
        assert_eq!(bounds(book.open().strokes().iter().map(|s| &**s)), Some((9, 99, 92, 302)));
        book.transform(&[0, 1], &|(x, y)| (2 * x, 2 * y + 1000), 2.0);
        let moved = on(&book, 0);
        assert_eq!((moved[0].points[2], moved[0].width, &moved[2]), ((180, 1200), 5, &line(300)));
        book.remove(&[0, 2], false);
        assert_eq!(on(&book, 0).len(), 1);
        let copies = book.open().strokes().clone();
        assert_eq!(book.paste(&copies, (5, 0)), [1]);
        assert_eq!(on(&book, 0)[1].points[0].0, on(&book, 0)[0].points[0].0 + 5);
        assert!((0..3).all(|_| book.undo()));
        assert_eq!(on(&book, 0), [line(100), line(200), line(300)]);
        assert!(book.clear() && book.open().is_empty() && !book.clear() && book.undo() && on(&book, 0).len() == 3);
    }

    #[test]
    fn stars() {
        // The five points of a star on a circle, joined every second one, a little off and with
        // points along the sides as a pen gives them.
        let corner = |i: usize, radius: f64| {
            let angle = (i as f64 * 144.0 - 90.0).to_radians();
            ((300.0 + radius * angle.cos()) as i32, (300.0 + radius * angle.sin()) as i32)
        };
        let drawn = |corners: Vec<Point>| -> Vec<Point> {
            let side = |ends: &[Point]| (0..10).map(|i| (ends[0].0 + (ends[1].0 - ends[0].0) * i / 10, ends[0].1 + (ends[1].1 - ends[0].1) * i / 10 + i % 3)).collect::<Vec<_>>();
            corners.windows(2).flat_map(side).collect()
        };
        assert!(is_star(&drawn((0..6).map(|i| corner(i, 100.0 + 7.0 * i as f64)).collect())));
        // Not stars: a line, a square, a pentagon (once around), a star left open, a tiny one.
        assert!(!is_star(&[(0, 0), (300, 0)]) && !is_star(&[(5, 5)]));
        assert!(!is_star(&drawn(vec![(0, 0), (200, 0), (200, 200), (0, 200), (0, 0)])));
        assert!(!is_star(&drawn((0..6).map(|i| corner(i * 3, 100.0)).collect())));
        assert!(!is_star(&drawn((0..5).map(|i| corner(i, 100.0)).collect())));
        assert!(!is_star(&drawn((0..6).map(|i| corner(i, 12.0)).collect())));
    }

    #[test]
    fn text_round_trip() {
        let mut book = Book::new();
        book.draw(line(7));
        book.turn(1);
        book.draw(Stroke { width: 9, points: vec![(1, 2)], ..Stroke::default() });
        let text = book.to_text();
        assert_eq!(text, "notes 3\npage id=1\nlayer + Main\nstroke 3 10,7 50,7 90,7\npage id=2\nlayer + Main\nstroke 9 1,2\n");
        assert_eq!(Book::from_text(&text).unwrap().pages, book.pages);

        // All there is to keep.
        book.add_layer();
        book.draw(Stroke { pen: Pen::Ink, width: 5, grey: 0x99, star: true, points: vec![(1, 2), (3, 4)], widths: vec![3, 7] });
        book.draw(Stroke { pen: Pen::Marker, width: 27, grey: 0xcc, points: vec![(5, 6)], ..Stroke::default() });
        book.draw(Stroke { pen: Pen::Nib, width: 9, grey: 0xff, points: vec![(5, 6)], widths: vec![3], ..Stroke::default() });
        let page = book.edit(false);
        (page.layers[0].hidden, page.template, page.bare, page.paper, page.taken) = (true, "ruled".into(), true, Some(4), true);
        let marks = [
            What::Title(2),
            What::Keyword("two words".into()),
            What::Link(Target::Page(1)),
            What::Link(Target::File("/a b/c.notes".into())),
            What::Link(Target::Web("https://example.org/a b".into())),
            What::Text(2, "one\\n\ntwo\\\\ \\\nthree".into()),
        ];
        page.marks = marks.into_iter().map(|what| Mark { area: (1, 2, 30, 40), what }).collect();
        let text = book.to_text();
        assert!(text.contains("page id=2 template=ruled paper=4 taken layer=1 bare\nlayer - Main\n"), "{text}");
        assert!(text.contains("layer + Layer 1\nstroke 5 ink grey=99 star 1,2,3 3,4,7\nstroke 27 marker grey=cc 5,6\nstroke 9 nib grey=ff 5,6,3\ntitle 2 1,2 30,40\n"), "{text}");
        let read = Book::from_text(&text).unwrap();
        assert_eq!(read.pages, book.pages);
        assert_eq!(read.next, 3);
        // The paper, and which file the pages were laid on.
        (book.paper, book.laid) = (Some("/a b/c.note".into()), Some(0x1f));
        let text = book.to_text();
        assert!(text.starts_with("notes 3\npaper /a b/c.note\nlaid 000000000000001f\npage id=1\n"), "{text}");
        let read = Book::from_text(&text).unwrap();
        assert_eq!((read.paper, read.laid), (book.paper.clone(), Some(0x1f)));
        // A long file's print is another for a byte changed anywhere, or one more.
        let file: Vec<u8> = (0..1000u32).map(|i| (i * 7) as u8).collect();
        let prints: std::collections::HashSet<u64> = (0..file.len()).map(|at| {
            let mut other = file.clone();
            other[at] ^= 0x80;
            print(&other)
        }).chain([print(&file), print(&file[..999]), print(&[file.clone(), vec![0]].concat())]).collect();
        assert_eq!(prints.len(), 1003);
    }

    #[test]
    fn older_files() {
        // What the program wrote before it had layers: still a notebook.
        let two = Book::from_text("notes 2\npage\nstroke 3 10,7 50,7 90,7\npage\nstroke 9 1,2\n").unwrap();
        assert_eq!((on(&two, 0), two.pages[1].id, two.pages[0].layers[0].name.as_str()), (vec![line(7)], 2, "Main"));
        assert_eq!(two.pages[1].strokes()[0].points, [(1, 2)]);
        // The oldest kind: the top left of the lying screen is the bottom left of the page.
        let one = Book::from_text("notes 1\npage\nstroke 3 0,0 1871,1403\n").unwrap();
        assert_eq!(one.pages[0].strokes()[0].points, [(1403, 0), (0, 1871)]);
        // Paper: its path is kept, spaces and all; it lay under the pages one for one.
        let mut with = Book::from_text("notes 2\npaper /a b/c.note\npage\npage\n").unwrap();
        assert_eq!((with.paper.as_deref(), with.pages[1].paper), (Some("/a b/c.note"), Some(1)));
        assert!(Book::from_text(&with.to_text()).unwrap().pages == with.pages);
        // A page of paper counts as written on; a new notebook's paper is laid under it.
        with.page = 1;
        assert!(with.turn(1) && with.pages.len() == 3 && with.pages[2].paper.is_none() && !with.turn(1));
        let mut new = Book::new();
        new.lay_paper(3);
        assert_eq!(new.pages.iter().map(|page| (page.id, page.paper)).collect::<Vec<_>>(), [(1, Some(0)), (2, Some(1)), (3, Some(2))]);
        let broken = [
            "",
            "notes 4\npage\n",
            "notes 1\n",
            "notes 1\nstroke 3 1,2\n",
            "notes 1\npage\nstroke 3 1;2\n",
            "notes 3\npage id=x\n",
            "notes 3\npage layer=1\n",
            "notes 3\npage\nstroke 3 1,2,3 4,5\n",
            "notes 3\npage\nstroke 3 felt 1,2\n",
            "notes 3\npage\nlayer ? Main\n",
            "notes 3\npage\nlink 1,2 3,4 nowhere 5\n",
            "notes 3\npage\ntitle 1,2 3,4\n",
        ];
        for broken in broken {
            assert!(Book::from_text(broken).is_none(), "{broken:?}");
        }
    }
}
