// SPDX-License-Identifier: Apache-2.0
//! The program without its window: what pen and fingers do to the notebook, and the picture
//! that shows it. Input comes in as calls (`pen_down`, `touch_up`, ...), the picture is
//! `canvas`, and `render` draws all of it from what the program knows, so that `cargo test`
//! can press buttons, write and look at pixels on a PC.
//!
//! What is shown is drawn in `screens.rs`, with the parts all the tablet's programs share
//! (`ui::kit`): a slim bar of tools over the page; a panel under it for how a tool is set, the
//! menu, the layers; or a screen of its own for the pages as small pictures, the notebooks, a
//! list, a line to type into. Whatever of that answers a touch is a `Spot`: `render` says
//! where they are, `tap` does what the one under the pen or the finger stands for.
//!
//! Nothing here changes the picture for a pen that only hovers.

use crate::{
    book::{self, bounds, odd, Book, Mark, Page, Pen, Point, Rect, Stroke, Target, What, LAYERS},
    canvas::{grey, Canvas, BLACK, WHITE},
    export, ink, supernote, words,
};
use snformat::Notebook;
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
};
use ui::{kit, lock, strips::Does, Face, Field, Key, Keyboard, Type};

#[path = "screens.rs"]
mod screens;

/// The page, held upright, and the panel, which lies on its side: the page turned a quarter
/// to the left, its top at the panel's left edge.
pub const PAGE: Point = (1404, 1872);
pub const PANEL: Point = (PAGE.1, PAGE.0);

/// Height of the bar of tools at the top, the same as every program's bar: the page begins
/// under it.
pub const BAR: i32 = kit::BAR;
/// Pen tips in pixels, all odd (see `ink`), and what they are in millimetres on the Nomad's
/// panel, which has 300 pixels to the inch.
const WIDTHS: [(i32, &str); 9] =
    [(1, "0.1"), (3, "0.25"), (5, "0.4"), (7, "0.6"), (9, "0.75"), (11, "0.9"), (13, "1.1"), (17, "1.4"), (23, "2.0")];
/// The greys there are to write with. All are among the sixteen the panel can show.
const GREYS: [(u8, &str); 4] = [(0, "Black"), (0x99, "Dark grey"), (0xcc, "Light grey"), (0xff, "White")];
/// How near the eraser has to come to ink, in pixels, for each of its sizes.
const REACHES: [(i32, &str); 3] = [(8, "Small"), (20, "Medium"), (45, "Large")];
/// The pens and the ways to rub out, by the names `notes.txt` keeps them under.
const PENS: [(Pen, &str, &str); 4] = [(Pen::Fine, "fine", "Fine"), (Pen::Ink, "ink", "Ink"), (Pen::Marker, "marker", "Marker"), (Pen::Nib, "nib", "Nib")];
const RUBBERS: [(Rubber, &str, &str); 3] = [(Rubber::Part, "part", "Rub out"), (Rubber::Strokes, "strokes", "Strokes"), (Rubber::Circle, "circle", "Circle")];
/// The sizes typed text on a page comes in, as the height of the typeface's square in pixels;
/// the file keeps which of them, 1 to 6.
const SIZES: [i32; 6] = [36, 46, 60, 80, 104, 136];
/// How many times smaller the pages are as small pictures.
const SMALLER: i32 = 5;
/// The lines a page can have, by the name the file keeps and the one shown.
pub const TEMPLATES: [(&str, &str); 8] = [
    ("", "Blank"),
    ("ruled", "Ruled"),
    ("wide", "Wide ruled"),
    ("grid", "Squares"),
    ("dots", "Dots"),
    ("staves", "Music"),
    ("margin", "Ruled with margin"),
    ("list", "Check list"),
];
/// The ways a title is set off from the rest.
const STYLES: [&str; 4] = ["Underline", "Frame", "Inverse", "Side bar"];
/// A pen that rests this long at the end of a stroke makes it a straight line, in milliseconds.
const HOLD: u64 = 1000;
/// How far a finger may stray and still tap, and how far it has to go to swipe, in pixels.
const TAP: i32 = 30;
const SWIPE: i32 = 150;
/// How near to a handle of the lasso's frame the pen has to come down.
const GRIP: i32 = 45;

/// Where a dot of a picture `size` wide and high is after `quarters` quarter turns to the left.
pub fn turn(at: Point, size: Point, quarters: u8) -> Point {
    (0..quarters % 4).fold((at, size), |((x, y), (w, h)), _| ((y, w - 1 - x), (h, w))).0
}

/// How a page is laid onto a picture: turned by `turns` (as `App::turns`), every `shrink`
/// pixels made one, its corner at `at`.
#[derive(Clone, Copy)]
pub struct View {
    pub turns: u8,
    pub shrink: i32,
    pub at: Point,
}

impl View {
    pub fn map(&self, at: Point) -> Point {
        let (x, y) = turn(at, PAGE, 5 - self.turns);
        (self.at.0 + x / self.shrink, self.at.1 + y / self.shrink)
    }

    fn area(&self, (left, top, right, bottom): Rect) -> Rect {
        let (a, b) = (self.map((left, top)), self.map((right - 1, bottom - 1)));
        (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0) + 1, a.1.max(b.1) + 1)
    }
}

/// The lines of a template: calls `dot` for every black pixel of the page. The lines are rows
/// of dots, which look grey from a little away and need no grey from the screen.
fn template(name: &str, dot: &mut dyn FnMut(i32, i32)) {
    fn across(dot: &mut dyn FnMut(i32, i32), y: i32, from: i32, to: i32) {
        (from..to).step_by(3).for_each(|x| dot(x, y));
    }
    let ruled = |gap: usize| (200..PAGE.1 - 60).step_by(gap);
    match name {
        // About 7 and 9 mm apart, and squares of 5 mm.
        "ruled" => ruled(84).for_each(|y| across(dot, y, 0, PAGE.0)),
        "wide" => ruled(106).for_each(|y| across(dot, y, 0, PAGE.0)),
        "grid" | "dots" => {
            for y in (36..PAGE.1).step_by(59) {
                for x in (24..PAGE.0).step_by(if name == "dots" { 59 } else { 3 }) {
                    dot(x, y);
                    if name == "dots" {
                        [(1, 0), (0, 1), (-1, 0), (0, -1)].iter().for_each(|(dx, dy)| dot(x + dx, y + dy));
                    }
                }
            }
            if name == "grid" {
                (24..PAGE.0).step_by(59).for_each(|x| (0..PAGE.1).step_by(3).for_each(|y| dot(x, y)));
            }
        }
        // Five lines for each row of notes.
        "staves" => (0..9).for_each(|staff| (0..5).for_each(|line| across(dot, 220 + 180 * staff + 22 * line, 60, PAGE.0 - 60))),
        "margin" => {
            ruled(84).for_each(|y| across(dot, y, 0, PAGE.0));
            (0..PAGE.1).step_by(2).for_each(|y| dot(300, y));
        }
        // A box to tick before each line.
        "list" => {
            for y in ruled(84) {
                across(dot, y, 150, PAGE.0 - 60);
                for i in 0..44 {
                    [(70 + i, y - 50), (70 + i, y - 6), (70, y - 50 + i), (114, y - 50 + i)].iter().for_each(|&(x, y)| dot(x, y));
                }
            }
        }
        _ => {}
    }
}

/// The smallest rectangle around both.
fn join(a: Option<Rect>, b: Rect) -> Option<Rect> {
    Some(a.map_or(b, |a| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))))
}

/// Draws the part of `stroke` that arrives at its points from number `first` on.
fn draw_stroke(c: &mut Canvas, stroke: &Stroke, view: View, first: usize) {
    let colour = grey(stroke.grey);
    // A marker leaves what is darker than itself, so that writing under it stays readable.
    let over = stroke.pen != Pen::Marker || stroke.grey == 255;
    for i in first..stroke.points.len() {
        let (from, to) = (view.map(stroke.points[i.saturating_sub(1)]), view.map(stroke.points[i]));
        ink::segment(from, to, odd((stroke.width_at(i) / view.shrink) as f32), |x, y| {
            if over || c.get(x, y) > colour {
                c.dot(x, y, colour)
            }
        });
    }
}

/// The typeface typed text of size `scale` (1 to 6) is set in.
pub fn letters(scale: i32) -> Type {
    Type { face: Face::Regular, px: SIZES[(scale.clamp(1, 6) - 1) as usize] }
}

/// Draws `text` as it is on the page: its top left at `at`, in the size `scale`.
fn draw_text(c: &mut Canvas, text: &str, at: Point, scale: i32, view: View) {
    let kind = letters(scale);
    let lines: Vec<&str> = text.split('\n').collect();
    let wide = lines.iter().map(|line| kind.width(line)).max().unwrap_or(0) + kind.px;
    // Set upright as on the page held upright, then laid on the picture dot by dot, however
    // that is turned or made smaller: the darker of what is there and the letter stays.
    let mut set = ui::Image::new(wide, lines.len() as i32 * kind.line() + kind.px / 2);
    let mut letters = set.canvas();
    for (row, line) in lines.iter().enumerate() {
        letters.text(line, 0, row as i32 * kind.line() + (kind.line() - kind.cap()) / 2, kind, BLACK);
    }
    for (i, &pixel) in set.pixels().iter().enumerate().filter(|(_, &pixel)| pixel != WHITE) {
        let (x, y) = view.map((at.0 + i as i32 % wide, at.1 + i as i32 / wide));
        if pixel < c.get(x, y) {
            c.dot(x, y, pixel);
        }
    }
}

/// Draws a page: its paper (a picture, `WIDTH * HEIGHT` greys) or the lines of its template,
/// its layers from the bottom up, and its marks.
pub fn paint(c: &mut Canvas, page: &Page, paper: Option<&[u8]>, view: View) {
    match paper.filter(|_| !page.bare) {
        Some(paper) => {
            for y in (0..PAGE.1).step_by(view.shrink as usize) {
                for x in (0..PAGE.0).step_by(view.shrink as usize) {
                    let level = paper[(y * PAGE.0 + x) as usize];
                    if level != 255 {
                        let (x, y) = view.map((x, y));
                        c.dot(x, y, grey(level));
                    }
                }
            }
        }
        None if !page.bare => template(&page.template, &mut |x, y| {
            let (x, y) = view.map((x, y));
            c.dot(x, y, BLACK)
        }),
        None => {}
    }
    for layer in page.layers.iter().filter(|layer| !layer.hidden) {
        layer.strokes.iter().for_each(|stroke| draw_stroke(c, stroke, view, 0));
    }
    for mark in &page.marks {
        let (left, top, right, bottom) = mark.area;
        match &mark.what {
            What::Title(0) => c.fill(view.area((left, bottom, right, bottom + 6)), BLACK),
            What::Title(1) => c.frame(view.area((left - 6, top - 6, right + 6, bottom + 6)), (4 / view.shrink).max(1), 0, BLACK),
            What::Title(2) => {
                let (left, top, right, bottom) = view.area((left - 10, top - 10, right + 10, bottom + 10));
                (top..bottom).for_each(|y| (left..right).for_each(|x| c.dot(x, y, WHITE - c.get(x, y).min(WHITE))));
            }
            What::Title(3) => c.fill(view.area((left - 16, top, left - 6, bottom)), BLACK),
            // One from a Supernote notebook is set off on its paper already.
            What::Title(_) => {}
            What::Keyword(_) => c.frame(view.area((left - 4, top - 4, right + 4, bottom + 4)), 1, 6 / view.shrink, BLACK),
            What::Link(_) => c.fill(view.area((left, bottom, right, bottom + 3)), BLACK),
            What::Text(scale, text) => draw_text(c, text, (left, top), *scale, view),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    /// One of the three pens of the row of buttons.
    Pen(usize),
    Eraser,
    Lasso,
}

/// What the eraser takes away: the ink it touches; every stroke it touches, whole; those, and
/// the strokes inside a line drawn around them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rubber {
    Part,
    Strokes,
    Circle,
}

/// How one of the three pens is set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nib {
    pub pen: Pen,
    pub width: i32,
    pub grey: u8,
}

/// What the bar of tools holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    /// Saves and closes the program.
    Close,
    Tool(Tool),
    Undo,
    Redo,
    Back,
    /// The page's number: shows the pages as small pictures.
    Number,
    On,
    Menu,
}

/// The edge of the screen, as it is held, at which the bar of tools stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

/// The edges, with the word for each in `notes.txt` and the word shown.
pub const SIDES: [(Side, &str, &str); 4] = [(Side::Top, "top", "Top"), (Side::Bottom, "bottom", "Bottom"), (Side::Left, "left", "Left"), (Side::Right, "right", "Right")];

#[derive(Clone, Debug, PartialEq)]
pub enum Sheet {
    Pen,
    Eraser,
    Lasso,
    Menu,
    Layers,
    Paper,
    /// The notebooks of a folder: a screen of its own, like the next two.
    Files,
    Titles,
    /// What a search found, or the keywords.
    Found,
    Export,
    /// How to set off the title that the lasso holds.
    Style,
    /// Where the link from what the lasso holds goes.
    Link,
    /// At which edge of the screen the bar of tools stands.
    Bar,
    /// What to do with the typed text of this number among the marks of the open page.
    Text(usize),
}

/// What is being typed.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// The name of a new notebook, of a new folder, a new name for what is there.
    Book,
    Folder,
    Rename(PathBuf),
    /// The name of a layer of the open page.
    Layer(usize),
    /// A word for what the lasso holds, or the web address it leads to.
    Keyword,
    Web,
    /// Text for the page: new, or in place of the one of this number among its marks.
    Text(Option<usize>),
    /// The text of what the lasso holds, which goes in its place.
    Convert,
    Search,
    /// The number of the page to go to.
    Page,
    /// The password of the locked notebook at this path.
    Unlock(PathBuf),
}

impl Ask {
    /// The name of the screen it is typed on.
    fn prompt(&self) -> &'static str {
        match self {
            Ask::Book => "New notebook",
            Ask::Folder => "New folder",
            Ask::Rename(_) => "Rename",
            Ask::Layer(_) => "Rename layer",
            Ask::Keyword => "Keyword",
            Ask::Web => "Web address",
            Ask::Text(None) => "Add text",
            Ask::Text(Some(_)) => "Edit text",
            Ask::Convert => "Convert to text",
            Ask::Search => "Search",
            Ask::Page => "Go to page",
            Ask::Unlock(_) => "Locked notebook",
        }
    }
}

/// What a tap on a notebook in the list does: opens it, or makes it where the link from what
/// the lasso holds goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    Open,
    Link,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    Page,
    Pages,
    Pdf,
    /// A notebook for a Supernote tablet.
    Note,
    /// What is written on all pages, as a text file.
    Text,
}

