// SPDX-License-Identifier: Apache-2.0
//! The Nomad's document reader: a PDF or an EPUB, a page to a screen. The page fills the
//! screen and nothing else is on it. A touch at the right third (or a swipe to the left)
//! turns on, at the left third (or a swipe to the right) turns back, in the middle brings
//! the bar (close, the title, contents, bookmark, how pages look) and the foot (the page's number,
//! which can be touched to type another); a touch on the page takes them away again.
//!
//!     reader PATH                         opens that `.pdf` or `.epub`
//!     reader PATH PART ITEM               the same, at a place that the planner has from here
//!                                         (`Reader::excerpt`); reading stays where it was until
//!                                         a page is turned
//!     reader thumb FILE OUT WIDTH HEIGHT  writes FILE's first page (an EPUB's cover, if it has
//!                                         one) to OUT as a PPM picture no larger than that
//!     reader sync login --stdin | logout  the account of KOReader's progress sync (`sync`): three
//!                                         lines, the server (or none), the name and the password
//!
//! PDF pages are drawn by the `hayro` crates (`pdf`); an EPUB is taken apart (`epub`) and set
//! in the tablet's typeface by `layout`, whatever its own style sheets say, in the size and with
//! the margins chosen (`style`). Where reading stopped, the bookmarks and that look are kept for
//! each document (`store`) in `$NOMAD_STATE/reader/`, or `/cache/mainline/settings/reader/` if
//! that is not set; and with an account the place is kept in step with KOReader on other devices
//! (`sync`, `pointer`). Which document was opened is kept beside that folder (`ui::last`): the
//! tablet's next start opens it again.
//!
//! shortcut: no writing on pages with the pen, add it when `notes` can lend its strokes.
//! shortcut: no search for text, it needs the words of PDF pages and a results list.
//! What is marked on a page (the bar's quotes) goes to the planner as a digest (`ui::plan`):
//! words, or a part of the page as a picture where there are none.
//!
//! shortcut: what is marked is on one screen; no copying, no looking up of words.
//! shortcut: English only; no links inside a document; no zooming into a PDF page.

mod epub;
mod layout;
mod pdf;
mod picture;
mod pointer;
mod store;
mod style;
mod sync;

use picture::Grey;
use std::{collections::HashMap, fs, path::{Path, PathBuf}, time::{Duration, Instant, SystemTime}};
use store::{Kept, Place};
use style::{Kind, Set, Style, KINDS};
use sync::{Account, Elsewhere, Progress, Sync};
use ui::{kit, plan::{Excerpt, What}, strips::Does, Align, App, Canvas, Field, Key, Keyboard, Pen, Rect, Swipe, BLACK, BODY, SMALL, TITLE, WHITE};

/// The keyboard's height, and the foot line's.
const KEYS: i32 = 620;
const FOOT: i32 = 124;
/// A place is sent when it was not left for so long, or at once if the server was not heard for `STALE`:
/// the tablet may have slept, and another device been read on.
const REST: Duration = Duration::from_secs(30);
const STALE: Duration = Duration::from_secs(600);
/// How long it takes until a question that came up by itself is on the panel and was noticed.
const UNSEEN: Duration = Duration::from_millis(700);
/// The screen a thumbnail of an EPUB's first page of text is set for.
const UPRIGHT: (i32, i32) = (1404, 1872);

/// A line of a contents list: its title, how deep under others it stands, where it leads.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub title: String,
    pub depth: usize,
    pub place: Place,
}

enum Doc {
    Pdf(pdf::Pdf),
    Epub(Box<epub::Book>),
    /// It could not be read.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Screen {
    /// The page alone; with `Bar`, the bar and the foot over it; with `Look`, the bar and what can
    /// be set of how pages look.
    Page,
    Bar,
    Look,
    /// The page alone with a small panel in the middle, so that the white around the text shows.
    Margins,
    /// The contents (or, with `marks`, the bookmarks), from row `from` on.
    List { marks: bool, from: usize },
    /// Typing a page's number.
    Goto,
    /// Marking what is to become a digest, and what is marked.
    Digest(Option<Chosen>),
    /// Another device was read on (`Reader::there`): go there or stay?
    There,
}

/// What is marked on the page.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Chosen {
    /// From one of `Reader::words` to another.
    Words(usize, usize),
    Area(Rect),
}

/// What a touch asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Close,
    /// Back to the page alone.
    Page,
    Open(Screen),
    Mark,
    /// The pages are to look like this.
    Look(Style),
    Turn(bool),
    /// To this page (from 0).
    Go(usize),
    /// To the page typed.
    Typed,
    /// Hands what is marked to the planner.
    Keep,
    /// To where another device was, or not.
    There(bool),
    /// Nothing: a touch here must not reach the page below.
    None,
}

/// The third of a screen `width` wide that a touch at `x` is in: back, the bar, on.
fn zone(width: i32, x: i32) -> Act {
    match x * 3 / width.max(1) {
        0 => Act::Turn(false),
        1 => Act::Open(Screen::Bar),
        _ => Act::Turn(true),
    }
}

/// How far down a page that is `high` pixels the screen of `h` begins at step `step` of `steps`.
fn from_top(high: f32, h: f32, step: usize, steps: usize) -> f32 {
    if steps > 1 { ((high - h).max(0.0) * step.min(steps - 1) as f32 / (steps - 1) as f32).floor() } else { 0.0 }
}