/// Work for the programs that read handwriting (`words`).
#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    /// These strokes, as `words::spell` gives them: the text goes to `App::heard`.
    Read(String),
    /// Whatever pages were not read yet, for Search: `App::looked` when it is done.
    Words,
    /// The notebook, into this text file.
    Text(PathBuf),
}

/// Said while what the lasso holds is read; a tap on the page puts it away, and that is the end of it.
const READING: &str = "Reading the handwriting…";

/// Everything a touch can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    None,
    /// Puts away what lies over the page; from a screen of its own, back to the page.
    Close,
    /// A button of the bar of tools.
    Bar(Button),
    /// The bar of tools goes to this edge of the screen.
    Side(Side),
    Show(Sheet),
    /// To the rows or small pictures before or after the ones shown.
    Scroll(bool),
    Kind(Pen),
    Width(i32),
    Grey(u8),
    Rubber(Rubber),
    Reach(i32),
    Clear,
    Copy,
    Cut,
    Delete,
    Paste,
    Flip(bool),
    Quarter,
    Title(Option<u8>),
    Unlink,
    LinkPage,
    /// The link from what the lasso holds goes to the page at this place.
    LinkTo(usize),
    LinkFile,
    Layer(usize),
    Hide(usize),
    Raise(usize, bool),
    /// Asks first, like `DeletePage` and `Remove`.
    Drop(usize),
    AddLayer,
    Bare,
    /// Whether exported pictures are made smaller afterwards.
    Small,
    Template(String, bool),
    /// The pages as small pictures: all, or those with a star.
    Overview(bool),
    /// A new page before or after the open one.
    Insert(bool),
    DeletePage,
    CopyPage,
    PastePage,
    Shift(bool),
    /// In the small pictures: several pages can be marked, or only the open one counts again;
    /// marks or unmarks the page at this place.
    Select(bool),
    Mark(usize),
    Go(usize),
    Return,
    Folder(PathBuf),
    File(PathBuf),
    /// Shows the keys, to type what is asked for; `Done` is their Enter.
    Ask(Ask),
    Done,
    /// Typed text of the open page: to be put where the next tap is; larger or smaller; away.
    Place(usize),
    TextSize(usize, bool),
    TextGone(usize),
    Keywords,
    /// To a page of a notebook, by its place among the pages.
    Open(PathBuf, usize),
    /// What can be done with a notebook or folder of the list; then those things.
    More(PathBuf),
    CopyFile(PathBuf),
    Hold(Option<PathBuf>),
    Here,
    Remove(PathBuf),
    /// The answer to a question that was asked first.
    Yes,
    Export(Out),
    Turn,
    Settings,
    /// What the lasso holds, to the to-dos or (true) the digests.
    Plan(bool),
    /// Reads what the lasso holds, then asks for this with the text there to be put right.
    Read(Ask),
}

/// Something on the picture that answers a touch: where it is, what it is called, what it does.
#[derive(Clone, Debug)]
pub struct Spot {
    pub rect: ui::Rect,
    pub label: String,
    pub act: Act,
}

#[derive(Clone, Debug, PartialEq)]
enum Panel {
    None,
    /// A sheet and, if it is a list, the first of its rows that is shown.
    Sheet(Sheet, usize),
    /// The pages as small pictures from this one on: only those with a star; to pick where a
    /// link from a part of the open page goes.
    Overview { first: usize, starred: bool, link: bool },
    /// A line to type into, and the keys.
    Type(Ask),
    /// The next tap on the page says where typed text goes: what was typed just now, or the
    /// text of this number.
    Place(Option<usize>),
}

/// What the lasso holds: strokes of the open layer, and the frame around them on the page.
struct Selection {
    which: Vec<usize>,
    frame: Rect,
}

#[derive(Clone, Copy, PartialEq)]
enum Grip {
    Move,
    Resize,
    Rotate,
}

struct Touch {
    id: i32,
    from: Point,
    at: Point,
    since: u64,
    /// Not a finger that means something: it came down with the pen at the screen, or has
    /// done its work already.
    palm: bool,
    /// One of two that came down together.
    pair: bool,
}

/// What the list of notebooks holds, by the names of the files.
#[derive(Clone)]
pub enum Entry {
    Folder(String),
    File(String),
}

/// Where the person's files are on the tablet, and where the programs keep what they remember.
pub fn files() -> PathBuf {
    env::var_os("NOMAD_FILES").map_or("/cache/mainline/files".into(), PathBuf::from)
}

pub fn state() -> PathBuf {
    env::var_os("NOMAD_STATE").map_or("/cache/mainline/settings".into(), PathBuf::from).join("notes.txt")
}

/// What a notebook or folder is called: the name of its file without the ending.
fn stem(path: &Path) -> String {
    if path.is_dir() { path.file_name() } else { path.file_stem() }.unwrap_or_default().to_string_lossy().into_owned()
}

/// A Supernote notebook (`X.note`) and what was written on it here (`X.notes`) are one thing
/// to the person: the other file of the two, for a notebook.
fn twin(path: &Path) -> Option<PathBuf> {
    match path.extension()?.to_str()? {
        "note" => Some(path.with_extension("notes")),
        "notes" => Some(path.with_extension("note")),
        _ => None,
    }
}

/// The files that make up the notebook at `path`: itself, and its twin if there is one.
fn both(path: &Path) -> Vec<PathBuf> {
    [path.to_path_buf()].into_iter().chain(twin(path).filter(|twin| twin.exists())).collect()
}

/// What is kept out of sight of the notebook at `path` as it was before (`App::write_back`,
/// `load`): gone with the notebook when that is deleted.
// shortcut: they stay behind, under the old name, when a notebook is renamed or moved; take
// them along when that litters.
fn olds(path: &Path) -> Vec<PathBuf> {
    let old = |ending: &str| path.with_file_name(format!(".{}.{ending}.old", stem(path)));
    [old("note"), old("notes")].into_iter().filter(|old| old.exists()).collect()
}

/// Something of that name is there already.
fn taken(path: &Path) -> bool {
    path.exists() || twin(path).is_some_and(|twin| twin.exists())
}

/// What can be opened from `folder`: its folders, then its notebooks, by name.
// shortcut: names that are not UTF-8 are left out.
pub fn list(folder: &Path) -> Vec<Entry> {
    let named = |entry: fs::DirEntry| {
        let (name, file) = (entry.file_name().into_string().ok()?, !entry.path().is_dir());
        let notebook = name.ends_with(".notes") || name.ends_with(".note");
        (!name.starts_with('.') && (notebook || !file)).then_some((file, name))
    };
    let all: Vec<(bool, String)> = fs::read_dir(folder).into_iter().flatten().flatten().filter_map(named).collect();
    // What was written on a Supernote notebook is not listed beside it.
    let written = |name: &str| name.strip_suffix(".notes").is_some_and(|stem| all.contains(&(true, format!("{stem}.note"))));
    let mut names: Vec<_> = all.iter().filter(|(file, name)| !(*file && written(name))).cloned().collect();
    names.sort_by_key(|(file, name)| (*file, name.to_lowercase()));
    names.into_iter().map(|(file, name)| if file { Entry::File(name) } else { Entry::Folder(name) }).collect()
}

/// The first of `stem`, `stem 2`, `stem 3`... with `ending` that is not in `folder` yet.
fn free(folder: &Path, stem: &str, ending: &str) -> PathBuf {
    let name = |n: u32| folder.join(if n == 1 { format!("{stem}{ending}") } else { format!("{stem} {n}{ending}") });
    (1..).map(name).find(|path| !taken(path)).unwrap_or_default()
}

/// Where in `folder` something called `name` (and `ending`) can be made; or why not.
fn named(folder: &Path, name: &str, ending: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.starts_with('.') || name.contains('/') {
        return Err("A name cannot be empty, begin with a dot or have a / in it.".into());
    }
    let path = folder.join(format!("{name}{ending}"));
    if taken(&path) { Err(format!("“{name}” is there already. Choose another name.")) } else { Ok(path) }
}

/// The keywords of `book`, and its typed text if `texts`, that have `wanted` (`words::fold`)
/// in them: the page by its place, and the words.
fn hits(book: &Book, wanted: &str, texts: bool) -> Vec<(usize, String)> {
    let mut hits = Vec::new();
    for (i, page) in book.pages.iter().enumerate() {
        for mark in &page.marks {
            let words = match &mark.what {
                What::Keyword(words) => words.clone(),
                What::Text(_, text) if texts => text.replace('\n', " "),
                _ => continue,
            };
            if words::fold(&words).contains(wanted) {
                hits.push((i, words));
            }
        }
    }
    hits
}

/// What to say when something went wrong: what the person can do. The cause goes to the log.
fn failed(say: &str, cause: impl std::fmt::Display) -> String {
    eprintln!("notes: {cause}");
    say.to_string()
}

/// What `load` says of a notebook that the Supernote software has locked (`ui::lock`).
pub const LOCKED: &str = "it is locked with a password and can only be opened in the Supernote software";

/// Reads the notebook at `path`, which need not be there yet: the file to keep it in, the book,
/// and its paper if it has any. A locked one is not read: that is `LOCKED`.
pub fn load(path: PathBuf) -> Result<(PathBuf, Book, Option<Notebook>), String> {
    load_as(path, false)
}