/// Whether `file` is a PDF (else it is taken for an EPUB): by its name, else by how it begins.
fn is_pdf(path: &Path, file: &[u8]) -> bool {
    match path.extension().map(|kind| kind.to_string_lossy().to_lowercase()).as_deref() {
        Some("pdf") => true,
        Some("epub") => false,
        _ => file.starts_with(b"%PDF"),
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub struct Reader {
    file: PathBuf,
    /// The folder where places are kept, and what is kept of this document.
    folder: PathBuf,
    kept: Kept,
    doc: Doc,
    title: String,
    contents: Vec<Entry>,
    /// An EPUB's pages as set for this screen and `kept.style`.
    sheets: Vec<layout::Sheet>,
    size: (i32, i32),
    /// The page shown (from 0), and for a PDF page taller than the screen which part of it.
    at: usize,
    step: usize,
    screen: Screen,
    /// PDF pages drawn for this screen, and the one that is being drawn.
    pages: HashMap<usize, Grey>,
    asked: Option<usize>,
    /// The page as it was last drawn without bar and foot, and which one it is: it stays up
    /// while the next one is not ready.
    bare: Option<((usize, usize, Style), Vec<u32>)>,
    /// A book's next page that way (`onward`, else back), drawn before it is asked for.
    ahead: Option<((usize, usize, Style), Vec<u32>)>,
    onward: bool,
    field: Field,
    keyboard: Keyboard,
    /// What answers a touch on the screen as drawn last; the later ones lie on top.
    spots: Vec<(Rect, Act)>,
    /// Where the pen's tip came down and where it is now.
    pen: Option<((i32, i32), (i32, i32))>,
    open: bool,
    /// The document is locked with a password in the Supernote software, and was not read.
    locked: bool,
    /// Where it was opened at from the planner, until a page is turned.
    visit: Option<Place>,
    /// The words on the screen while they are marked: where each stands, and its number (a
    /// book's piece; in a PDF its place in `lines`, the page's words).
    words: Vec<(Rect, usize)>,
    lines: Vec<pdf::Word>,
    /// How the marked part is handed over, and what is said of it until the next touch.
    keep: fn(&Excerpt) -> &'static str,
    said: &'static str,
    /// The sync with KOReader on other devices, if there is an account: when its next step is due, when
    /// the server was last heard, where another device was, what place that is here and since when that is
    /// known, and what makes the last step when the document is closed.
    sync: Option<Sync>,
    due: Option<Instant>,
    contact: Option<SystemTime>,
    there: Option<(Elsewhere, Place, Instant)>,
    leave: fn(&Path, &Progress, &str),
}

impl Reader {
    /// The document at `file`; what is remembered of it lies in `folder`.
    pub fn new(file: &Path, folder: &Path) -> Self {
        let file = fs::canonicalize(file).unwrap_or(file.to_path_buf());
        // What the Supernote software has locked with a password is not read at all.
        // shortcut: no way to type the password here; build it when one can be checked (`ui::lock::CHECK`).
        let locked = ui::lock::locked(&file);
        let opened = if locked { Err("locked with a password".to_string()) } else { fs::read(&file).map_err(|e| e.to_string()) }.and_then(|bytes| {
            Ok(if is_pdf(&file, &bytes) { Doc::Pdf(pdf::open(bytes, &stem(&file))?) } else { Doc::Epub(Box::new(epub::Book::read(bytes, &stem(&file))?)) })
        });
        let mut doc = opened.unwrap_or_else(|problem| {
            eprintln!("reader: {}: {problem}", file.display());
            Doc::None
        });
        let (title, contents) = match &mut doc {
            Doc::Pdf(pdf) => (pdf.title.clone(), std::mem::take(&mut pdf.contents)),
            Doc::Epub(book) => (book.title.clone(), std::mem::take(&mut book.contents)),
            Doc::None => (stem(&file), Vec::new()),
        };
        let kept = store::load(folder, &file);
        let sync = Account::load(folder.parent().unwrap_or(folder)).filter(|_| !matches!(doc, Doc::None)).map(|account| Sync::new(account, file.clone()));
        let due = sync.is_some().then(Instant::now);
        let (mut field, mut keyboard) = (Field::numbers(""), Keyboard::new());
        field.limit = 6;
        keyboard.suit(&field);
        Self { file, folder: folder.to_path_buf(), kept, doc, title, contents, sheets: Vec::new(), size: (0, 0), at: 0, step: 0, screen: Screen::Bar, pages: HashMap::new(), asked: None, bare: None, ahead: None, onward: true, field, keyboard, spots: Vec::new(), pen: None, open: true, locked, visit: None, words: Vec::new(), lines: Vec::new(), keep: Excerpt::keep, said: "", sync, due, contact: None, there: None, leave: sync::leave }
    }

    fn pages(&self) -> usize {
        match &self.doc {
            Doc::Pdf(pdf) => pdf.sizes.len(),
            _ => self.sheets.len(),
        }
    }

    /// The page (from 0) that `place` is on.
    fn page_of(&self, place: Place) -> usize {
        match &self.doc {
            Doc::Pdf(_) => place.0.min(self.pages().saturating_sub(1)),
            _ => layout::find(&self.sheets, place),
        }
    }

    /// Where page `at` begins, as it is remembered.
    fn place_of(&self, at: usize) -> Place {
        match &self.doc {
            Doc::Pdf(_) => (at, 0),
            _ => self.sheets.get(at).map_or((0, 0), |sheet| (sheet.chapter, sheet.first)),
        }
    }

    /// In how many screens page `at` is read (more than one only for a tall PDF page).
    fn steps(&self, at: usize) -> usize {
        match &self.doc {
            Doc::Pdf(pdf) => pdf.sizes.get(at).map_or(1, |&page| pdf::fit(page, self.size).1),
            _ => 1,
        }
    }

    /// Writes down what is kept of the document.
    fn save(&self) {
        if matches!(self.doc, Doc::None) {
            return;
        }
        if let Err(problem) = store::save(&self.folder, &self.file, &self.kept) {
            eprintln!("reader: cannot keep the place: {problem}");
        }
    }

    /// Sets the document for a screen of this size: an EPUB's pages anew, a PDF's drawn pages
    /// forgotten; reading stays where it was.
    fn fit(&mut self, size: (i32, i32)) {
        self.size = size;
        if let Doc::Epub(book) = &self.doc {
            self.sheets = layout::book(&book.chapters, size.0, size.1, &self.kept.style);
        }
        (self.pages, self.asked, self.bare, self.ahead, self.step) = (HashMap::new(), None, None, None, 0);
        self.at = self.page_of(self.visit.unwrap_or(self.kept.place));
        if let (Some((_, down)), Doc::Pdf(pdf)) = (self.visit, &self.doc) {
            // The step of a tall page that shows what is that far down it, in thousandths.
            let steps = self.steps(self.at);
            let high = pdf.sizes[self.at].1 * pdf::fit(pdf.sizes[self.at], size).0;
            self.step = (0..steps - 1).find(|&step| high * down as f32 / 1000.0 < from_top(high, size.1 as f32, step, steps) + size.1 as f32 * 0.75).unwrap_or(steps - 1);
        }
        // What was marked is not where it was.
        if let Screen::Digest(_) = self.screen {
            self.screen = Screen::Page;
        }
    }

    /// The words on the screen, to be marked.
    fn find_words(&mut self) {
        self.lines.clear();
        self.words = match &self.doc {
            Doc::Epub(_) => self.sheets.get(self.at).map(layout::words).unwrap_or_default(),
            Doc::Pdf(pdf) => {
                let (page, (w, h)) = (pdf.sizes[self.at], (self.size.0 as f32, self.size.1 as f32));
                let (scale, steps) = pdf::fit(page, self.size);
                let (left, top) = (((w - page.0 * scale) / 2.0).max(0.0), ((h - page.1 * scale) / 2.0).max(0.0) - from_top(page.1 * scale, h, self.step, steps));
                self.lines = pdf.words(self.at);
                let on = |points: f64| points as f32 * scale;
                let place = |word: &pdf::Word| Rect::new((left + on(word.at.0)) as i32, (top + on(word.at.1)) as i32, on(word.size.0) as i32, on(word.size.1) as i32);
                self.lines.iter().enumerate().map(|(n, word)| (place(word), n)).filter(|(place, _)| place.y >= 0 && place.y < self.size.1).collect()
            }
            Doc::None => Vec::new(),
        };
    }

    /// Where the buttons for marking stand: at the edge of the screen with fewer words below it.
    /// shortcut: a word that is covered all the same can be a drag's end, not its beginning.
    fn panel(&self) -> Rect {
        let under = |y: i32| self.words.iter().filter(|(place, _)| place.y < y + FOOT && place.y + place.h > y).count();
        let low = self.size.1 - FOOT;
        Rect::new(0, if under(low) > under(0) { 0 } else { low }, self.size.0, FOOT)
    }

    /// What a drag marks: from the word it began at to the one nearest to its end; or, if it
    /// did not begin at one, the part of the page between its two ends.
    fn choose(&self, from: (i32, i32), to: (i32, i32)) -> Option<Chosen> {
        // How far a point is from a word: from its line above all.
        let far = |(x, y): (i32, i32), place: &Rect| (place.x - x).max(x - place.x - place.w).max(0) + 8 * (place.y - y).max(y - place.y - place.h).max(0);
        let near = |at| self.words.iter().map(|(place, _)| far(at, place)).enumerate().min_by_key(|&(_, far)| far);
        match near(from) {
            Some((first, far)) if far <= 8 * 40 => near(to).map(|(last, _)| Chosen::Words(first.min(last), first.max(last))),
            _ => {
                let area = Rect::new(from.0.min(to.0), from.1.min(to.1), (from.0 - to.0).abs(), (from.1 - to.1).abs());
                (area.w >= 40 && area.h >= 40).then_some(Chosen::Area(area))
            }
        }
    }

    /// What is marked, as the planner takes it: with the place it is opened at again, which is
    /// a chapter and a piece of it, or a PDF's page and how far down it, in thousandths.
    fn excerpt(&self, chosen: Chosen) -> Excerpt {
        let (what, down) = match chosen {
            Chosen::Words(first, last) => {
                let ((place, from), (_, to)) = (self.words[first], self.words[last]);
                let text = match &self.doc {
                    Doc::Epub(book) => layout::said(&book.chapters[self.sheets[self.at].chapter].blocks, from, to),
                    _ => pdf::said(&self.lines[from..=to]),
                };
                (What::Text(text), if let Doc::Epub(_) = self.doc { from as i32 } else { place.y })
            }
            Chosen::Area(area) => {
                let pixels = self.bare.as_ref().map_or(&[][..], |(_, bare)| bare);
                let row = |y: i32| pixels.iter().skip((y * self.size.0 + area.x) as usize).take(area.w as usize).map(|&pixel| pixel as u8);
                (What::Picture(area.w as usize, area.h as usize, (area.y..area.y + area.h).flat_map(row).collect()), if let Doc::Epub(_) = self.doc { self.place_of(self.at).1 as i32 } else { area.y })
            }
        };
        let place = match &self.doc {
            Doc::Pdf(pdf) => {
                let (page, h) = (pdf.sizes[self.at], self.size.1 as f32);
                let (scale, steps) = pdf::fit(page, self.size);
                let high = page.1 * scale;
                (self.at, ((down as f32 - ((h - high) / 2.0).max(0.0) + from_top(high, h, self.step, steps)) * 1000.0 / high).clamp(0.0, 999.0) as usize)
            }
            _ => (self.sheets.get(self.at).map_or(0, |sheet| sheet.chapter), down as usize),
        };
        Excerpt { digest: true, what, file: self.file.clone(), place: format!("{} {}", place.0, place.1), source: format!("{}, page {}", self.title, self.at + 1), ink: String::new() }
    }

    /// To page `at`: its beginning is where reading is from now on.
    fn go(&mut self, at: usize) {
        self.visit = None;
        (self.at, self.step) = (at.min(self.pages().saturating_sub(1)), 0);
        self.kept.place = self.place_of(self.at);
        self.save();
        self.moved();
    }

    /// Reading is somewhere else now: the server is to know, soon.
    fn moved(&mut self) {
        if self.sync.is_some() {
            let fresh = self.contact.is_some_and(|then| then.elapsed().is_ok_and(|since| since < STALE));
            self.due = Some(Instant::now() + if fresh { REST } else { Duration::ZERO });
        }
    }

    /// Where reading is, as KOReader says it.
    fn here(&mut self) -> Progress {
        let (page, pages, place) = (self.page_of(self.kept.place) + 1, self.pages().max(1), self.kept.place);
        let progress = if let Doc::Epub(book) = &mut self.doc { book.pointer(place).unwrap_or_default() } else { page.to_string() };
        // Four places after the point, as KOReader has them.
        Progress { progress, percentage: (page as f64 / pages as f64 * 1e4).round() / 1e4 }
    }

    /// The place that KOReader means; if it cannot be found, one that is about as far in the document.
    fn place_there(&mut self, there: &Progress) -> Place {
        let found = match &mut self.doc {
            Doc::Epub(book) => book.place(&there.progress),
            _ => there.progress.parse::<f64>().ok().map(|page| ((page as usize).saturating_sub(1), 0)),
        };
        found.unwrap_or_else(|| self.place_of(((there.percentage * self.pages() as f64).round() as usize).clamp(1, self.pages().max(1)) - 1))
    }

    /// Hears what came of the last step of the sync, and makes the next one if it is due. `true` if
    /// there is something to ask the person.
    fn sync(&mut self) -> bool {
        let Some(sync) = &mut self.sync else { return false };
        match sync.heard() {
            Some(Ok(answer)) => {
                self.contact = Some(SystemTime::now());
                if let Some(elsewhere) = answer {
                    let place = self.place_there(&elsewhere.there);
                    if self.page_of(place) != self.page_of(self.kept.place) {
                        self.there = Some((elsewhere, place, Instant::now()));
                        return true;
                    }
                    self.kept.seen = elsewhere.mark;
                    self.save();
                }
            }
            // No network, most often. The next page that is turned tries again.
            Some(Err(problem)) => eprintln!("reader: the place was not synced: {problem}"),
            None if !sync.busy && self.there.is_none() && self.size.0 > 0 && self.due.is_some_and(|due| due <= Instant::now()) => {
                self.due = None;
                let here = self.here();
                if let Some(sync) = &mut self.sync {
                    sync.step(here, self.kept.seen.clone());
                }
            }
            None => {}
        }
        false
    }

    /// One screen on or back.
    fn turn(&mut self, on: bool) {
        self.onward = on;
        match on {
            true if self.step + 1 < self.steps(self.at) => self.step += 1,
            true if self.at + 1 < self.pages() => self.go(self.at + 1),
            false if self.step > 0 => self.step -= 1,
            false if self.at > 0 => {
                self.go(self.at - 1);
                self.step = self.steps(self.at) - 1;
            }
            _ => {}
        }
    }

    /// The bookmarks on the page shown.
    fn marked(&self) -> bool {
        self.kept.marks.iter().any(|&mark| self.page_of(mark) == self.at)
    }

    /// The rows of the contents list or of the bookmarks: the label, the page (from 0), and
    /// whether reading is in that part now.
    fn rows(&self, marks: bool) -> Vec<(String, usize, bool)> {
        let part = |place: Place| self.contents.iter().rposition(|entry| entry.place <= place);
        if !marks {
            let pages: Vec<usize> = self.contents.iter().map(|entry| self.page_of(entry.place)).collect();
            let here = pages.iter().rposition(|&page| page <= self.at);
            return self.contents.iter().zip(&pages).enumerate().map(|(n, (entry, &page))| (format!("{}{}", "    ".repeat(entry.depth), entry.title), page, here == Some(n))).collect();
        }
        let mut marks = self.kept.marks.clone();
        marks.sort();
        marks.iter().map(|&mark| (part(mark).map_or(format!("Page {}", self.page_of(mark) + 1), |n| self.contents[n].title.clone()), self.page_of(mark), false)).collect()
    }

    /// How many rows of a list fit on the screen.
    fn rows_shown(&self) -> usize {
        ((self.size.1 - kit::BAR - 168 - FOOT) / kit::ROW).max(1) as usize
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Close => {
                self.save();
                self.open = false;
            }
            Act::Page => self.screen = Screen::Page,
            Act::Open(Screen::List { marks, .. }) => {
                // The list opens where reading is.
                let here = self.rows(marks).iter().position(|row| row.2).unwrap_or(0);
                self.screen = Screen::List { marks, from: here - here % self.rows_shown() };
            }
            Act::Open(screen) => {
                if let Screen::Digest(_) = screen {
                    self.find_words();
                }
                self.field.clear();
                self.screen = screen;
            }
            Act::Mark => {
                let before = self.kept.marks.len();
                let at = self.at;
                let marks = std::mem::take(&mut self.kept.marks);
                self.kept.marks = marks.into_iter().filter(|&mark| self.page_of(mark) != at).collect();
                if self.kept.marks.len() == before {
                    self.kept.marks.push(self.place_of(at));
                }
                self.save();
            }
            Act::Look(style) => {
                // The place stays what it was: the page's first word is on the page shown
                // after, and going through the sizes and back ends on the same page.
                self.kept.style = style;
                // A PDF's page stays up while it is drawn anew.
                let bare = self.bare.take();
                self.fit(self.size);
                self.bare = bare;
                self.save();
                if let Err(problem) = store::keep(&self.folder, &style) {
                    eprintln!("reader: cannot keep how pages look: {problem}");
                }
            }
            Act::Turn(on) => self.turn(on),
            Act::Go(at) => {
                self.go(at);
                self.screen = Screen::Page;
            }
            Act::Typed => {
                if let Some(page) = self.field.text().parse::<usize>().ok().filter(|page| (1..=self.pages()).contains(page)) {
                    self.act(Act::Go(page - 1));
                }
            }
            Act::Keep => {
                if let Screen::Digest(Some(chosen)) = self.screen {
                    (self.said, self.screen) = ((self.keep)(&self.excerpt(chosen)), Screen::Page);
                }
            }
            Act::There(go) => {
                self.screen = Screen::Page;
                if let Some((elsewhere, place, _)) = self.there.take() {
                    self.kept.seen = elsewhere.mark;
                    match go {
                        true => {
                            self.go(self.page_of(place));
                            // The server has this place already, and to the letter.
                            self.due = None;
                        }
                        false => {
                            self.save();
                            self.moved();
                        }
                    }
                }
            }
            Act::None => {}
        }
    }

    /// One screen on or back, of the pages or of the list that is open.
    fn leaf(&mut self, on: bool) {
        match self.screen {
            Screen::Page | Screen::Bar => self.turn(on),
            Screen::List { marks, from } => {
                let (shown, rows) = (self.rows_shown(), self.rows(marks).len());
                let from = if !on { from.saturating_sub(shown) } else if from + shown < rows { from + shown } else { from };
                self.screen = Screen::List { marks, from };
            }
            _ => {}
        }
    }

    /// A key for the number of the page to go to.
    fn number(&mut self, key: Key) {
        match key {
            Key::Enter => self.act(Act::Typed),
            key => drop(self.field.key(key)),
        }
    }

    /// A finger (or the pen's tip) went from `from` to `to` and left.
    fn touched(&mut self, from: (i32, i32), to: (i32, i32)) {
        let swiped = ui::swipe(from, to);
        self.said = "";
        match (self.screen, swiped) {
            // A finger on its way to turn the page must not answer a question that just came up.
            (Screen::There, _) if self.there.as_ref().is_some_and(|there| there.2.elapsed() < UNSEEN) => {}
            (Screen::Digest(_), _) if !self.panel().contains(from) => self.screen = Screen::Digest(self.choose(from, to)),
            (_, Some(way @ (Swipe::Left | Swipe::Right))) => self.leaf(way == Swipe::Left),
            (_, Some(_)) => {}
            (Screen::Goto, None) if from.1 >= self.size.1 - KEYS => {
                if let Some(key) = self.keyboard.touch(Rect::new(0, self.size.1 - KEYS, self.size.0, KEYS), from) {
                    self.number(key);
                }
            }
            (screen, None) => {
                let hit = self.spots.iter().rev().find(|(place, _)| place.contains(from)).map(|(_, act)| *act);
                match (hit, screen) {
                    (Some(act), _) => self.act(act),
                    (None, Screen::Page) => self.act(zone(self.size.0, from.0)),
                    (None, Screen::Bar | Screen::Look | Screen::Margins) => self.act(Act::Page),
                    _ => {}
                }
            }
        }
    }

    /// What PDF pages are drawn for now.
    fn drawn_for(&self) -> ((i32, i32), bool) {
        (self.size, self.kept.style.on(Set::Smooth))
    }

    /// Asks for the PDF pages that will be wanted next: this one, the next, the one before.
    fn ask(&mut self) {
        let Doc::Pdf(pdf) = &self.doc else { return };
        if self.asked.is_some() || self.size.0 == 0 {
            return;
        }
        let wanted = [Some(self.at), Some(self.at + 1).filter(|&next| next < pdf.sizes.len()), self.at.checked_sub(1)];
        if let Some(page) = wanted.into_iter().flatten().find(|page| !self.pages.contains_key(page)) {
            pdf.ask(page, self.drawn_for());
            self.asked = Some(page);
        }
    }

    /// Takes the PDF pages that are done; `true` if the page that should be shown came.
    fn take(&mut self) -> bool {
        let Doc::Pdf(pdf) = &self.doc else { return false };
        let mut came = false;
        while let Ok((page, look, grey)) = pdf.done.try_recv() {
            self.asked = None;
            if look == self.drawn_for() {
                came |= page == self.at;
                self.pages.insert(page, grey);
            }
        }
        let at = self.at;
        self.pages.retain(|&page, _| page + 1 >= at && page <= at + 1);
        self.ask();
        came
    }

    /// The page alone, into `pixels` (white, the screen's size).
    fn page(&mut self, pixels: &mut [u32]) {
        let key = (self.at, self.step, self.kept.style);
        if self.ahead.as_ref().is_some_and(|(is, _)| *is == key) {
            self.bare = self.ahead.take();
        }
        if let Some((_, bare)) = self.bare.as_ref().filter(|(was, _)| *was == key) {
            return pixels.copy_from_slice(bare);
        }
        if self.drawn(self.at, pixels) {
            self.bare = Some((key, pixels.to_vec()));
        } else if let Some((_, bare)) = &self.bare {
            // Not drawn yet: the page before stays up; nothing was up when the document opens.
            pixels.copy_from_slice(bare);
        } else {
            let (w, h) = self.size;
            Canvas::new(pixels, w, h).label(Rect::new(0, h * 2 / 5, w, 60), "Opening…", BODY, BLACK, Align::Centre);
        }
    }

    /// Draws page `at` into `pixels`; `false` if it is a PDF's that is not there yet.
    fn drawn(&mut self, at: usize, pixels: &mut [u32]) -> bool {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        match &mut self.doc {
            Doc::Pdf(pdf) => {
                let (Some(grey), Some(&page)) = (self.pages.get(&at), pdf.sizes.get(at)) else { return false };
                let from = from_top(grey.h as f32, h as f32, self.step, pdf::fit(page, self.size).1) as usize;
                grey.onto(pixels, w, w.saturating_sub(grey.w) / 2, h.saturating_sub(grey.h) / 2, from);
            }
            Doc::Epub(book) => {
                if let Some(sheet) = self.sheets.get(at) {
                    layout::draw(pixels, w as i32, sheet, self.kept.style.on(Set::Smooth), &mut |name| book.file(name));
                }
            }
            Doc::None => {}
        }
        true
    }

    /// A book's page that is probably wanted next, if it is not drawn yet. (A PDF's are asked for by `ask`.)
    fn next(&self) -> Option<(usize, usize, Style)> {
        let at = if self.onward { self.at + 1 } else { self.at.checked_sub(1)? };
        let key = (at, 0, self.kept.style);
        let shown = matches!(self.screen, Screen::Page | Screen::Bar) && matches!(self.doc, Doc::Epub(_)) && at < self.sheets.len();
        (shown && self.ahead.as_ref().is_none_or(|(is, _)| *is != key)).then_some(key)
    }

    /// Draws the screen as it should be now into `pixels` and notes what answers a touch.
    fn paint(&mut self, pixels: &mut [u32]) {
        let (w, h) = self.size;
        self.spots.clear();
        if matches!(self.doc, Doc::None) {
            let mut canvas = Canvas::new(pixels, w, h);
            let bar = kit::bar(&mut canvas, &self.title, "caret-left", &[]);
            let (icon, words) = if self.locked { ("lock", "Locked. It can only be opened in the Supernote software.") } else { ("file-x", "This document cannot be opened.") };
            kit::empty(&mut canvas, Rect::new(0, kit::BAR, w, h - kit::BAR), icon, words);
            return self.spots.push((bar.left, Act::Close));
        }
        // The question waits until nothing else is being done.
        if self.there.is_some() && matches!(self.screen, Screen::Page | Screen::Bar) {
            self.screen = Screen::There;
        }
        if matches!(self.screen, Screen::Page | Screen::Bar | Screen::Look | Screen::Margins | Screen::Digest(_) | Screen::There) {
            self.page(pixels);
        }
        let pages = self.pages();
        let mut canvas = Canvas::new(pixels, w, h);
        match self.screen {
            Screen::Page if !self.said.is_empty() => drop(kit::notice(&mut canvas, self.said)),
            Screen::Page => {}
            Screen::Margins => self.margins(&mut canvas),
            Screen::There => {
                let Some((elsewhere, place, _)) = &self.there else { return };
                let (page, here) = (self.page_of(*place) + 1, self.page_of(self.kept.place) + 1);
                let device = if elsewhere.device.is_empty() { "Another device" } else { &elsewhere.device };
                let boxes = kit::ask(&mut canvas, &format!("Go to page {page}?"), &format!("{device} is there. This tablet is on page {here}."), &["Stay", "Go there"]);
                self.spots.push((Rect::new(0, 0, w, h), Act::None));
                self.spots.extend(boxes.into_iter().zip([Act::There(false), Act::There(true)]));
            }
            // A heavy line under what is marked: black behind so many words would leave a shadow.
            Screen::Digest(chosen) => {
                match chosen {
                    Some(Chosen::Words(first, last)) => {
                        for n in first..=last {
                            let place = self.words[n].0;
                            // Up to the next word, if that is on the same line.
                            let end = self.words.get(n + 1).filter(|(next, _)| n < last && next.y == place.y && next.x > place.x).map_or(place.x + place.w, |(next, _)| next.x);
                            canvas.fill(Rect::new(place.x, place.y + place.h + place.h / 3, end - place.x, kit::EDGE), BLACK);
                        }
                    }
                    Some(Chosen::Area(area)) => canvas.frame(area, kit::EDGE, BLACK),
                    None => {}
                }
                let foot = self.panel();
                canvas.fill(foot, WHITE);
                canvas.fill(Rect::new(0, if foot.y > 0 { foot.y } else { FOOT - kit::RULE }, w, kit::RULE), BLACK);
                let button = |right: i32, wide: i32| Rect::new(w - kit::MARGIN - right - wide, foot.y + 3, wide, FOOT - 6);
                let (cancel, add) = (button(420 + 28, 260), button(0, 420));
                canvas.label(Rect::new(kit::MARGIN, foot.y, cancel.x - kit::MARGIN - 28, FOOT), "Drag across the words", SMALL, BLACK, Align::Left);
                kit::button(&mut canvas, cancel, "Cancel", kit::Look::Plain);
                kit::button(&mut canvas, add, "Add to digests", if chosen.is_some() { kit::Look::Main } else { kit::Look::Off });
                self.spots.extend([(foot, Act::None), (cancel, Act::Page), (add, if chosen.is_some() { Act::Keep } else { Act::None })]);
            }
            Screen::Bar | Screen::Look => {
                let look = self.screen == Screen::Look;
                let bar = kit::bar(&mut canvas, &self.title, "caret-left", &["list", if self.marked() { "!bookmark-simple" } else { "bookmark-simple" }, "quotes", if look { "!text-aa" } else { "text-aa" }]);
                self.spots.extend([(Rect::new(0, 0, w, kit::BAR), Act::None), (bar.left, Act::Close)]);
                let acts = [Act::Open(Screen::List { marks: false, from: 0 }), Act::Mark, Act::Open(Screen::Digest(None)), Act::Open(if look { Screen::Bar } else { Screen::Look })];
                self.spots.extend(bar.right.into_iter().zip(acts));
                if look {
                    return self.look(&mut canvas);
                }
                let foot = Rect::new(0, h - FOOT, w, FOOT);
                canvas.fill(foot, WHITE);
                canvas.fill(Rect::new(0, foot.y, w, kit::RULE), BLACK);
                let (back, on) = kit::pager(&mut canvas, Rect::new((w - 620) / 2, foot.y + kit::RULE + 10, 620, 100), self.at + 1, pages);
                // The number is framed like a field: it can be touched to type another.
                let number = Rect::new((w - 300) / 2, back.y + 10, 300, 80);
                canvas.ring(number, kit::RADIUS, kit::RULE, BLACK);
                self.spots.extend([(foot, Act::None), (back, Act::Turn(false)), (on, Act::Turn(true)), (number, Act::Open(Screen::Goto))]);
            }
            Screen::List { marks, from } => {
                let bar = kit::bar(&mut canvas, &self.title, "caret-left", &[]);
                let tabs = kit::choice(&mut canvas, Rect::new(kit::MARGIN, kit::BAR + 32, w - 2 * kit::MARGIN, 104), &["Contents", "Bookmarks"], marks as usize, BODY);
                self.spots.extend([(bar.left, Act::Page), (tabs[0], Act::Open(Screen::List { marks: false, from: 0 })), (tabs[1], Act::Open(Screen::List { marks: true, from: 0 }))]);
                let (rows, shown, top) = (self.rows(marks), self.rows_shown(), kit::BAR + 168);
                if rows.is_empty() {
                    let (icon, text) = if marks { ("bookmark-simple", "No bookmarks yet") } else { ("list", "This document has no contents list") };
                    kit::empty(&mut canvas, Rect::new(0, top, w, h - top - FOOT), icon, text);
                }
                for (n, (label, page, here)) in rows.iter().enumerate().skip(from).take(shown) {
                    let place = Rect::new(0, top + (n - from) as i32 * kit::ROW, w, kit::ROW);
                    kit::row(&mut canvas, place, &kit::Row { label, value: &(page + 1).to_string(), chosen: *here, ..kit::Row::default() });
                    self.spots.push((place, Act::Go(*page)));
                }
                if rows.len() > shown {
                    let (back, on) = kit::pager(&mut canvas, Rect::new((w - 500) / 2, h - FOOT + 12, 500, 100), from / shown + 1, rows.len().div_ceil(shown));
                    let to = |from: usize| Act::Open(Screen::List { marks, from });
                    self.spots.extend([(back, to(from.saturating_sub(shown))), (on, to(if from + shown < rows.len() { from + shown } else { from }))]);
                }
            }
            Screen::Goto => {
                let bar = kit::bar(&mut canvas, "Go to page", "caret-left", &[]);
                canvas.text(&format!("A page from 1 to {pages}"), kit::MARGIN, kit::BAR + 56, SMALL, BLACK);
                let line = Rect::new(kit::MARGIN, kit::BAR + 56 + SMALL.line() + 12, w - 2 * kit::MARGIN - 28 - 280, 112);
                self.field.draw(&mut canvas, line, true);
                let button = Rect::new(line.x + line.w + 28, line.y, 280, 112);
                kit::button(&mut canvas, button, "Go", kit::Look::Main);
                self.keyboard.draw(&mut canvas, Rect::new(0, h - KEYS, w, KEYS));
                self.spots.extend([(bar.left, Act::Open(Screen::Bar)), (button, Act::Typed)]);
            }
        }
    }

    /// What can be set of how pages look, over the lower part of the page, which shows at once
    /// what came of it. Of a PDF only its letters' edges can be set. The margins, which this
    /// would hide, have a panel of their own.
    fn look(&mut self, canvas: &mut Canvas) {
        let ((w, h), style, book) = (self.size, self.kept.style, matches!(self.doc, Doc::Epub(_)));
        let (switches, steps): (Vec<&Kind>, Vec<&Kind>) = KINDS.iter().filter(|kind| !kind.is_margin() && (book || kind.set == Set::Smooth)).partition(|kind| kind.is_switch());
        // Lying there is room for two in a row of those with steps too.
        let across = 1 + (w > h) as usize;
        let below = (steps.len() + book as usize).div_ceil(across);
        // Upright the first switch, the columns', needs a whole row for its label.
        let wide = (book && w < h) as usize;
        let top = h - (below + (wide + switches.len() + book as usize).div_ceil(2)) as i32 * kit::ROW;
        let cell = |row: usize, n: usize, of: usize| Rect::new(w * n as i32 / of as i32, top + row as i32 * kit::ROW, w / of as i32, kit::ROW);
        let half = |n: usize| if n < wide { cell(below, 0, 1) } else { cell(below + (n + wide) / 2, (n + wide) % 2, 2) };
        canvas.fill(Rect::new(0, top, w, h - top), WHITE);
        self.spots.push((Rect::new(0, top, w, h - top), Act::None));
        for (n, kind) in steps.iter().enumerate() {
            self.stepped(canvas, cell(n / across, n % across, across), kind);
        }
        for (n, kind) in switches.iter().enumerate() {
            let (place, on) = (half(n), style.on(kind.set));
            kit::row(canvas, place, &kit::Row { label: kind.label, tail: kit::Tail::Switch(on), ..kit::Row::default() });
            self.spots.push((place, Act::Look(style.with(kind.set, !on as i32))));
        }
        if book {
            let margins = cell(steps.len() / across, steps.len() % across, across);
            kit::row(canvas, margins, &kit::Row { label: "Margins", tail: kit::Tail::Go, ..kit::Row::default() });
            self.spots.push((margins, Act::Open(Screen::Margins)));
            let (place, usual) = (half(switches.len()), Style::default());
            kit::row(canvas, place, &kit::Row { label: "Set all to default", off: style == usual, ..kit::Row::default() });
            self.spots.push((place, if style == usual { Act::None } else { Act::Look(usual) }));
        }
        canvas.fill(Rect::new(0, top, w, kit::EDGE), BLACK);
    }

    /// The margins, in a panel that leaves the page's edges free on all sides.
    /// shortcut: lying, with 39 mm or more above and below, the last line can be behind it.
    fn margins(&mut self, canvas: &mut Canvas) {
        let (w, h) = (1080, 3 * kit::ROW);
        let place = Rect::new((self.size.0 - w) / 2, (self.size.1 - h) / 2, w, h);
        kit::panel(canvas, place);
        canvas.label(Rect::new(place.x + kit::MARGIN, place.y, w - 2 * kit::MARGIN, kit::ROW), "Margins", TITLE, BLACK, Align::Left);
        let close = Rect::new(place.x + w - kit::MARGIN - kit::ROW, place.y, kit::ROW, kit::ROW);
        canvas.icon(close, "x", kit::ICON, BLACK);
        self.spots.extend([(place, Act::None), (close, Act::Open(Screen::Look))]);
        for (n, kind) in (1..).zip(KINDS.iter().filter(|kind| kind.is_margin())) {
            self.stepped(canvas, Rect::new(place.x, place.y + n * kit::ROW, w, kit::ROW), kind);
        }
        // The rows' white went over the frame.
        canvas.ring(place, kit::RADIUS + 6, kit::EDGE, BLACK);
    }

    /// A row for what is set in steps: less, the value, more.
    fn stepped(&mut self, canvas: &mut Canvas, place: Rect, kind: &Kind) {
        let style = self.kept.style;
        kit::row(canvas, place, &kit::Row { label: kind.label, ..kit::Row::default() });
        let right = place.x + place.w - kit::MARGIN;
        canvas.label(Rect::new(right - kit::ROW - 150, place.y, 150, kit::ROW), &style.shown(kind.set), SMALL, BLACK, Align::Centre);
        for (sign, up, x) in [("−", false, right - 2 * kit::ROW - 150), ("+", true, right - kit::ROW)] {
            let (button, to) = (Rect::new(x, place.y, kit::ROW, kit::ROW), style.step(kind.set, up));
            canvas.label(button, sign, TITLE, if to.is_some() { BLACK } else { kit::PALE }, Align::Centre);
            self.spots.push((button, to.map_or(Act::None, Act::Look)));
        }
    }

    /// Draws the screen and hands the panel only what changed.
    fn show(&mut self, canvas: &mut Canvas) {
        let size = (canvas.width(), canvas.height());
        if size != self.size {
            self.fit(size);
        }
        self.take();
        let mut pixels = vec![WHITE; (size.0 * size.1) as usize];
        self.paint(&mut pixels);
        canvas.update(&pixels);
    }
}

impl App for Reader {
    fn draw(&mut self, canvas: &mut Canvas) {
        self.show(canvas);
    }

    /// A swipe along a side strip, as it was chosen: the pages, or the bar and the foot (and away again).
    fn strip(&mut self, canvas: &mut Canvas, does: Does) {
        match (self.screen, does) {
            (Screen::Page | Screen::Bar, Does::Next | Does::Previous) => self.turn(does == Does::Next),
            (Screen::Page, Does::Menu) => self.screen = Screen::Bar,
            (Screen::Bar | Screen::Look | Screen::Margins, Does::Menu) => self.screen = Screen::Page,
            _ => return,
        }
        self.show(canvas);
    }

    /// Taps and swipes are told apart when the finger leaves, so nothing happens when it comes down.
    fn release(&mut self, canvas: &mut Canvas, from: (i32, i32), to: (i32, i32), _held: Duration) {
        self.touched(from, to);
        self.show(canvas);
    }

    /// A real keyboard types a page's number, turns the pages, and Esc goes a step back: in
    /// the end out of the document.
    fn typed(&mut self, canvas: &mut Canvas, key: Key) {
        self.said = "";
        match (self.screen, key) {
            (Screen::Page, Key::Escape) => self.act(Act::Close),
            (Screen::There, Key::Escape) => self.act(Act::There(false)),
            (Screen::There, Key::Enter) => self.act(Act::There(true)),
            (Screen::Goto | Screen::Look, Key::Escape) => self.act(Act::Open(Screen::Bar)),
            (Screen::Margins, Key::Escape) => self.act(Act::Open(Screen::Look)),
            (_, Key::Escape) => self.act(Act::Page),
            (Screen::Goto, key) => self.number(key),
            (_, Key::PageDown | Key::Right | Key::Down | Key::Char(' ')) => self.leaf(true),
            (_, Key::PageUp | Key::Left | Key::Up) => self.leaf(false),
            _ => return,
        }
        self.show(canvas);
    }

    /// The pen's tip is a finger; a pen that hovers is nothing.
    fn pen(&mut self, canvas: &mut Canvas, event: Pen) {
        match event {
            Pen::Down { x, y, .. } => self.pen = Some(((x as i32, y as i32), (x as i32, y as i32))),
            Pen::Move { x, y } => {
                if let Some(pen) = &mut self.pen {
                    pen.1 = (x as i32, y as i32);
                }
            }
            Pen::Up => {
                if let Some((from, to)) = self.pen.take() {
                    self.release(canvas, from, to, Duration::ZERO);
                }
            }
            Pen::Device(_) => {}
        }
    }

    /// While a PDF page is being drawn, look for it often, and for the server's answer now and then; draw
    /// a book's next page once this one is on its way to the screen; otherwise sleep until it is time
    /// for the next step of the sync.
    fn wait(&self) -> Option<Duration> {
        let drawn = self.asked.map(|_| Duration::from_millis(40)).or_else(|| self.next().map(|_| Duration::from_millis(20)));
        let answer = self.sync.as_ref().filter(|sync| sync.busy).map(|_| Duration::from_millis(250));
        let step = self.due.filter(|_| answer.is_none() && self.there.is_none()).map(|due| due.saturating_duration_since(Instant::now()));
        // (The time runs from the last tick, so there are some before it is up: not too many.)
        [drawn, answer, step.map(|left| if left.is_zero() { left } else { left.max(Duration::from_secs(1)) })].into_iter().flatten().min()
    }

    fn tick(&mut self, canvas: &mut Canvas) {
        if self.take() | self.sync() {
            self.show(canvas);
        }
        if let Some(key) = self.next() {
            let mut pixels = vec![WHITE; (self.size.0 * self.size.1) as usize];
            self.drawn(key.0, &mut pixels);
            self.ahead = Some((key, pixels));
        }
    }

    fn running(&self) -> bool {
        self.open
    }
}

/// However the document is closed, a place that the server does not have yet is still sent.
impl Drop for Reader {
    fn drop(&mut self) {
        if self.sync.as_ref().is_some_and(|sync| sync.busy || self.due.is_some()) && self.there.is_none() && self.size.0 > 0 {
            let here = self.here();
            (self.leave)(&self.file, &here, &self.kept.seen);
        }
    }
}

/// The first page of the document at `file` (an EPUB's cover if it has one), no larger than
/// `width` x `height`, in the four greys.
fn thumb(file: &Path, width: usize, height: usize) -> Result<Grey, String> {
    if ui::lock::locked(file) {
        return Err("locked with a password".into());
    }
    let bytes = fs::read(file).map_err(|e| e.to_string())?;
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err("a size from 1 to 4096 is wanted".into());
    }
    if is_pdf(file, &bytes) {
        return pdf::first(bytes, width, height);
    }
    let mut book = epub::Book::read(bytes, "")?;
    let cover = book.cover.clone().and_then(|name| picture::decode(&book.file(&name)?));
    let (page, crisp) = match cover {
        Some(cover) => (cover, false),
        None => {
            let sheet = book.chapters.iter().find_map(|chapter| layout::chapter(&chapter.blocks, 0, UPRIGHT.0, UPRIGHT.1, &Style::default()).into_iter().next()).ok_or("no page")?;
            let mut pixels = vec![WHITE; (UPRIGHT.0 * UPRIGHT.1) as usize];
            layout::draw(&mut pixels, UPRIGHT.0, &sheet, true, &mut |name| book.file(name));
            (Grey::of(&pixels, UPRIGHT.0 as usize), true)
        }
    };
    let (w, h) = picture::within(page.w, page.h, (width, height), 1);
    let mut small = page.scaled(w, h);
    small.four(crisp);
    Ok(small)
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let state = std::env::var_os("NOMAD_STATE").map_or("/cache/mainline/settings".into(), PathBuf::from);
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["thumb", file, out, width, height] => {
            let made = thumb(Path::new(file), width.parse().unwrap_or(0), height.parse().unwrap_or(0)).and_then(|picture| fs::write(out, picture.ppm()).map_err(|e| format!("cannot write {out}: {e}")));
            if let Err(problem) = made {
                eprintln!("reader: {file}: {problem}");
                std::process::exit(1);
            }
        }
        ["sync", ref arguments @ ..] => {
            if let Err(problem) = sync::main(&state, arguments) {
                eprintln!("{problem}");
                std::process::exit(1);
            }
        }
        [file, ref place @ ..] if place.is_empty() || place.len() == 2 => {
            let mut reader = Reader::new(Path::new(file), &state.join("reader"));
            if let [part, item] = place {
                reader.visit = Some((part.parse().unwrap_or(0), item.parse().unwrap_or(0)));
            }
            // A document that could be read is the one the tablet's next start opens again
            // (`ui::last`): under the name it was asked for, which is the one the files show.
            if !matches!(reader.doc, Doc::None) {
                if let Err(problem) = std::path::absolute(file).and_then(|file| ui::last::keep(&state, &file)) {
                    eprintln!("reader: could not keep which document is open: {problem}");
                }
            }
            if let Err(problem) = ui::window::run(reader, "Reader", "reader") {
                eprintln!("reader: {problem}");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("usage: reader PATH [PART ITEM] | reader thumb FILE OUT WIDTH HEIGHT | reader sync ...");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests;