/// `load`, and with `unlocked` also for a locked notebook: only for one whose password was
/// typed and found right just now.
pub fn load_as(path: PathBuf, unlocked: bool) -> Result<(PathBuf, Book, Option<Notebook>), String> {
    // Before anything of it is read: the notebook itself, or the one this writing lies on.
    if !unlocked && lock::locked(&path) {
        return Err(LOCKED.into());
    }
    // A Supernote notebook is the paper under the pages of a notebook of ours that is kept
    // next to it (see `supernote`) until it is left, when what was written goes into the
    // Supernote notebook itself (`App::write_back`).
    let (file, mut paper) = match path.extension().is_some_and(|e| e == "note") {
        true => (path.with_extension("notes"), Some(path)),
        false => (path, None),
    };
    // A file that is there but cannot be read as a notebook is not overwritten.
    let mut book = match fs::read_to_string(&file) {
        Ok(text) => Book::from_text(&text).ok_or_else(|| format!("{} is not a notebook", file.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Book::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    // The paper may be a locked notebook somewhere else: a file of ours is no way around it.
    if !unlocked && book.paper.as_deref().is_some_and(|paper| lock::locked(Path::new(paper))) {
        return Err(LOCKED.into());
    }
    // A Supernote notebook that is the copy of ours (`App::copy`) is no paper: ours is the
    // notebook. Once a tablet or the cloud has changed the copy, it is the notebook: all
    // that was written here is in it as a tablet's strokes, and it is opened as any of
    // theirs. What we had is put aside, out of sight, until that happens again.
    if let (Some(note), Some((written, _))) = (&paper, book.copy) {
        match fs::read(note).map(|bytes| book::fingerprint(&bytes)) {
            Ok(print) if print == written => paper = None,
            Ok(_) => {
                let aside = file.with_file_name(format!(".{}.old", stem(&file) + ".notes"));
                fs::rename(&file, &aside).map_err(|e| format!("{}: {e}", aside.display()))?;
                book = Book::new();
            }
            Err(e) => return Err(format!("{}: {e}", note.display())),
        }
    }
    let fresh = book.paper.is_none() && paper.is_some();
    // The notebook that was named is the paper, wherever the two were moved or renamed to.
    if let Some(note) = &paper {
        book.paper = Some(note.to_string_lossy().into_owned());
    }
    let mut laid = None;
    let note = match &book.paper {
        Some(path) => match fs::read(path).map_err(|e| e.to_string()).and_then(|bytes| {
            laid = (fresh || book.laid.is_none()).then(|| book::print(&bytes));
            Ok(Notebook::read(&bytes)?)
        }) {
            Ok(note) => Some(note),
            // Named just now, it has to be there; later, the writing is still worth showing.
            Err(e) if paper.is_some() => return Err(format!("{path}: {e}")),
            Err(e) => {
                eprintln!("notes: {path}: {e}");
                None
            }
        },
        None => None,
    };
    if let (true, Some(note)) = (fresh, &note) {
        // The pages lie on the notebook as it is now: what is written on them can go into
        // that one, and into no other (`App::write_back`).
        book.laid = laid;
        book.lay_paper(note.pages.len());
        supernote::marks(&mut book, note, file.parent().unwrap_or(Path::new("/")));
    } else if let (None, Some(note)) = (book.laid, &note) {
        // A file of ours from before it said which notebook the pages were laid on: if it
        // holds only what opening the notebook lays, it is as good as laid on it now.
        let mut bare = Book::new();
        bare.lay_paper(note.pages.len());
        supernote::marks(&mut bare, note, file.parent().unwrap_or(Path::new("/")));
        if bare.pages == book.pages {
            book.laid = laid;
        }
    }
    Ok((file, book, note))
}

pub struct App {
    /// The window's picture, and the part of it that has changed since `frame` last said so.
    pub canvas: Canvas,
    damage: Option<Rect>,
    /// A second picture, which the next one is drawn into: the one before stays, to see what
    /// went (`went`). And the page the picture shows, by its id; none on a screen of its own.
    spare: Vec<u32>,
    showing: Option<u32>,
    /// The picture is not what `render` would draw.
    stale: bool,
    /// What on the picture answers a touch, as `render` last said.
    spots: Vec<Spot>,
    pub book: Book,
    pub file: PathBuf,
    /// The Supernote notebook under the pages, and the picture of the open page's paper.
    note: Option<Notebook>,
    paper: Option<((Option<usize>, bool, String), Vec<u8>)>,
    /// Quarter turns to the left that take the window's picture to the panel's: 1 upright.
    pub turns: u8,
    pub nibs: [Nib; 3],
    pub tool: Tool,
    pub rubber: Rubber,
    reach: i32,
    panel: Panel,
    /// The row of buttons is put away, to see the whole page.
    bare: bool,
    selection: Option<Selection>,
    /// The frame is being dragged by this, from here to there on the page.
    drag: Option<(Grip, Point, Point)>,
    /// What was copied: strokes, pages.
    clip: Vec<Rc<Stroke>>,
    page_clip: Vec<Page>,
    /// In the small pictures, while several pages are being marked: the marked ones, by id.
    marked: Option<Vec<u32>>,
    /// Where the pen is in the window and on the page, and how hard it is pressed, of 65535.
    tip: Point,
    pen: Point,
    pressure: u32,
    /// The pen is at the screen, and when it last was.
    near: bool,
    seen: u64,
    /// The stroke the pen is drawing if its tip is down on the page; where it last rested, and
    /// since when.
    stroke: Option<Stroke>,
    rest: (Point, u64),
    /// The line the lasso (or the eraser, true) is drawing around something.
    around: Option<(Vec<Point>, bool)>,
    /// The eraser is down: where it was last, and whether it has taken something away.
    erasing: Option<(Point, bool)>,
    touches: Vec<Touch>,
    /// When two fingers last tapped together.
    tapped: u64,
    /// Milliseconds on a clock that only goes forward; whoever calls sets it first.
    pub now: u64,
    /// Asks of whoever owns the window: tell the screen driver anew where the pen writes by
    /// itself (now; or when the pen is up and this many more pictures have been shown), and
    /// turn the screen.
    pub ink_due: bool,
    pub settle: u8,
    pub turn_asked: bool,
    /// Where ink, a frame or a panel went from the page while it stayed open: whoever owns the
    /// window asks the screen driver to clean that part of the screen (`clean_request`).
    pub gone: Option<Rect>,
    /// The settings app is to be started (`main` asks the compositor).
    pub settings_asked: bool,
    /// What is to be handed to the planner (`main` does it, and says how it went).
    pub plan: Option<ui::plan::Excerpt>,
    /// Handwriting can be read here: `words::able`, asked once by whoever owns the window.
    pub reads: bool,
    /// For a program that reads, to be started by whoever owns the window.
    pub job: Option<Job>,
    /// What the text of what the lasso holds is for, while that is being read.
    reading: Option<Ask>,
    /// The pages that were not read yet are being read.
    looking: bool,
    /// The window is to be closed: the program is done.
    pub quit: bool,
    /// The file that keeps how the pens are set between runs, if there is to be one.
    pub state: Option<PathBuf>,
    /// The notebook and page last written into `pages.txt` (`keep_page`).
    left: (PathBuf, usize),
    /// Where the bar of tools stands.
    pub side: Side,
    /// Pictures that are exported are made smaller afterwards (`export::smaller`).
    pub small: bool,
    /// The list of notebooks: the folder it does not go above, the folder shown, what a tap
    /// does, the notebook being moved, the one whose small menu is shown.
    root: PathBuf,
    folder: PathBuf,
    mode: Mode,
    held: Option<PathBuf>,
    picked: Option<PathBuf>,
    /// What went wrong or was done last: shown until the next touch.
    pub said: String,
    /// A question before something is deleted: its title, a sentence, what yes does.
    asking: Option<(String, String, Act)>,
    /// Where links were followed from: notebook and page.
    trail: Vec<(PathBuf, u32)>,
    /// What is typed, and the keys as they are now.
    field: Field,
    pub keyboard: Keyboard,
    /// What the last search found: the words, where they are, and what a tap does; and what
    /// was searched for, or nothing if these are the keywords.
    pub found: Vec<(String, String, Act)>,
    searched: Option<String>,
    /// Says whether a typed password is the one that locks files (`ui::lock::CHECK`); without
    /// it a locked notebook is not opened at all.
    pub check: Option<fn(&str) -> bool>,
    /// While the password of a locked notebook is asked for: what was being done, to be done
    /// again when it is right. And the notebook it was right for, until that is done: all
    /// that is ever kept of a password, and only here, in memory.
    after: Option<Act>,
    unlocked: Option<PathBuf>,
}

impl App {
    pub fn new(file: PathBuf, book: Book, note: Option<Notebook>) -> Self {
        let nib = |width| Nib { pen: Pen::Fine, width, grey: 0 };
        let folder = file.parent().unwrap_or(Path::new("/")).to_path_buf();
        // On the tablet the list of notebooks is the folder of notebooks and what is in it.
        let notes = files().join("Note");
        Self {
            canvas: Canvas::default(),
            damage: None,
            spare: Vec::new(),
            showing: None,
            stale: true,
            spots: Vec::new(),
            root: if folder.starts_with(&notes) { notes } else { folder.clone() },
            folder,
            book,
            file,
            note,
            paper: None,
            turns: 0,
            nibs: [nib(3), nib(5), nib(9)],
            tool: Tool::Pen(1),
            rubber: Rubber::Strokes,
            reach: REACHES[1].0,
            panel: Panel::None,
            bare: false,
            selection: None,
            drag: None,
            clip: Vec::new(),
            page_clip: Vec::new(),
            marked: None,
            tip: (0, 0),
            pen: (0, 0),
            pressure: 0,
            near: false,
            seen: 0,
            stroke: None,
            rest: ((0, 0), 0),
            around: None,
            erasing: None,
            touches: Vec::new(),
            tapped: 0,
            now: 0,
            ink_due: true,
            settle: 0,
            turn_asked: false,
            gone: None,
            settings_asked: false,
            plan: None,
            reads: false,
            job: None,
            reading: None,
            looking: false,
            quit: false,
            left: (PathBuf::new(), 0),
            state: None,
            side: Side::Top,
            small: false,
            mode: Mode::Open,
            held: None,
            picked: None,
            said: String::new(),
            asking: None,
            trail: Vec::new(),
            field: Field::new(),
            keyboard: Keyboard::new(),
            found: Vec::new(),
            searched: None,
            check: lock::CHECK,
            after: None,
            unlocked: None,
        }
    }

    /// The program with no notebook open: the one at `path` is locked, and its password is
    /// asked for first. `check` says whether it is right.
    pub fn locked(path: PathBuf, check: fn(&str) -> bool) -> Self {
        // (The list of notebooks is where that one is; nothing is read or kept until it opens.)
        let mut app = Self::new(path.with_extension("notes"), Book::new(), None);
        (app.file, app.check) = (PathBuf::new(), Some(check));
        app.act(Act::File(path));
        app
    }

    /// No notebook is open: the one asked for waits for its password.
    fn nothing(&self) -> bool {
        self.file.as_os_str().is_empty()
    }

    /// The password of a locked notebook is being asked for.
    fn asks(&self) -> bool {
        matches!(self.panel, Panel::Type(Ask::Unlock(_)))
    }

    /// The window's size for the way the screen is turned.
    pub fn window(&self) -> Point {
        if self.turns % 2 == 1 { PAGE } else { PANEL }
    }

    /// The picture has that size. For a moment after a turn it has not.
    fn fits(&self) -> bool {
        (self.canvas.width, self.canvas.height) == self.window()
    }

    /// The window has this size now.
    pub fn resize(&mut self, width: i32, height: i32) {
        if (self.canvas.width, self.canvas.height) != (width, height) {
            self.canvas = Canvas::new(width, height);
            self.changed();
        }
    }

    /// The screen was turned.
    pub fn turned(&mut self, turns: u8) {
        (self.turns, self.showing) = (turns, None);
        self.changed();
    }

    /// The pen is drawing a stroke: no time to bring the driver's ink in line.
    pub fn writing(&self) -> bool {
        self.stroke.is_some()
    }

    /// The pen is drawing a line that the screen driver's own ink shows just as the picture
    /// will: black and of one width.
    pub fn inked(&self) -> bool {
        self.stroke.as_ref().is_some_and(|stroke| stroke.pen == Pen::Fine && stroke.grey == 0) && self.direct() > 0
    }

    fn view(&self) -> View {
        View { turns: self.turns, shrink: 1, at: (0, 0) }
    }

    /// The picture of the paper under a page, if it has any.
    fn under(&self, page: &Page) -> Option<Vec<u8>> {
        if let Some(index) = page.paper {
            return supernote::paper(self.note.as_ref()?, index, page.taken);
        }
        // Paper of one's own: a picture in the folder Templates, made the size of the page.
        // shortcut: PNG only, and every so-manieth pixel of one of another size; other kinds
        // of picture and PDF pages when somebody has paper in them.
        let picture = fs::read(self.templates().join(&page.template)).ok().filter(|_| page.template.ends_with(".png"))?;
        let (wide, high, greys) = snformat::png_greys(&picture).filter(|&(wide, high, _)| wide > 0 && high > 0)?;
        let (width, height) = (PAGE.0 as usize, PAGE.1 as usize);
        Some((0..width * height).map(|at| greys[(at / width) * high / height * wide + (at % width) * wide / width]).collect())
    }

    /// Where one's own paper is kept: next to the notebook.
    fn templates(&self) -> PathBuf {
        self.file.parent().unwrap_or(Path::new("/")).join("Templates")
    }

    /// Before ink of the open page is rubbed out, moved or sorted into layers: if the page lies
    /// on one of a Supernote notebook, that one's pen strokes become its own.
    fn take(&mut self) {
        let page = &mut self.book.pages[self.book.page];
        if let (Some(note), Some(index)) = (&self.note, page.paper.filter(|_| !page.taken)) {
            if index < note.pages.len() {
                supernote::take(page, note, index);
                self.changed();
            }
        }
    }

    /// The part of the window that the bar of tools leaves to the page: where the pen writes.
    pub fn area(&self) -> ui::Rect {
        let (w, h) = self.window();
        match self.side {
            _ if self.bare => ui::Rect::new(0, 0, w, h),
            Side::Top => ui::Rect::new(0, BAR, w, h - BAR),
            Side::Bottom => ui::Rect::new(0, 0, w, h - BAR),
            Side::Left => ui::Rect::new(BAR, 0, w - BAR, h),
            Side::Right => ui::Rect::new(0, 0, w - BAR, h),
        }
    }

    fn nib(&self) -> Option<Nib> {
        match self.tool {
            Tool::Pen(slot) => Some(self.nibs[slot]),
            _ => None,
        }
    }

    /// The thinnest line the pen that is picked draws, which the screen driver can draw by
    /// itself the moment the pen moves; 0 if it cannot: the driver's ink is black, of one width.
    fn direct(&self) -> i32 {
        let plain = self.panel == Panel::None && self.asking.is_none() && self.selection.is_none() && !self.pinned() && self.fits();
        match self.nib().filter(|nib| nib.grey == 0 && plain) {
            Some(Nib { pen: Pen::Fine, width, .. }) => width,
            Some(Nib { pen: Pen::Ink, width, .. }) => odd(width as f32 * 0.4),
            Some(Nib { pen: Pen::Marker, width, .. }) => 3 * width,
            Some(Nib { pen: Pen::Nib, width, .. }) => odd(width as f32 * 0.25),
            None => 0,
        }
    }

    /// A part of the window as the screen driver counts: left, top, right, bottom on the panel.
    // shortcut: takes the window to be the whole screen, which holds for a full-screen one.
    fn on_panel(&self, (left, top, right, bottom): Rect) -> [i32; 4] {
        let (a, b) = (turn((left, top), self.window(), self.turns), turn((right - 1, bottom - 1), self.window(), self.turns));
        [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0) + 1, a.1.max(b.1) + 1]
    }

    /// What to ask of the screen driver: the part of the panel where the pen writes (left, top,
    /// right, bottom), how thick, and a zero.
    pub fn ink_request(&self) -> [u16; 6] {
        let area = self.area();
        let [left, top, right, bottom] = self.on_panel((area.x, area.y, area.x + area.w, area.y + area.h));
        [left, top, right, bottom, self.direct(), 0].map(|n| n as u16)
    }

    /// What to ask of the screen driver, once, about where something went from the page: that
    /// part of the panel (left, top, right, bottom), to be cleaned of the shadow it left.
    pub fn clean_request(&mut self) -> Option<[u16; 4]> {
        self.gone.take().map(|gone| self.on_panel(gone).map(|n| n as u16))
    }

    /// Something that shows has changed: draw anew before the next picture goes out, and tell
    /// the driver again where the pen writes.
    fn changed(&mut self) {
        (self.stale, self.ink_due) = (true, true);
    }

    fn damaged(&mut self, part: Rect) {
        self.damage = join(self.damage, part);
    }

    /// Notes where the page lost something between the picture before (`spare` now) and this
    /// one: what got lighter there, be it rubbed out, taken back, moved, or a panel that was
    /// put away. Ink that is only added makes nothing lighter.
    // shortcut: a turned page, another notebook and a screen of its own change the whole
    // picture and ask for nothing: what they leave stays until the swipe that redraws the whole
    // panel. Ask for the whole page there if a page turns out to show the one before it more
    // than a flash after every turn would be in the way.
    fn went(&mut self) {
        let page = (!self.screen()).then(|| self.book.open().id);
        if core::mem::replace(&mut self.showing, page) != page || page.is_none() {
            return;
        }
        if let Some(lost) = ui::clean::lighter(&self.spare, &self.canvas.pixels, self.canvas.width, self.area()) {
            self.lost(lost);
        }
    }

    /// Has this part of the window cleaned of the shadow of what went from there.
    pub fn lost(&mut self, part: ui::Rect) {
        self.gone = join(self.gone, (part.x, part.y, part.x + part.w, part.y + part.h));
    }

    /// Brings the picture up to date, and what on it answers a touch.
    fn fresh(&mut self) {
        if self.stale && self.fits() {
            self.stale = false;
            // The paper of the open page: by what it is made from.
            let page = self.book.open();
            let wanted = (page.paper, page.taken, page.template.clone());
            if self.paper.as_ref().map(|(of, _)| of) != Some(&wanted) {
                self.paper = self.under(page).map(|mut paper| {
                    // A tablet smooths the edges of its ink: here they are hard, as ours are, and only
                    // the greys of its pens stay. In the file they are left as they are.
                    if page.paper.is_some() {
                        ui::text::sharp(&mut paper, PAGE.0 as usize, |grey| [snformat::rle::DARK, snformat::rle::LIGHT].contains(&grey));
                    }
                    (wanted, paper)
                });
            }
            // (Out of `self` for a moment, so that `render` can read the rest of it.)
            self.spare.resize(self.canvas.pixels.len(), WHITE);
            let mut canvas = Canvas { pixels: core::mem::take(&mut self.spare), ..self.canvas };
            self.spots = self.render(&mut canvas);
            self.spare = core::mem::replace(&mut self.canvas.pixels, canvas.pixels);
            self.went();
            self.damaged((0, 0, self.canvas.width, self.canvas.height));
            self.settle = 2;
        }
    }

    /// What answers a touch on the picture as it is now.
    #[cfg(test)]
    pub fn spots(&mut self) -> &[Spot] {
        self.fresh();
        &self.spots
    }

    /// Brings the picture up to date; says which part of it has changed since the last call.
    pub fn frame(&mut self) -> Option<Rect> {
        self.fresh();
        let (w, h) = (self.canvas.width, self.canvas.height);
        self.damage.take().map(|d| (d.0.max(0), d.1.max(0), d.2.min(w), d.3.min(h)))
    }

    /// Where the line that is typed into and the keys are, when something is typed.
    pub fn typing(&self) -> (ui::Rect, ui::Rect) {
        let (width, height) = (self.canvas.width, self.canvas.height);
        // Five rows of keys, each a little over a centimetre, whichever way the screen is turned.
        (ui::Rect::new(kit::MARGIN, BAR + 40, width - 2 * kit::MARGIN, 112), ui::Rect::new(0, height - 624, width, 624))
    }

    /// The places of the lasso's frame to drag it by, on the page: the corner that makes it
    /// larger and the knob that turns it.
    fn grips(&self, (left, top, right, bottom): Rect) -> (Point, Point) {
        let above = top - 70;
        ((right, bottom), ((left + right) / 2, if above < 20 { bottom + 70 } else { above }))
    }

    /// Where the drag that is going on takes a point of the page, and how much larger it makes
    /// things.
    fn dragged(&self) -> (Box<dyn Fn(Point) -> Point>, f32) {
        let (Some((grip, from, to)), Some(selection)) = (self.drag, &self.selection) else { return (Box::new(|at| at), 1.0) };
        let (left, top, right, bottom) = selection.frame;
        let length = |a: Point, b: Point| (((a.0 - b.0) as f32).powi(2) + ((a.1 - b.1) as f32).powi(2)).sqrt();
        match grip {
            Grip::Move => (Box::new(move |(x, y)| (x + to.0 - from.0, y + to.1 - from.1)), 1.0),
            // Away from the corner that stays.
            Grip::Resize => {
                let scale = (length(to, (left, top)) / length((right, bottom), (left, top)).max(1.0)).max(0.05);
                let grown = move |at: i32, corner: i32| corner + ((at - corner) as f32 * scale).round() as i32;
                (Box::new(move |(x, y)| (grown(x, left), grown(y, top))), scale)
            }
            Grip::Rotate => {
                let middle = ((left + right) as f32 / 2.0, (top + bottom) as f32 / 2.0);
                let angle = |at: Point| (at.1 as f32 - middle.1).atan2(at.0 as f32 - middle.0);
                let (sin, cos) = (angle(to) - angle(self.grips(selection.frame).1)).sin_cos();
                let turned = move |(x, y): Point| {
                    let (dx, dy) = (x as f32 - middle.0, y as f32 - middle.1);
                    ((middle.0 + dx * cos - dy * sin).round() as i32, (middle.1 + dx * sin + dy * cos).round() as i32)
                };
                (Box::new(turned), 1.0)
            }
        }
    }

    fn render_selection(&self, c: &mut Canvas) {
        let Some(selection) = &self.selection else { return };
        let (view, (left, top, right, bottom)) = (self.view(), selection.frame);
        if self.drag.is_some() {
            // Where the frame would be if the pen were lifted now.
            let map = self.dragged().0;
            let corners = [(left, top), (right, top), (right, bottom), (left, bottom), (left, top)];
            return c.line(&corners.map(|at| view.map(map(at))), 3, BLACK);
        }
        c.frame(view.area(selection.frame), 3, 12, BLACK);
        let (corner, knob) = self.grips(selection.frame);
        let (x, y) = view.map(corner);
        c.fill((x - 14, y - 14, x + 14, y + 14), BLACK);
        let knob = view.map(knob);
        c.line(&[knob], 31, BLACK);
        c.line(&[knob], 19, WHITE);
    }

    /// How the small pictures of the pages are laid out: how many across and down, the size of
    /// one's place, and of the picture itself.
    fn grid(&self) -> (i32, i32, Point, Point) {
        let (width, height) = (self.canvas.width, self.canvas.height);
        let small = (self.window().0 / SMALLER, self.window().1 / SMALLER);
        let (across, tall) = (((width - 48) / (small.0 + 48)).max(1), small.1 + 76);
        // Between the bar and the two rows at the foot: which pages these are, what to do with them.
        (across, ((height - BAR - 24 - screens::PAGER - screens::STRIP) / tall).max(1), (width / across, tall), small)
    }

    /// The pages the small pictures show.
    fn listed(&self, starred: bool) -> Vec<usize> {
        // A star of ours, or one on the paper that has not been taken yet.
        let paper = |page: &Page| Some(!self.note.as_ref()?.pages.get(page.paper.filter(|_| !page.taken)?)?.stars().is_empty());
        let star = |page: &Page| page.layers.iter().any(|layer| layer.strokes.iter().any(|stroke| stroke.star)) || paper(page) == Some(true);
        (0..self.book.pages.len()).filter(|&i| !starred || star(&self.book.pages[i])).collect()
    }

    /// The pages that Copy, Move and Delete of the small pictures are about, by their places:
    /// the marked ones while pages are being marked, else the open one.
    fn chosen(&self) -> Vec<usize> {
        match &self.marked {
            Some(marked) => (0..self.book.pages.len()).filter(|&i| marked.contains(&self.book.pages[i].id)).collect(),
            None => vec![self.book.page],
        }
    }

    /// How many rows of a list are shown at a time.
    fn room(&self, sheet: &Sheet) -> usize {
        let height = self.canvas.height;
        let rows = match sheet {
            // Under the bar, over the row that says which rows these are; the notebooks also
            // over what is said while one is moved or picked.
            Sheet::Files if self.held.is_some() || self.mode == Mode::Link => (height - BAR - screens::PAGER - screens::STRIP) / kit::ROW,
            Sheet::Found => (height - BAR - kit::HEADING - screens::PAGER) / kit::ROW,
            // In a panel under the bar, with its heading and its button.
            Sheet::Paper => (self.area().h - 2 * screens::GAP - kit::HEADING - screens::PAGER - 200) / kit::ROW,
            _ => (height - BAR - screens::PAGER) / kit::ROW,
        };
        rows.max(1) as usize
    }

    /// The lines of paper there are: the built-in ones, then one's own, by the name the file
    /// keeps and the one shown.
    fn papers(&self) -> Vec<(String, String)> {
        // One's own: the PNG pictures in the folder Templates. (The file keeps the name as one
        // word, so one with a space in it is not offered.)
        let mut own: Vec<String> = fs::read_dir(self.templates()).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).collect();
        own.retain(|name| name.ends_with(".png") && !name.contains(char::is_whitespace));
        own.sort();
        let built = TEMPLATES.iter().map(|(name, shown)| (name.to_string(), shown.to_string()));
        built.chain(own.into_iter().map(|name| (name.clone(), name.trim_end_matches(".png").to_string()))).collect()
    }

    /// How the pens and the eraser are set and where the bar stands, as the lines of `notes.txt`.
    pub fn pens_text(&self) -> String {
        let name = |pen: Pen| PENS.iter().find(|(kind, ..)| *kind == pen).map_or("fine", |(_, name, _)| name);
        let pens: String = self.nibs.iter().enumerate().map(|(slot, nib)| format!("pen{}={} {} {}\n", slot + 1, name(nib.pen), nib.width, nib.grey)).collect();
        let rubber = RUBBERS.iter().find(|(kind, ..)| *kind == self.rubber).map_or("strokes", |(_, name, _)| name);
        let side = SIDES.iter().find(|(side, ..)| *side == self.side).map_or("top", |(_, name, _)| name);
        format!("{pens}eraser={rubber} {}\n{}bar={side}\n", self.reach, if self.small { "pictures=small\n" } else { "" })
    }

    /// Sets the pens and the eraser from such lines. A line that makes no sense leaves what
    /// it is about as it was: a broken file means the pens the program starts with.
    pub fn set_pens(&mut self, text: &str) {
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let words: Vec<&str> = value.split_whitespace().collect();
            let number = |at: usize| words.get(at).and_then(|word| word.parse::<i32>().ok());
            let slot = ["pen1", "pen2", "pen3"].iter().position(|name| *name == key);
            match (slot, &words[..]) {
                (Some(slot), [kind, _, _]) => {
                    let pen = PENS.iter().find(|(_, name, _)| name == kind).map(|(pen, ..)| *pen);
                    let width = number(1).filter(|width| WIDTHS.iter().any(|(known, _)| known == width));
                    let level = number(2).filter(|level| GREYS.iter().any(|(known, _)| *known as i32 == *level));
                    if let (Some(pen), Some(width), Some(level)) = (pen, width, level) {
                        self.nibs[slot] = Nib { pen, width, grey: level as u8 };
                    }
                }
                (None, [kind, _]) if key == "eraser" => {
                    let rubber = RUBBERS.iter().find(|(_, name, _)| name == kind).map(|(rubber, ..)| *rubber);
                    let reach = number(1).filter(|reach| REACHES.iter().any(|(known, _)| known == reach));
                    if let (Some(rubber), Some(reach)) = (rubber, reach) {
                        (self.rubber, self.reach) = (rubber, reach);
                    }
                }
                (None, [size]) if key == "pictures" => self.small = *size == "small",
                (None, [place]) if key == "bar" => self.side = SIDES.iter().find(|(_, name, _)| name == place).map_or(self.side, |(side, ..)| *side),
                _ => {}
            }
        }
        self.changed();
    }

    /// Turns to the page the open notebook was left on, the last time it was open here:
    /// `pages.txt` beside the pens' file has a line "PAGE<tab>FILE" for each notebook, the
    /// newest last. A notebook that has lost pages since opens on its last one.
    pub fn resume(&mut self) {
        let Some(pages) = self.state.as_ref().map(|state| state.with_file_name("pages.txt")) else { return };
        let text = fs::read_to_string(pages).unwrap_or_default();
        let kept = text.lines().rev().filter_map(|line| line.split_once('\t')).find(|(_, file)| Path::new(file) == self.file);
        if let Some(page) = kept.and_then(|(page, _)| page.parse::<usize>().ok()) {
            self.book.page = page.min(self.book.pages.len() - 1);
            self.left = (self.file.clone(), self.book.page);
            self.changed();
        }
    }

    /// Which page is open, for a way back to it that lasts: its name, and its place in case the
    /// name is gone. A page that lies on one of a Supernote notebook has the name it has there:
    /// ours for it are given anew each time.
    pub fn place(&self) -> String {
        let page = self.book.open();
        let theirs = self.note.as_ref().zip(page.paper).and_then(|(note, at)| snformat::get(&note.pages.get(at)?.fields, "PAGEID"));
        format!("{} {}", theirs.map_or(page.id.to_string(), String::from), self.book.page)
    }

    /// Turns to a page by what `place` said of it.
    pub fn go_to(&mut self, name: &str, at: usize) {
        let theirs = self.note.as_ref().and_then(|note| note.pages.iter().position(|page| snformat::get(&page.fields, "PAGEID") == Some(name)));
        let found = match theirs {
            Some(at) => self.book.pages.iter().position(|page| page.paper == Some(at)),
            None => name.parse().ok().and_then(|id| self.book.find(id)),
        };
        self.release();
        self.changed();
        self.book.page = found.unwrap_or(at).min(self.book.pages.len() - 1);
    }

    /// A picture of what the lasso holds, and nothing around it, for the planner.
    fn excerpt(&mut self, digest: bool) {
        let Some(selection) = &self.selection else { return };
        // What is locked is shown to who knows the password, and copied nowhere.
        if lock::locked(&self.file) || self.book.paper.as_deref().is_some_and(|paper| lock::locked(Path::new(paper))) {
            self.said = lock::kept(&stem(&self.file));
            return;
        }
        let (left, top, right, bottom) = selection.frame;
        let view = View { turns: self.turns, shrink: 1, at: (0, 0) };
        let (left, top, right, bottom) = view.area((left - 24, top - 24, right + 24, bottom + 24));
        let mut c = Canvas::new(right - left, bottom - top);
        let strokes = self.book.open().strokes();
        selection.which.iter().for_each(|&i| draw_stroke(&mut c, &strokes[i], View { at: (-left, -top), ..view }, 0));
        self.plan = Some(ui::plan::Excerpt {
            digest,
            what: ui::plan::What::Picture(c.width as usize, c.height as usize, c.pixels.iter().map(|&pixel| pixel as u8).collect()),
            file: self.file.clone(),
            place: self.place(),
            source: format!("{}, page {}", stem(&self.file), self.book.page + 1),
            // A to-do is read by the planner, from how the pen went.
            ink: if digest { String::new() } else { selection.which.iter().map(|&i| strokes[i].points.iter().map(|&at| View { at: (-left, -top), ..view }.map(at)).map(|(x, y)| format!("{x}:{y}")).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("/") },
        });
    }

    /// Keeps which page the open notebook is on, when that has changed since it was last
    /// kept: called after everything that may turn a page. Written under another name and
    /// swapped in whole.
    // shortcut: the 200 notebooks opened last, and none whose name has a line break in it
    // (that one opens on its first page); a table by notebook if that is ever missed.
    pub fn keep_page(&mut self) {
        if self.left.1 == self.book.page && self.left.0 == self.file {
            return;
        }
        self.left = (self.file.clone(), self.book.page);
        let (Some(pages), Some(file)) = (self.state.as_ref().map(|state| state.with_file_name("pages.txt")), self.file.to_str()) else { return };
        if file.contains('\n') {
            return;
        }
        let old = fs::read_to_string(&pages).unwrap_or_default();
        let others: Vec<&str> = old.lines().filter(|line| line.split_once('\t').is_some_and(|(_, other)| other != file)).collect();
        let mut text: String = others[others.len().saturating_sub(199)..].iter().flat_map(|line| [line, "\n"]).collect();
        text.push_str(&format!("{}\t{file}\n", self.book.page));
        let part = pages.with_extension("part");
        let kept = fs::create_dir_all(pages.parent().unwrap_or(Path::new("/"))).and_then(|()| fs::write(&part, text)).and_then(|()| fs::rename(&part, &pages));
        if let Err(e) = kept {
            eprintln!("notes: {}: {e}", pages.display());
        }
    }

    /// Keeps how the pens and the eraser are set for the next time the program runs.
    fn remember(&self) {
        let Some(path) = &self.state else { return };
        let kept = fs::create_dir_all(path.parent().unwrap_or(Path::new("/"))).and_then(|()| fs::write(path, self.pens_text()));
        if let Err(e) = kept {
            eprintln!("notes: {}: {e}", path.display());
        }
    }

    /// The page at place `index` as it is on paper: its greys, row after row.
    fn picture(&self, index: usize) -> Vec<u8> {
        let page = &self.book.pages[index];
        let mut c = Canvas::new(PAGE.0, PAGE.1);
        paint(&mut c, page, self.under(page).as_deref(), View { turns: 1, shrink: 1, at: (0, 0) });
        c.pixels.iter().map(|&pixel| pixel as u8).collect()
    }

    /// The first page as a picture file (a binary PPM) that is at most `width` x `height` and
    /// has the page's proportions; never larger than the page.
    pub fn thumb(&self, width: usize, height: usize) -> Vec<u8> {
        let (greys, w, h) = (self.picture(0), PAGE.0 as usize, PAGE.1 as usize);
        let wide = width.min(height * w / h).clamp(1, w);
        let high = (wide * h / w).max(1);
        let mut file = format!("P6\n{wide} {high}\n255\n").into_bytes();
        for y in 0..high {
            for x in 0..wide {
                // The mean of the pixels that become this one, so that thin lines stay as grey.
                let (left, right, top, bottom) = (x * w / wide, ((x + 1) * w / wide).max(x * w / wide + 1), y * h / high, ((y + 1) * h / high).max(y * h / high + 1));
                let sum: usize = (top..bottom).map(|row| greys[row * w + left..row * w + right].iter().map(|&grey| grey as usize).sum::<usize>()).sum();
                file.extend([(sum / ((right - left) * (bottom - top))) as u8; 3]);
            }
        }
        file
    }

    fn save(&mut self) {
        if self.nothing() {
            return;
        }
        if let Err(e) = self.book.save(&self.file) {
            eprintln!("notes: {}: {e}", self.file.display());
            self.said = "The notebook could not be saved. The storage may be full.".into();
            self.stale = true;
        }
    }

    /// Saves and asks whoever owns the window to close it.
    fn leave(&mut self) {
        // Every change is in the file already. One that was never written to becomes a file
        // now, unless it would only be the empty writing on a Supernote notebook.
        if self.file.exists() || self.book.paper.is_none() {
            self.save();
        }
        self.copy();
        self.quit = true;
    }

    /// Keeps a notebook of ours as a Supernote one too, `X.note` next to `X.notes`: what
    /// Supernote tablets and their cloud read. When the notebook is left, if it changed.
    /// What was written on a Supernote notebook goes into that notebook instead
    /// (`write_back`). Never over a `.note` that was not written here or was changed since.
    // shortcut: a notebook that is not left (the power goes, the program is stopped) keeps
    // its older copy until it is next opened and left; and the copy has a new id of its own
    // every time. Write it after every change, with an id that stays, when either matters.
    pub fn copy(&mut self) {
        if self.book.paper.is_some() {
            return self.write_back();
        }
        let Some(note) = twin(&self.file).filter(|_| self.file.exists()) else { return };
        let kept = self.book.copy.take();
        let now = book::fingerprint(self.book.to_text().as_bytes());
        self.book.copy = kept;
        match (fs::read(&note).ok().map(|bytes| book::fingerprint(&bytes)), kept) {
            (Some(there), Some((written, then))) if there == written && then == now => return,
            (Some(there), Some((written, _))) if there == written => {}
            (None, _) => {}
            _ => return,
        }
        let (bytes, fresh) = (self.as_note(), note.with_extension("new"));
        if let Err(e) = fs::write(&fresh, &bytes).and_then(|()| fs::rename(&fresh, &note)) {
            return eprintln!("notes: {}: {e}", note.display());
        }
        self.book.copy = Some((book::fingerprint(&bytes), now));
        self.save();
    }

    /// Writes what was written here on a Supernote notebook into that notebook itself, so
    /// that Supernote tablets and their cloud have it: when the notebook is left, if anything
    /// was done to it here. The notebook is then opened anew as the paper, with empty pages
    /// of ours on it; our file next to it, which held nothing else, is put out of sight
    /// (`.X.notes.old`), and so is the notebook as it was (`.X.note.old`), once each.
    ///
    /// Nothing is written, and all stays in our file as it was, if the notebook is no longer
    /// the one the pages were laid on (a tablet or the cloud has changed it), if something
    /// done here cannot be written into it without losing anything (`supernote::merge`), or
    /// if what would be written does not read back as it should.
    // shortcut: the whole notebook is written anew (to a second file, for safety), which for
    // the largest ones takes as long as the storage takes to write them; append the changed
    // pages the way the tablets do if leaving such a notebook is too slow.
    fn write_back(&mut self) {
        let Some(path) = twin(&self.file).filter(|path| self.file.exists() && self.book.paper.as_deref() == path.to_str()) else { return };
        let Some(note) = &self.note else { return };
        let name = stem(&path);
        let kept = |why: String| eprintln!("notes: {} is not written, what was written on it stays in {}: {why}", path.display(), self.file.display());
        let merged = match supernote::merge(&self.book.pages, note, &name, self.file.parent().unwrap_or(Path::new("/")), |page| self.under(page)) {
            Ok(merged) => merged,
            Err(why) => return kept(why),
        };
        // Nothing was done here: the notebook stays the file it is, for the cloud too.
        if merged == *note {
            return;
        }
        let there = match fs::read(&path) {
            Ok(there) => there,
            Err(e) => return kept(e.to_string()),
        };
        if Some(book::print(&there)) != self.book.laid || Notebook::read(&there).ok().as_ref() != Some(note) {
            return kept("it is not the notebook the pages were laid on: a tablet or the cloud has changed it".into());
        }
        // Read back before it takes the notebook's place: it is what was meant, and every
        // page that is not the tablet's own as it was has strokes that can be taken apart
        // and a picture.
        let bytes = merged.write();
        let sound = |back: &Notebook| {
            let whole = |(index, page): (usize, &snformat::Page)| note.pages.contains(page) || (page.block("TOTALPATH").is_none() || page.strokes().is_some()) && back.picture(index).is_some();
            *back == merged && !back.pages.is_empty() && back.pages.iter().enumerate().all(whole)
        };
        if !Notebook::read(&bytes).is_ok_and(|back| sound(&back)) {
            return kept("what would be written does not read back as it should".into());
        }
        // By way of a second file that is whole on the storage before it gets the name; the
        // notebook as it was keeps a name of its own.
        let hidden = |ending: &str| path.with_file_name(format!(".{name}.note.{ending}"));
        let (fresh, old) = (hidden("new"), hidden("old"));
        let written = fs::File::create(&fresh)
            .and_then(|mut file| file.write_all(&bytes).and_then(|()| file.sync_all()))
            .and_then(|()| {
                let _ = fs::remove_file(&old);
                fs::hard_link(&path, &old).or_else(|_| fs::copy(&path, &old).map(drop))
            })
            .and_then(|()| fs::rename(&fresh, &path));
        if let Err(e) = written {
            let _ = fs::remove_file(&fresh);
            return kept(e.to_string());
        }
        // Should our file stay where it is, what it holds shows twice, and nothing is lost.
        if let Err(e) = fs::rename(&self.file, self.file.with_file_name(format!(".{name}.notes.old"))) {
            eprintln!("notes: {}: {e}", self.file.display());
        }
        // On with the notebook as `load` opens it now, without reading it again.
        let mut book = Book::new();
        (book.paper, book.laid) = (self.book.paper.take(), Some(book::print(&bytes)));
        book.lay_paper(merged.pages.len());
        supernote::marks(&mut book, &merged, self.file.parent().unwrap_or(Path::new("/")));
        book.page = self.book.page.min(book.pages.len() - 1);
        (self.book, self.note, self.paper, self.showing) = (book, Some(merged), None, None);
        self.release();
        self.changed();
    }

    /// The notebook as a Supernote one: with the strokes of every page that lies on a
    /// Supernote one, taken or not.
    fn as_note(&self) -> Vec<u8> {
        let mut pages = self.book.pages.clone();
        for page in pages.iter_mut().filter(|page| !page.taken) {
            if let (Some(note), Some(index)) = (&self.note, page.paper) {
                supernote::take(page, note, index);
            }
        }
        supernote::write(&pages, &stem(&self.file), |page| self.under(page))
    }

    /// The notebook was changed.
    fn wrote(&mut self) {
        self.save();
        self.changed();
    }

    /// Lets go of what the lasso holds.
    fn release(&mut self) {
        (self.selection, self.drag) = (None, None);
    }

    /// The notebook at `path` is the open one.
    fn is_open(&self, path: &Path) -> bool {
        path.with_extension("notes") == self.file
    }

    /// Shows the notebook at `path` in place of the open one.
    /// A locked one is not read: where a password can be checked it is asked for (and
    /// nothing is said), else the person is told where the notebook opens.
    pub(crate) fn open(&mut self, path: PathBuf) -> Result<(), String> {
        let name = stem(&path);
        self.copy();
        let unlocked = self.unlocked.as_ref() == Some(&path);
        let (file, book, note) = load_as(path.clone(), unlocked).map_err(|e| {
            if e != LOCKED {
                eprintln!("notes: {e}");
                return format!("“{name}” cannot be opened. It is not a notebook this tablet can read.");
            }
            if self.check.is_none() {
                return lock::shut(&name);
            }
            // Dots for letters, and as many letters as the Supernote software allows.
            self.field = Field::secret();
            self.field.limit = 16;
            (self.keyboard, self.picked, self.after, self.panel) = (Keyboard::new(), None, None, Panel::Type(Ask::Unlock(path)));
            String::new()
        })?;
        (self.file, self.book, self.note, self.paper, self.showing) = (file, book, note, None, None);
        self.release();
        // Where it was left; a link that leads to a page of it turns on from there.
        self.resume();
        Ok(())
    }

    /// Makes what the lasso holds follow `map`, widths times `scale`.
    fn reshape(&mut self, map: &dyn Fn(Point) -> Point, scale: f32) {
        let Some(selection) = &mut self.selection else { return };
        self.book.transform(&selection.which, map, scale);
        let strokes = self.book.open().strokes();
        selection.frame = bounds(selection.which.iter().map(|&i| &*strokes[i])).unwrap_or(selection.frame);
        self.wrote();
    }

    /// Says `what` about the part of the open page in the lasso's frame, in place of what was
    /// said there of the `same` kind; or only takes that away. Lets go of the strokes.
    fn mark(&mut self, same: fn(&What) -> bool, what: Option<What>) {
        let Some(frame) = self.selection.as_ref().map(|selection| selection.frame) else { return };
        let under = |mark: &Mark| same(&mark.what) && mark.area.0 < frame.2 && frame.0 < mark.area.2 && mark.area.1 < frame.3 && frame.1 < mark.area.3;
        if what.is_some() || self.book.open().marks.iter().any(under) {
            let marks = &mut self.book.edit(false).marks;
            marks.retain(|mark| !under(mark));
            marks.extend(what.map(|what| Mark { area: frame, what }));
        }
        self.panel = Panel::None;
        self.release();
        self.wrote();
    }

    /// Writes pages as pictures, all of them as one PDF, or the notebook as a Supernote one:
    /// on the tablet into the folder for what is exported, elsewhere into a folder Export next
    /// to the notebook. Says what was written.
    fn export(&mut self, out: Out) -> Result<String, std::io::Error> {
        let folder = match self.file.starts_with(files()) {
            true => files().join("EXPORT"),
            false => self.file.parent().unwrap_or(Path::new("/")).join("Export"),
        };
        fs::create_dir_all(&folder)?;
        let (name, into) = (stem(&self.file), stem(&folder));
        if out == Out::Text {
            // Read by a program of its own; the file is there once it is whole.
            self.job = Some(Job::Text(folder.join(format!("{name}.txt"))));
            return Ok(format!("The handwriting is being read, which takes a few seconds for each page. “{name}.txt” will be in {into} when it is done."));
        }
        let pages = match out {
            Out::Page => self.book.page..self.book.page + 1,
            _ => 0..self.book.pages.len(),
        };
        if out == Out::Pdf || out == Out::Note {
            let file = format!("{name}.{}", if out == Out::Pdf { "pdf" } else { "note" });
            fs::write(folder.join(&file), match out {
                Out::Pdf => export::pdf(&pages.map(|index| self.picture(index)).collect::<Vec<_>>(), PAGE.0 as usize),
                _ => self.as_note(),
            })?;
            return Ok(format!("Saved “{file}” to {into}."));
        }
        let count = pages.len();
        let mut written = Vec::new();
        for index in pages {
            let file = folder.join(format!("{name}-{}.png", index + 1));
            fs::write(&file, export::png(&self.picture(index), PAGE.0 as usize))?;
            written.push(file);
        }
        // The pictures are there and whole; making them smaller takes its time beside the pen.
        // shortcut: if the program ends meanwhile, the pictures not reached stay as they are
        // (larger), and one `.part` file may stay next to them.
        if self.small {
            std::thread::spawn(move || written.iter().for_each(|file| drop(export::smaller(file))));
        }
        Ok(if count == 1 { format!("Saved this page to {into}.") } else { format!("Saved {count} pictures to {into}.") })
    }

    /// Goes where a link points.
    fn follow(&mut self, target: &Target) {
        let from = (self.file.clone(), self.book.open().id);
        let went = match target {
            Target::Page(id) => self.book.find(*id).map(|page| self.book.page = page).is_some(),
            Target::File(path) => match self.open(PathBuf::from(path)) {
                Ok(()) => true,
                Err(why) => {
                    self.said = why;
                    self.changed();
                    false
                }
            },
            // shortcut: nothing on the tablet shows web pages yet; hand the address to what does
            // when there is something.
            Target::Web(address) => {
                self.said = format!("Web pages cannot be opened on this tablet yet: {address}");
                self.changed();
                false
            }
        };
        if went {
            self.trail.push(from);
            self.release();
            self.changed();
        }
    }

    /// The link of the open page at a place on it.
    fn link_at(&self, (x, y): Point) -> Option<Target> {
        // A finger's width around it counts: a line of writing is thin.
        let hit = |mark: &&Mark| (mark.area.0 - 20..mark.area.2 + 20).contains(&x) && (mark.area.1 - 20..mark.area.3 + 20).contains(&y);
        self.book.open().marks.iter().filter(hit).find_map(|mark| match &mark.what {
            What::Link(target) => Some(target.clone()),
            _ => None,
        })
    }

    /// The typed text of this number among the marks of the open page: how large it is, its
    /// words in one line, and where its top left is.
    fn text(&self, text: usize) -> Option<(i32, String, Point)> {
        match self.book.open().marks.get(text) {
            Some(Mark { area, what: What::Text(scale, words) }) => Some((*scale, words.replace('\n', " "), (area.0, area.1))),
            _ => None,
        }
    }

    /// Puts typed text on the open page, in place of the one of the number `text` if there is
    /// one: its top left at `at`, in lines that end before the right edge. No words: it goes.
    // shortcut: one typeface, always along the page held upright, and a word longer than a
    // line runs over the edge; more when somebody needs it.
    // shortcut: text typed with the earlier fixed-width font keeps the lines and the area it
    // was given then, until it is edited or resized; lay it anew on opening if that shows.
    fn write(&mut self, text: Option<usize>, words: &str, scale: i32, at: Point) {
        let kind = letters(scale);
        let lines = kind.wrap(words, (PAGE.0 - 40 - at.0).max(kind.px));
        let wide = lines.iter().map(|line| kind.width(line)).max().unwrap_or(0);
        let mark = Mark { area: (at.0, at.1, at.0 + wide, at.1 + lines.len() as i32 * kind.line()), what: What::Text(scale, lines.join("\n")) };
        let (old, empty) = (text.filter(|_| self.text(text.unwrap_or(0)).is_some()), words.trim().is_empty());
        if old.is_none() && (empty || text.is_some()) {
            return;
        }
        let marks = &mut self.book.edit(false).marks;
        match old {
            Some(old) if empty => drop(marks.remove(old)),
            Some(old) => marks[old] = mark,
            None => marks.push(mark),
        }
        self.wrote();
    }

    /// Fills `found`: with the keywords of this notebook; or with what has `query` in it, here
    /// (keywords, typed text, handwriting as far as it was read) and in the other notebooks
    /// under the same top folder (`words::root`; their names too).
    fn search(&mut self, query: Option<&str>) {
        let wanted = words::fold(query.unwrap_or_default());
        let kept = self.state.as_ref().map(|state| state.with_file_name("words")).filter(|_| query.is_some());
        // One line of handwriting for each page that is not among the `hits` yet.
        let written = |path: &Path, hits: &[(usize, String)]| -> Vec<(usize, String)> {
            let pages = kept.as_ref().map_or(Vec::new(), |kept| words::kept(kept, path));
            let line = |(at, page): (usize, &words::Words)| Some((at, words::find(page, &wanted)?));
            pages.iter().enumerate().filter(|(at, _)| hits.iter().all(|(hit, _)| hit != at)).filter_map(line).collect()
        };
        let mut here = hits(&self.book, &wanted, query.is_some());
        here.extend(written(&self.file, &here).into_iter().filter(|(page, _)| *page < self.book.pages.len()));
        self.found = here.into_iter().map(|(page, words)| (words, format!("Page {}", page + 1), Act::Go(page))).collect();
        (self.mode, self.searched) = (Mode::Open, query.map(str::to_string));
        if query.is_none() {
            return;
        }
        // shortcut: reads what we have of every notebook whole; keep one list of the words of
        // all notebooks when there are so many that this is slow.
        for path in words::notebooks(&words::root(&files(), &self.file)) {
            if self.is_open(&path) {
                continue;
            }
            let name = stem(&path);
            if words::fold(&name).contains(&wanted) {
                self.found.push((name.clone(), "Notebook".into(), Act::File(path.clone())));
            }
            // Its name is in the list for all to see; what is in it is not looked at.
            if lock::locked(&path) {
                continue;
            }
            let book = fs::read_to_string(path.with_extension("notes")).ok().and_then(|text| Book::from_text(&text));
            let mut there = book.map_or(Vec::new(), |book| hits(&book, &wanted, true));
            there.extend(written(&path, &there));
            for (page, words) in there {
                self.found.push((words, format!("{name}, page {}", page + 1), Act::Open(path.clone(), page)));
            }
        }
    }

    /// Hands what the lasso holds to the reader; its text comes back to `heard`, for `ask`.
    fn hear(&mut self, ask: Ask) {
        let Some(selection) = &self.selection else { return };
        // As the page is held, so it was written.
        let view = View { turns: self.turns, shrink: 1, at: (0, 0) };
        let strokes = self.book.open().strokes();
        let ink: Vec<Vec<Point>> = selection.which.iter().map(|&i| strokes[i].points.iter().map(|&at| view.map(at)).collect()).collect();
        self.job = Some(Job::Read(words::spell(ink.iter())));
        (self.reading, self.said) = (Some(ask), READING.into());
    }

    /// What the reader made of what the lasso holds: into the line to type in. Nothing comes of
    /// it if the person has gone on to something else.
    pub fn heard(&mut self, text: Option<String>) {
        let Some(ask) = self.reading.take() else { return };
        if self.selection.is_none() || self.said != READING || self.panel != Panel::None {
            return;
        }
        let text = text.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        self.said.clear();
        self.changed();
        if text.is_empty() && ask == Ask::Convert {
            self.said = "No words were found in it.".into();
            return;
        }
        self.act(Act::Ask(ask));
        self.field.set(&text);
    }

    /// The pages that were not read yet are read now: a search that is on the screen is done again.
    pub fn looked(&mut self) {
        self.looking = false;
        if let (Panel::Sheet(Sheet::Found, _), Some(query)) = (&self.panel, self.searched.clone()) {
            self.search(Some(&query));
            self.changed();
        }
    }

    /// Puts typed text where what the lasso holds is, and that away: one step for undo.
    fn convert(&mut self, words: &str) {
        let Some(Selection { which, frame }) = self.selection.take().filter(|_| !words.is_empty()) else { return };
        // In the size that new text has, unless it would run over what is written below.
        let set = letters(2);
        let fits = set.wrap(words, (PAGE.0 - 40 - frame.0).max(set.px)).len() as i32 * set.line() <= (frame.3 - frame.1).max(set.line());
        self.write(None, words, if fits { 2 } else { 1 }, (frame.0, frame.1));
        self.book.remove(&which, true);
        self.release();
        self.wrote();
    }

    /// Enter on the password of the locked notebook at `path`: if it is right, what was being
    /// done goes on. What was typed is wiped at once, right or wrong, and never kept or told.
    fn unlock(&mut self, path: PathBuf) {
        let right = self.check.is_some_and(|check| check(self.field.text()));
        self.field.clear();
        self.changed();
        if !right {
            self.said = "Wrong password. Try again.".into();
            return;
        }
        (self.unlocked, self.panel) = (Some(path.clone()), Panel::None);
        match self.after.take() {
            Some(act) => self.act(act),
            None => self.follow(&Target::File(path.to_string_lossy().into_owned())),
        }
        // Open for what was asked, and for nothing after it.
        self.unlocked = None;
        // It was right, and still the notebook did not open (the file is broken): nothing to show.
        if self.nothing() && !self.asks() {
            self.quit = true;
        }
    }

    /// Enter was touched: does what the words were typed for; or stays, and says why not.
    fn typed(&mut self, ask: Ask) {
        if let Ask::Unlock(path) = ask {
            return self.unlock(path);
        }
        let words = self.field.text().trim().to_string();
        let pages = self.book.pages.len();
        self.changed();
        let done = match &ask {
            // Kept at once, so that it is in the list.
            Ask::Book => named(&self.folder, &words, ".notes").and_then(|path| self.open(path)).map(|()| {
                self.save();
                Panel::None
            }),
            Ask::Folder => named(&self.folder, &words, "").and_then(|path| fs::create_dir(path).map_err(|e| failed("The folder could not be made.", e))).map(|()| Panel::Sheet(Sheet::Files, 0)),
            Ask::Rename(old) => self.rename(old, &words).map(|()| Panel::Sheet(Sheet::Files, 0)),
            Ask::Layer(_) if words.is_empty() => Err("Give the layer a name.".to_string()),
            Ask::Layer(layer) => {
                self.book.edit(false).layers[*layer].name = words;
                self.save();
                Ok(Panel::Sheet(Sheet::Layers, 0))
            }
            Ask::Keyword => {
                self.mark(|what| matches!(what, What::Keyword(_)), (!words.is_empty()).then_some(What::Keyword(words)));
                Ok(Panel::None)
            }
            Ask::Web => {
                self.mark(|what| matches!(what, What::Link(_)), (!words.is_empty()).then_some(What::Link(Target::Web(words))));
                Ok(Panel::None)
            }
            Ask::Convert => {
                self.convert(&words);
                Ok(Panel::None)
            }
            Ask::Text(None) => Ok(if words.is_empty() { Panel::None } else { Panel::Place(None) }),
            Ask::Text(Some(text)) => {
                if let Some((scale, _, at)) = self.text(*text) {
                    self.write(Some(*text), &words, scale, at);
                }
                Ok(Panel::None)
            }
            Ask::Search => {
                self.search(Some(&words));
                Ok(Panel::Sheet(Sheet::Found, 0))
            }
            Ask::Page => match words.parse::<usize>() {
                Ok(number) if (1..=pages).contains(&number) => {
                    self.book.page = number - 1;
                    self.release();
                    Ok(Panel::None)
                }
                _ if pages == 1 => Err("This notebook has one page.".to_string()),
                _ => Err(format!("This notebook has pages 1 to {pages}.")),
            },
            Ask::Unlock(_) => return,
        };
        match done {
            Ok(panel) => self.panel = panel,
            Err(why) => self.said = why,
        }
    }

    /// Gives the notebook or folder at `old` the name `words`.
    fn rename(&mut self, old: &Path, words: &str) -> Result<(), String> {
        let ending = old.extension().filter(|_| !old.is_dir()).map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
        let new = named(old.parent().unwrap_or(Path::new("/")), words, &ending)?;
        // shortcut: links from other notebooks to this one go by its name and are lost; give
        // notebooks a number of their own when that hurts.
        for file in both(old) {
            let to = if file.is_dir() { new.clone() } else { new.with_extension(file.extension().unwrap_or_default()) };
            fs::rename(&file, &to).map_err(|e| failed("It could not be renamed.", e))?;
            // The open one keeps being written to, on its paper, under the new name.
            if file == self.file {
                self.file = to.clone();
            }
            if self.book.paper.as_deref() == file.to_str() {
                self.book.paper = Some(to.to_string_lossy().into_owned());
            }
        }
        Ok(())
    }

    /// Asks before something is deleted: `act` is done when the answer is yes.
    fn sure(&mut self, title: String, text: &str, act: Act) {
        self.asking = Some((title, text.to_string(), act));
    }

    /// Does what a touch stands for.
    pub fn act(&mut self, act: Act) {
        let slot = match self.tool {
            Tool::Pen(slot) => slot,
            _ => 0,
        };
        let frame = self.selection.as_ref().map(|selection| selection.frame);
        let undo = "It can be brought back with undo until the notebook is closed.";
        let pens = matches!(act, Act::Kind(_) | Act::Width(_) | Act::Grey(_) | Act::Rubber(_) | Act::Reach(_) | Act::Side(_) | Act::Small);
        // A locked notebook may stop this to ask for its password: then it is done again.
        let again = matches!(act, Act::File(_) | Act::Open(..) | Act::Return).then(|| act.clone()).filter(|_| !self.asks());
        self.changed();
        match act {
            Act::None => {}
            // A question goes, and what it was asked over stays.
            Act::Close if self.asking.take().is_some() => {}
            Act::Close => {
                // From typing a name, back to the list it is for; else to the page.
                self.panel = match &self.panel {
                    // No password after all: what was typed is wiped, and nothing was opened.
                    Panel::Type(Ask::Unlock(_)) => {
                        self.field.clear();
                        self.quit |= self.nothing();
                        if matches!(self.after.take(), Some(Act::File(_))) { Panel::Sheet(Sheet::Files, 0) } else { Panel::None }
                    }
                    Panel::Type(Ask::Book | Ask::Folder | Ask::Rename(_)) => Panel::Sheet(Sheet::Files, 0),
                    Panel::Type(Ask::Layer(_)) => Panel::Sheet(Sheet::Layers, 0),
                    _ => Panel::None,
                };
                (self.picked, self.marked) = (None, None);
            }
            Act::Bar(button) => self.press(button),
            Act::Show(sheet) => {
                if matches!(sheet, Sheet::Files) {
                    (self.mode, self.held, self.picked) = (Mode::Open, None, None);
                    // Where the open notebook is, if that is among the person's notebooks.
                    self.folder = self.file.parent().filter(|folder| folder.starts_with(&self.root)).unwrap_or(&self.root).to_path_buf();
                }
                if sheet == Sheet::Layers {
                    self.take();
                }
                self.panel = Panel::Sheet(sheet, 0);
            }
            Act::Scroll(later) => {
                let (across, down, ..) = self.grid();
                let step = match &self.panel {
                    Panel::Sheet(sheet, _) => self.room(sheet),
                    _ => (across * down) as usize,
                };
                if let Panel::Sheet(_, first) | Panel::Overview { first, .. } = &mut self.panel {
                    *first = if later { *first + step } else { first.saturating_sub(step) };
                }
            }
            Act::Kind(pen) => self.nibs[slot].pen = pen,
            Act::Width(width) => self.nibs[slot].width = width,
            Act::Grey(level) => self.nibs[slot].grey = level,
            Act::Rubber(rubber) => self.rubber = rubber,
            Act::Reach(reach) => self.reach = reach,
            Act::Side(side) => (self.side, self.panel) = (side, Panel::None),
            Act::Clear => {
                self.panel = Panel::None;
                self.take();
                if self.book.clear() {
                    self.wrote();
                }
            }
            Act::Copy | Act::Cut | Act::Delete => {
                let Some(selection) = &self.selection else { return };
                if act != Act::Delete {
                    let strokes = self.book.open().strokes();
                    self.clip = selection.which.iter().map(|&i| strokes[i].clone()).collect();
                }
                if act != Act::Copy {
                    self.book.remove(&selection.which, false);
                    self.release();
                    self.wrote();
                }
            }
            Act::Paste => {
                // A little off from where it was copied, held by the lasso to be put in place.
                let which = self.book.paste(&self.clip, (40, 40));
                let strokes = self.book.open().strokes();
                let frame = bounds(which.iter().map(|&i| &*strokes[i])).unwrap_or_default();
                (self.selection, self.tool, self.panel) = (Some(Selection { which, frame }), Tool::Lasso, Panel::None);
                self.wrote();
            }
            Act::Flip(upend) => {
                if let Some((left, top, right, bottom)) = frame {
                    self.reshape(&|(x, y)| if upend { (x, top + bottom - 1 - y) } else { (left + right - 1 - x, y) }, 1.0);
                }
            }
            Act::Quarter => {
                if let Some((left, top, right, bottom)) = frame {
                    let (cx, cy) = ((left + right) / 2, (top + bottom) / 2);
                    self.reshape(&|(x, y)| (cx - (y - cy), cy + (x - cx)), 1.0);
                }
            }
            Act::Title(style) => self.mark(|what| matches!(what, What::Title(_)), style.map(What::Title)),
            Act::Unlink => self.mark(|what| matches!(what, What::Link(_)), None),
            Act::LinkPage => self.panel = Panel::Overview { first: 0, starred: false, link: true },
            Act::LinkTo(page) => {
                let target = Target::Page(self.book.pages[page.min(self.book.pages.len() - 1)].id);
                self.mark(|what| matches!(what, What::Link(_)), Some(What::Link(target)));
            }
            Act::LinkFile => {
                self.act(Act::Show(Sheet::Files));
                self.mode = Mode::Link;
            }
            Act::Layer(layer) => {
                // Not undone: which layer is written on is not a change to the page. It shows.
                let page = &mut self.book.pages[self.book.page];
                (page.layer, page.layers[layer].hidden) = (layer, false);
                self.release();
                self.wrote();
            }
            Act::Hide(layer) => {
                // The layer that is written on stays in sight.
                if layer != self.book.open().layer {
                    let hidden = &mut self.book.edit(false).layers[layer].hidden;
                    *hidden = !*hidden;
                    self.wrote();
                }
            }
            Act::Raise(layer, up) => {
                if self.book.move_layer(layer, up) {
                    self.release();
                    self.wrote();
                }
            }
            Act::Drop(layer) if self.book.open().layers.len() > 1 => {
                let name = self.book.open().layers[layer].name.clone();
                self.sure(format!("Delete the layer “{name}”?"), &format!("What is written on it goes with it. {undo}"), act);
            }
            Act::Drop(_) => {}
            Act::AddLayer => {
                if self.book.add_layer() {
                    self.release();
                    self.wrote();
                }
            }
            Act::Small => self.small = !self.small,
            Act::Bare => {
                let bare = &mut self.book.edit(false).bare;
                *bare = !*bare;
                self.wrote();
            }
            Act::Template(name, all) => {
                self.book.set_template(&name, all);
                self.wrote();
            }
            Act::Overview(starred) => {
                // The screen of small pictures that has the open page.
                let (across, down, ..) = self.grid();
                let screen = (across * down) as usize;
                let first = self.listed(starred).iter().position(|&page| page == self.book.page).unwrap_or(0) / screen * screen;
                (self.panel, self.marked) = (Panel::Overview { first, starred, link: false }, None);
                self.release();
            }
            Act::Insert(after) => {
                self.book.insert(self.book.page + after as usize);
                self.release();
                self.wrote();
            }
            Act::DeletePage => {
                // The last page of a notebook stays.
                let pages = self.chosen().len().min(self.book.pages.len() - 1);
                let title = if self.marked.is_some() && pages != 1 { format!("Delete {pages} pages?") } else { format!("Delete page {}?", self.chosen().first().map_or(0, |page| page + 1)) };
                if pages > 0 {
                    self.panel = if let Panel::Overview { .. } = self.panel { self.panel.clone() } else { Panel::None };
                    self.sure(title, &undo.replacen("It", if pages > 1 { "They" } else { "It" }, 1), act);
                }
            }
            Act::CopyPage => {
                self.page_clip = self.chosen().iter().map(|&page| self.book.pages[page].clone()).collect();
                let count = self.page_clip.len();
                self.said = if count == 1 { "Copied 1 page.".into() } else { format!("Copied {count} pages.") };
            }
            Act::PastePage => {
                // After the open page, in their order. Paper under one only in the notebook it came from.
                for page in self.page_clip.clone() {
                    let paper = page.paper.filter(|_| self.book.pages.iter().any(|other| other.id == page.id));
                    self.book.put(self.book.page + 1, &Page { paper, ..page });
                }
                if !self.page_clip.is_empty() {
                    self.wrote();
                }
            }
            Act::Shift(later) => {
                // Each of them one place on, the one nearest to where they go first; one that
                // is at the end, or behind one that is, stays.
                let (open, mut chosen) = (self.book.open().id, self.chosen());
                if later {
                    chosen.reverse();
                }
                let mut stuck = if later { self.book.pages.len() } else { usize::MAX };
                let mut moved = false;
                for from in chosen {
                    let to = if later { from + 1 } else { from.wrapping_sub(1) };
                    if to != stuck && self.book.shift(from, to) {
                        moved = true;
                    } else {
                        stuck = from;
                    }
                }
                if moved {
                    // While pages are marked the open one stays the open one.
                    if self.marked.is_some() {
                        self.book.page = self.book.find(open).unwrap_or(0);
                    }
                    self.wrote();
                }
            }
            Act::Select(on) => self.marked = on.then(Vec::new),
            Act::Mark(page) => {
                let id = self.book.pages[page.min(self.book.pages.len() - 1)].id;
                if let Some(marked) = &mut self.marked {
                    match marked.iter().position(|&known| known == id) {
                        Some(at) => drop(marked.remove(at)),
                        None => marked.push(id),
                    }
                }
            }
            Act::Go(page) => {
                (self.book.page, self.panel, self.marked) = (page.min(self.book.pages.len() - 1), Panel::None, None);
                self.release();
            }
            Act::Return => {
                if let Some((file, id)) = self.trail.pop() {
                    if file == self.file || self.open(file.clone()).is_ok() {
                        self.book.page = self.book.find(id).unwrap_or(0);
                    }
                    if self.asks() {
                        // Its password first: the way back is still to go.
                        self.trail.push((file, id));
                    } else {
                        self.panel = Panel::None;
                        self.release();
                    }
                }
            }
            // A locked folder tells nothing of what is in it.
            Act::Folder(folder) if lock::locked(&folder) => self.said = lock::shut(&stem(&folder)),
            Act::Folder(folder) => {
                (self.folder, self.picked) = (folder, None);
                self.panel = Panel::Sheet(Sheet::Files, 0);
            }
            Act::File(path) => match self.mode {
                Mode::Open => match self.open(path) {
                    Ok(()) => self.panel = Panel::None,
                    Err(why) => self.said = why,
                },
                Mode::Link => {
                    self.mode = Mode::Open;
                    self.mark(|what| matches!(what, What::Link(_)), Some(What::Link(Target::File(path.to_string_lossy().into_owned()))));
                }
            },
            Act::Read(ask) => self.hear(ask),
            Act::Ask(ask) => {
                // Until the words are typed, the pages changed since the last time are read.
                if ask == Ask::Search && self.reads {
                    (self.job, self.looking) = (Some(Job::Words), true);
                }
                // What is there already, or a name that is free, to begin with.
                let preset = match &ask {
                    Ask::Book => stem(&free(&self.folder, "Notebook", ".notes")),
                    Ask::Folder => free(&self.folder, "Folder", "").file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    Ask::Rename(path) => stem(path),
                    Ask::Layer(layer) => self.book.open().layers[*layer].name.clone(),
                    Ask::Text(Some(text)) => self.text(*text).map_or(String::new(), |(_, text, _)| text),
                    _ => String::new(),
                };
                self.field = if ask == Ask::Page { Field::numbers("") } else { Field::new() };
                self.field.limit = if matches!(ask, Ask::Text(_) | Ask::Convert) { 2000 } else { 200 };
                self.field.set(&preset);
                (self.keyboard, self.picked, self.panel) = (Keyboard::new(), None, Panel::Type(ask));
                self.keyboard.suit(&self.field);
            }
            Act::Done => {
                if let Panel::Type(ask) = self.panel.clone() {
                    self.typed(ask);
                }
            }
            Act::Place(text) => self.panel = Panel::Place(Some(text)),
            Act::TextSize(text, larger) => {
                if let Some((scale, words, at)) = self.text(text) {
                    self.write(Some(text), &words, (scale + if larger { 1 } else { -1 }).clamp(1, 6), at);
                }
            }
            Act::TextGone(text) => {
                self.write(Some(text), "", 1, (0, 0));
                self.panel = Panel::None;
            }
            Act::Keywords => {
                self.search(None);
                self.panel = Panel::Sheet(Sheet::Found, 0);
            }
            Act::Open(path, page) => {
                let from = (self.file.clone(), self.book.open().id);
                match self.open(path) {
                    Ok(()) => {
                        self.trail.push(from);
                        (self.book.page, self.panel) = (page.min(self.book.pages.len() - 1), Panel::None);
                    }
                    Err(e) => self.said = e,
                }
            }
            // Under another name, in another place or as a copy it would be an open one.
            Act::More(path) if lock::guards(&path) => self.said = lock::kept(&stem(&path)),
            Act::More(path) => self.picked = Some(path),
            Act::CopyFile(path) => {
                let to = free(&self.folder, &format!("{} copy", stem(&path)), &path.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy())));
                let copied = both(&path).iter().try_for_each(|file| fs::copy(file, to.with_extension(file.extension().unwrap_or_default())).map(drop));
                self.said = copied.err().map_or(String::new(), |e| failed("It could not be copied. The storage may be full.", e));
                self.picked = None;
            }
            Act::Hold(path) => (self.held, self.picked) = (path, None),
            Act::Here => {
                if let Some(held) = self.held.take() {
                    let to = self.folder.join(held.file_name().unwrap_or_default());
                    // Not onto another notebook of that name.
                    let moved = match taken(&to) {
                        true if to == held => Ok(()),
                        true => Err(format!("“{}” is there already in this folder.", stem(&held))),
                        false => both(&held).iter().try_for_each(|file| fs::rename(file, to.with_extension(file.extension().unwrap_or_default()))).map_err(|e| failed("It could not be moved.", e)),
                    };
                    self.said = moved.err().unwrap_or_default();
                }
            }
            Act::Remove(ref path) => {
                let (name, folder) = (stem(path), path.is_dir());
                let title = if folder { "Delete this folder?" } else { "Delete this notebook?" };
                let text = if folder { format!("“{name}” will be removed from this tablet. Only an empty folder can be deleted.") } else { format!("“{name}” and all its pages will be removed from this tablet.") };
                self.picked = None;
                self.sure(title.into(), &text, act);
            }
            Act::Yes => match self.asking.take() {
                Some((.., Act::Drop(layer))) => {
                    if self.book.drop_layer(layer) {
                        self.release();
                        self.wrote();
                    }
                }
                Some((.., Act::DeletePage)) => {
                    // From the last one, so that the places of the others hold.
                    let deleted = self.chosen().iter().rev().filter(|&&page| self.book.delete(page)).count();
                    if deleted > 0 {
                        self.marked = self.marked.take().map(|_| Vec::new());
                        self.release();
                        self.wrote();
                    }
                }
                Some((.., Act::Remove(path))) => {
                    let gone = if path.is_dir() { fs::remove_dir(&path) } else { both(&path).iter().chain(&olds(&path)).try_for_each(|file| fs::remove_file(file)) };
                    let why = if path.is_dir() { "The folder is not empty. Delete what is in it first." } else { "The notebook could not be deleted." };
                    self.said = gone.err().map_or(String::new(), |e| failed(why, e));
                }
                _ => {}
            },
            Act::Export(out) => {
                self.said = self.export(out).unwrap_or_else(|e| failed("It could not be saved. The storage may be full.", e));
                self.panel = Panel::None;
            }
            Act::Turn => (self.turn_asked, self.panel) = (true, Panel::None),
            Act::Settings => (self.settings_asked, self.panel) = (true, Panel::None),
            Act::Plan(digest) => self.excerpt(digest),
        }
        if pens {
            self.remember();
        }
        if let (Some(again), true) = (again, self.asks()) {
            self.after = Some(again);
        }
    }

    /// A swipe along a side strip that was chosen to do this, as if the button had been pressed.
    /// Not in the middle of a line, and not over a list or a question, where no such button is;
    /// the menu's swipe also shuts it.
    pub fn strip(&mut self, does: Does) {
        let (page, menu) = (matches!(self.panel, Panel::None), matches!(self.panel, Panel::Sheet(Sheet::Menu, _)));
        let button = match does {
            Does::Undo if page => Button::Undo,
            Does::Redo if page => Button::Redo,
            Does::Next if page => Button::On,
            Does::Previous if page => Button::Back,
            Does::Menu if page || menu => Button::Menu,
            _ => return,
        };
        if !self.writing() && self.asking.is_none() {
            self.act(Act::Bar(button));
        }
    }

    /// A touch on the bar of tools.
    fn press(&mut self, button: Button) {
        let before = core::mem::replace(&mut self.panel, Panel::None);
        let sheet = match &before {
            Panel::Sheet(sheet, _) => Some(sheet.clone()),
            _ => None,
        };
        match button {
            Button::Close => self.leave(),
            Button::Tool(tool) => {
                let settings = match tool {
                    Tool::Pen(_) => Sheet::Pen,
                    Tool::Eraser => Sheet::Eraser,
                    Tool::Lasso => Sheet::Lasso,
                };
                // A second tap on the tool that is picked shows how it is set, a third puts
                // that away.
                if self.tool == tool && sheet != Some(settings.clone()) {
                    self.panel = Panel::Sheet(settings, 0);
                }
                if self.tool != tool {
                    self.release();
                }
                self.tool = tool;
            }
            Button::Menu if sheet != Some(Sheet::Menu) => self.panel = Panel::Sheet(Sheet::Menu, 0),
            Button::Menu => {}
            Button::Number => self.act(Act::Overview(false)),
            Button::Undo | Button::Redo | Button::Back | Button::On => {
                let changed = match button {
                    Button::Undo => self.book.undo(),
                    Button::Redo => self.book.redo(),
                    Button::Back => self.book.turn(-1),
                    _ => self.book.turn(1),
                };
                if changed {
                    self.release();
                    self.save();
                }
            }
        }
    }

    /// The line that is typed into looks different now: draws it anew, and only it. `drawn` is
    /// what the screen is to show of that and of what else was drawn just now.
    fn retyped(&mut self, drawn: ui::Rect) {
        let line = self.typing().0;
        let mut c = ui::Canvas::new(&mut self.canvas.pixels, self.canvas.width, self.canvas.height);
        // (On white, as when everything is drawn: the round corners take up what is under them.)
        c.fill(line, WHITE);
        self.field.draw(&mut c, line, true);
        self.damaged((drawn.x, drawn.y, drawn.x + drawn.w, drawn.y + drawn.h));
    }

    /// A key of a real keyboard: types into the line that is open, else turns the pages or the
    /// lists; Esc puts away what lies over the page, then what is selected, then the notebook.
    /// Nothing in the middle of a line of the pen.
    pub fn key(&mut self, key: Key) {
        if self.writing() || !self.fits() {
            return;
        }
        self.fresh();
        // What was said last goes, as with a touch.
        if !self.said.is_empty() {
            self.said.clear();
            self.changed();
        }
        let on = match key {
            Key::PageDown | Key::Right | Key::Down => Some(true),
            Key::PageUp | Key::Left | Key::Up => Some(false),
            _ => None,
        };
        match (self.panel.clone(), key, on) {
            _ if self.asking.is_some() => {
                if key == Key::Escape {
                    self.act(Act::Close);
                }
            }
            (Panel::None, Key::Escape, _) if self.selection.is_some() => {
                self.release();
                self.changed();
            }
            (Panel::None, Key::Escape, _) => self.act(Act::Bar(Button::Close)),
            (_, Key::Escape, _) => self.act(Act::Close),
            (Panel::Type(ask), Key::Enter, _) => {
                self.typed(ask);
                self.changed();
            }
            (Panel::Type(_), key, _) => {
                if self.field.key(key) {
                    self.retyped(self.typing().0);
                }
            }
            (Panel::None, _, Some(on)) => self.act(Act::Bar(if on { Button::On } else { Button::Back })),
            // Only where the list has a next or an earlier part to touch.
            (_, _, Some(on)) if self.spots.iter().any(|spot| spot.act == Act::Scroll(on)) => self.act(Act::Scroll(on)),
            _ => {}
        }
    }

    /// A tap of the pen or a finger on what lies over the page; false if there is nothing there.
    fn tap(&mut self, at: Point) -> bool {
        // For a moment after a turn the picture is not what is seen.
        if !self.fits() {
            return true;
        }
        self.fresh();
        // The last one drawn there: what lies on top.
        let touched = self.spots.iter().rev().find(|spot| spot.rect.contains(at)).map(|spot| spot.act.clone());
        // What was said last goes with the next touch, wherever that is.
        if !self.said.is_empty() {
            self.said.clear();
            self.changed();
        }
        if let Some(act) = touched {
            if act != Act::None {
                self.act(act);
            }
            return true;
        }
        // Beside a question or a small menu: puts it away.
        if self.asking.take().is_some() || self.picked.take().is_some() {
            self.changed();
            return true;
        }
        match self.panel.clone() {
            // The page; or the bar, between its buttons.
            Panel::None => return !self.area().contains(at),
            // A screen of its own has nothing beside it.
            Panel::Sheet(Sheet::Files | Sheet::Titles | Sheet::Found, _) | Panel::Overview { .. } => return true,
            // Beside a sheet: puts it away.
            Panel::Sheet(..) => self.panel = Panel::None,
            Panel::Type(ask) => {
                // A key changes the line, or the keys: only that part of the picture is drawn anew.
                let (line, keys) = self.typing();
                let key = self.keyboard.touch(keys, at);
                let mut c = ui::Canvas::new(&mut self.canvas.pixels, self.canvas.width, self.canvas.height);
                let drawn = match key {
                    Some(Key::Enter) => {
                        self.typed(ask);
                        return true;
                    }
                    Some(Key::Layout) => {
                        self.keyboard.draw(&mut c, keys);
                        keys
                    }
                    Some(key) if self.field.key(key) => line,
                    None if self.field.touch(line, at) => line,
                    _ => return true,
                };
                self.retyped(drawn);
                return true;
            }
            // (Not under the bar that says so.)
            Panel::Place(_) if at.1 < BAR => return true,
            Panel::Place(text) => {
                let words = text.and_then(|text| self.text(text)).map_or((2, self.field.text().to_string()), |(scale, words, _)| (scale, words));
                self.write(text, &words.1, words.0, turn(at, self.window(), self.turns + 3));
                self.panel = Panel::None;
            }
        }
        self.changed();
        true
    }

    /// The pen has come to the screen, or has left it.
    pub fn pen_near(&mut self, near: bool) {
        (self.near, self.seen) = (near, self.now);
    }

    /// The pen is at this place of the window, which is this place of the page.
    pub fn pen_move(&mut self, tip: Point, pen: Point) {
        (self.tip, self.pen, self.seen) = (tip, pen, self.now);
        let (at, view) = (pen, self.view());
        if let Some((_, _, to)) = &mut self.drag {
            // The frame follows when the next picture is drawn, not at every report.
            *to = at;
            self.stale = true;
        }
        if let Some((last, joined)) = self.erasing {
            // Whole strokes go wherever the eraser passed, also between two of its reports.
            let steps = (at.0 - last.0).abs().max((at.1 - last.1).abs()) / self.reach + 1;
            let passed = |i: i32| (last.0 + (at.0 - last.0) * i / steps, last.1 + (at.1 - last.1) * i / steps);
            let hit = match self.rubber {
                Rubber::Part => self.book.rub(last, at, self.reach, joined),
                _ => (1..=steps).fold(false, |hit, i| self.book.erase(passed(i), self.reach, joined || hit) || hit),
            };
            self.erasing = Some((at, joined || hit));
            if hit {
                self.changed();
            }
        }
        let area = self.area();
        if let Some((around, _)) = &mut self.around {
            let from = *around.last().unwrap_or(&at);
            around.push(at);
            let (from, to) = (view.map(from), view.map(at));
            self.canvas.line(&[from, to], 1, BLACK);
            self.damaged((from.0.min(to.0), from.1.min(to.1), from.0.max(to.0) + 1, from.1.max(to.1) + 1));
        }
        let Some(mut stroke) = self.stroke.take() else { return };
        if stroke.points.last() != Some(&at) {
            // How wide the line is here: by how hard the pen is pressed, or by which way it goes.
            let nib = self.nib().unwrap_or(self.nibs[0]);
            match nib.pen {
                Pen::Ink => stroke.widths.push(odd(nib.width as f32 * (0.4 + 1.2 * self.pressure as f32 / 65535.0))),
                // Thin along the cut of the nib, which points up and to the right.
                Pen::Nib => stroke.widths.push(book::nib(nib.width, &stroke.points, at).or(stroke.widths.last().copied()).unwrap_or(odd(nib.width as f32 * 0.25))),
                _ => {}
            }
            if (at.0 - self.rest.0 .0).abs().max((at.1 - self.rest.0 .1).abs()) > 8 {
                self.rest = (at, self.now);
            }
            stroke.points.push(at);
            // Into the picture, but not over the buttons: like the driver's ink.
            let last = stroke.points.len() - 1;
            let whole = self.canvas.clip;
            self.canvas.clip = (area.x.max(whole.0), area.y.max(whole.1), (area.x + area.w).min(whole.2), (area.y + area.h).min(whole.3));
            draw_stroke(&mut self.canvas, &stroke, view, last);
            self.canvas.clip = whole;
            let (from, to, reach) = (view.map(stroke.points[last.saturating_sub(1)]), view.map(at), stroke.width_at(last));
            self.damaged((from.0.min(to.0) - reach, from.1.min(to.1) - reach, from.0.max(to.0) + reach + 1, from.1.max(to.1) + reach + 1));
        }
        self.stroke = Some(stroke);
    }

    pub fn pen_pressure(&mut self, pressure: u32) {
        self.pressure = pressure;
    }

    /// Two fingers lie still on the screen, a little apart, and came down together: the pen is
    /// a lasso while they do.
    fn pinned(&self) -> bool {
        let [a, b] = &self.touches[..] else { return false };
        // 18 to 55 mm, as far as two fingers of one hand are from each other.
        let apart = (a.at.0 - b.at.0).abs().max((a.at.1 - b.at.1).abs());
        let still = |touch: &Touch| (touch.at.0 - touch.from.0).abs().max((touch.at.1 - touch.from.1).abs()) < TAP;
        a.pair && b.pair && (200..700).contains(&apart) && still(a) && still(b)
    }

    /// The tip of the pen (or its other end, to rub out) has come down.
    pub fn pen_down(&mut self, rear: bool) {
        self.seen = self.now;
        if self.tap(self.tip) {
            return;
        }
        let at = self.pen;
        // While the lasso holds something, any pen moves it or lets go of it.
        let tool = if rear { Tool::Eraser } else if self.pinned() || self.selection.is_some() { Tool::Lasso } else { self.tool };
        match tool {
            Tool::Pen(slot) => {
                let nib = self.nibs[slot];
                let width = if nib.pen == Pen::Marker { 3 * nib.width } else { nib.width };
                self.stroke = Some(Stroke { pen: nib.pen, width, grey: nib.grey, ..Stroke::default() });
                self.rest = (at, self.now);
            }
            Tool::Eraser => {
                self.take();
                self.erasing = Some((at, false));
                if self.rubber == Rubber::Circle {
                    self.around = Some((Vec::new(), true));
                }
            }
            Tool::Lasso => {
                self.take();
                // By a handle of the frame, by the frame, or a new line around something else.
                let grip = self.selection.as_ref().and_then(|selection| {
                    let (left, top, right, bottom) = selection.frame;
                    let near = |to: Point| (at.0 - to.0).abs().max((at.1 - to.1).abs()) <= GRIP;
                    let (corner, knob) = self.grips(selection.frame);
                    let inside = (left..right).contains(&at.0) && (top..bottom).contains(&at.1);
                    if near(corner) { Some(Grip::Resize) } else if near(knob) { Some(Grip::Rotate) } else { inside.then_some(Grip::Move) }
                });
                match grip {
                    Some(grip) => self.drag = Some((grip, at, at)),
                    None => {
                        if self.selection.take().is_some() {
                            self.changed();
                        }
                        self.around = Some((Vec::new(), false));
                    }
                }
            }
        }
        self.pen_move(self.tip, self.pen);
    }

    pub fn pen_up(&mut self) {
        // Also after a touch of the buttons: the pen may have strayed onto the page from there.
        self.settle = 2;
        self.seen = self.now;
        if let Some(mut stroke) = self.stroke.take() {
            let (first, last) = (stroke.points[0], stroke.points[stroke.points.len() - 1]);
            let (dx, dy) = ((last.0 - first.0).abs(), (last.1 - first.1).abs());
            let small = bounds([&stroke]).is_some_and(|(l, t, r, b)| (r - l).max(b - t) < 2 * TAP);
            if let Some(target) = self.link_at(first).filter(|_| small) {
                // A tap on a link, not a dot.
                self.follow(&target);
                return self.changed();
            }
            // The page as it would be without what follows needs drawing anew.
            let mut redraw = stroke.pen == Pen::Marker || self.book.open().layers.len() > 1 || !self.book.open().marks.is_empty();
            if self.now - self.rest.1 >= HOLD && dx.max(dy) > 30 {
                // Rested at the end: a straight line, level or upright if it nearly is (3
                // degrees: a twentieth).
                let end = if dy * 20 < dx { (last.0, first.1) } else if dx * 20 < dy { (first.0, last.1) } else { last };
                (stroke.points, stroke.widths, redraw) = (vec![first, end], Vec::new(), true);
            } else if stroke.pen != Pen::Marker && book::is_star(&stroke.points) {
                // A star: a tidy one in its place, which the list of stars knows.
                let (l, t, r, b) = bounds([&stroke]).unwrap_or_default();
                let point = |i: usize| {
                    let angle = (i as f32 * 144.0 - 90.0).to_radians();
                    ((l + r) / 2 + ((r - l) as f32 / 2.0 * angle.cos()) as i32, (t + b) / 2 + ((b - t) as f32 / 2.0 * angle.sin()) as i32)
                };
                (stroke.points, stroke.widths, stroke.star, redraw) = ((0..6).map(point).collect(), Vec::new(), true, true);
            }
            self.book.draw(stroke);
            self.save();
            if redraw {
                self.changed();
            }
        }
        if let Some((_, hit)) = self.erasing.take() {
            if hit {
                self.save();
            }
        }
        if let Some((around, rubbing)) = self.around.take() {
            // The eraser's line has to come back to where it began, or it was a swipe.
            let (first, last) = (around[0], around[around.len() - 1]);
            let closed = !rubbing || bounds([&Stroke { points: around.clone(), ..Stroke::default() }]).is_some_and(|(l, t, r, b)| 3 * (first.0 - last.0).abs().max((first.1 - last.1).abs()) < (r - l).max(b - t));
            let which = if around.len() > 2 && closed { self.book.inside(&around) } else { Vec::new() };
            let strokes = self.book.open().strokes();
            let frame = bounds(which.iter().map(|&i| &*strokes[i]));
            match (frame, rubbing) {
                (Some(_), true) => {
                    self.book.remove(&which, false);
                    self.save();
                }
                (Some(frame), false) => self.selection = Some(Selection { which, frame }),
                // The lasso on typed text: what can be done with it.
                (None, false) => {
                    let on = |mark: &Mark| matches!(mark.what, What::Text(..)) && (mark.area.0..mark.area.2).contains(&first.0) && (mark.area.1..mark.area.3).contains(&first.1);
                    if let Some(text) = self.book.open().marks.iter().position(on) {
                        self.panel = Panel::Sheet(Sheet::Text(text), 0);
                    }
                }
                (None, true) => {}
            }
            self.changed();
        }
        if self.drag.is_some() {
            let (map, scale) = self.dragged();
            self.reshape(&map, scale);
            self.drag = None;
        }
    }

    /// A finger has come down.
    pub fn touch_down(&mut self, id: i32, at: Point) {
        // With the pen at the screen it is the hand that holds it.
        let palm = self.near || self.now.saturating_sub(self.seen) < 500 && self.seen > 0;
        // One finger at a time means something; typing goes faster than that.
        let used = !palm && (self.touches.is_empty() || matches!(self.panel, Panel::Type(_))) && self.tap(at);
        let pair = match &mut self.touches[..] {
            [first] if !palm && !first.palm && self.now - first.since < 200 => core::mem::replace(&mut first.pair, true) || true,
            _ => false,
        };
        self.touches.push(Touch { id, from: at, at, since: self.now, palm: palm || used, pair });
        // No ink from the driver while two fingers make the pen a lasso.
        self.ink_due |= pair;
    }

    pub fn touch_move(&mut self, id: i32, at: Point) {
        self.touches.iter_mut().filter(|touch| touch.id == id).for_each(|touch| touch.at = at);
    }

    /// A finger was lifted: a swipe across the page turns it, a tap follows a link, two taps
    /// of two fingers put the row of buttons away or bring it back.
    pub fn touch_up(&mut self, id: i32) {
        let Some(place) = self.touches.iter().position(|touch| touch.id == id) else { return };
        let touch = self.touches.remove(place);
        let (dx, dy) = (touch.at.0 - touch.from.0, touch.at.1 - touch.from.1);
        let quick = self.now - touch.since < 400 && dx.abs().max(dy.abs()) < TAP;
        if touch.palm || self.near || self.panel != Panel::None || !self.fits() {
            return;
        }
        if touch.pair {
            // Both are up again after a moment: a tap of two fingers, and the second such tap.
            self.ink_due = true;
            if self.touches.is_empty() && quick && self.now - core::mem::replace(&mut self.tapped, self.now) < 600 {
                (self.bare, self.tapped) = (!self.bare, 0);
                self.changed();
            }
            return;
        }
        match &self.touches[..] {
            [] if quick => {
                if let Some(target) = self.link_at(turn(touch.at, self.window(), self.turns + 3)) {
                    self.follow(&target);
                }
            }
            [] if dx.abs() >= SWIPE && dx.abs() > 2 * dy.abs() => {
                if self.book.turn(if dx < 0 { 1 } else { -1 }) {
                    self.release();
                    self.save();
                    self.changed();
                }
            }
            _ => {}
        }
    }
}

