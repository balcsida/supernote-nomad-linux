// SPDX-License-Identifier: Apache-2.0
//! The Nomad's first screen: the person's notebooks and documents as pages of tiles, and the
//! way to the other programs. A full-screen Wayland program for fingers and the pen's tip.
//!
//! Files and programs it uses:
//!
//!     $NOMAD_FILES             the files shown (default /cache/mainline/files)
//!     $NOMAD_FILES/.thumbs/    pictures of first pages (see `thumbs`)
//!     $NOMAD_STATE/home.txt    the sort order, what was opened last and the favourites (default
//!                              folder /cache/mainline/settings; see `files::Kept`)
//!     $NOMAD_STATE/last.txt    the notebook or document the tablet's start opens again, as
//!                              `notes` and `reader` wrote it (`ui::last`; see `resume`); what they
//!                              opened by themselves is under "Recent" too
//!     $NOMAD_STATE/settings.txt    its line `open_last=off` says not to; `documents=koreader` opens
//!                              PDF and EPUB with KOReader
//!     $NOMAD_STATE/../koreader.sqfs    KOReader is on the tablet (nomad/koreader)
//!     $NOMAD_STATE/opening     there while such a start has not gone well yet
//!     notes PATH, reader PATH, koreader PATH, settings     started with `swaymsg exec -- PROGRAM 'PATH'`
//!                                                  if SWAYSOCK is set, directly otherwise
//!     notes|reader thumb FILE OUT WIDTH HEIGHT     the picture of a first page
//!     planner                  to-dos, the calendar and digests; started like `settings`
//!     settings sync            one sync; its last line is shown
//!     sncloud status           when the last sync was (`last_ok=`): another program's sync changes the marks
//!     sncloud marks FILES      how each file stands with the cloud (see `files::marks`), always asked
//!                              for the whole files folder: the cloud program keeps its list there;
//!                              both with XDG_CONFIG_HOME and XDG_STATE_HOME set to the state folder
//!
//! The day and time, the battery, Wi-Fi and the last sync are not on this screen: they are in
//! the shutter that a finger pulls down from the top edge (`ui::shutter`), here as in every program.
//!
//! shortcut: English only; names the typeface lacks letters for show question marks; a large
//! folder is duplicated on the drawing thread (the screen waits; storage is 350 MB in all).

mod files;
mod thumbs;

#[cfg(test)]
mod tests;

use files::{Entry, Kept, Kind, Mark, Order};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs, io,
    ops::Range,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{channel, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use thumbs::Thumb;
use ui::kit::{self, Look, Row, Tail, BAR, EDGE, HEADING, ICON, MARGIN, PALE, RADIUS, ROW, RULE};
use ui::{when, Align, App, Canvas, Field, Image, Key, Keyboard, Pen, Rect, Swipe, Type, BLACK, BODY, HEAD, SMALL, WHITE};

/// The height of the foot: the pages, where there is more than one. It is kept free on every
/// screen, so that the tiles stand where they stood on the page before.
const FOOT: i32 = 112;
/// A tile: the box its picture stands in, and under that the room for two lines of name and
/// the small line.
const TILE: (i32, i32) = thumbs::BOX;
const TEXT: i32 = 134;
/// White over the first row of tiles, and between rows.
const TOP: i32 = 40;
const GAP: i32 = 64;
/// A tile of the "Recent" row: a small picture with the name beside it.
const CARD: (i32, i32) = (129, 172);
/// What that row takes at the top of the first page, with its heading; and under it (or alone,
/// before anything was opened) the choice of what the tiles are.
const RECENT: i32 = HEADING + 32 + CARD.1 + 8;
const CHOICE: i32 = 120;
const KEYS: i32 = 620;
/// How long what the tablet's start opened has to stay open before that start has gone well.
const SETTLED: Duration = Duration::from_secs(10);

/// How many tiles stand side by side and how many rows of them fit on a screen of this size
/// if `above` is taken over them.
fn grid(width: i32, height: i32, above: i32) -> (usize, usize) {
    let room = height - BAR - FOOT - TOP - above;
    (if width > height { 4 } else { 3 }, ((room + GAP) / (TILE.1 + TEXT + GAP)).max(1) as usize)
}

/// How many pages `count` tiles take if the first page holds `first` and the others `each`.
fn pages(count: usize, first: usize, each: usize) -> usize {
    if count <= first { 1 } else { 1 + (count - first).div_ceil(each) }
}

/// Which of `count` tiles page `page` shows (the first page is 0).
fn span(page: usize, count: usize, first: usize, each: usize) -> Range<usize> {
    let from = if page == 0 { 0 } else { first + (page - 1) * each };
    from.min(count)..(from + if page == 0 { first } else { each }).min(count)
}

/// `text` on at most two lines of `room` pixels: broken at a space unless that leaves the
/// first line nearly empty, the second line cut with dots.
fn two_lines(kind: Type, text: &str, room: i32) -> (String, String) {
    if kind.width(text) <= room {
        return (text.to_string(), String::new());
    }
    let letters: Vec<char> = text.chars().collect();
    let fits = (1..letters.len()).take_while(|&count| kind.width(&letters[..count].iter().collect::<String>()) <= room).last().unwrap_or(1);
    let at = letters[..=fits].iter().rposition(|letter| *letter == ' ').filter(|&space| space * 3 >= fits).unwrap_or(fits);
    let (first, rest): (String, String) = (letters[..at].iter().collect(), letters[at..].iter().collect());
    (first.trim_end().to_string(), kind.fit(rest.trim_start(), room))
}

/// The question before deleting: its title, and the sentence that names what goes.
fn question(chosen: &[&Entry]) -> (String, String) {
    let kinds: Vec<Kind> = chosen.iter().map(|entry| entry.kind).collect();
    let title = match chosen.len() {
        1 => format!("Delete this {}?", files::noun(&kinds)),
        many => format!("Delete {many} {}s?", files::noun(&kinds)),
    };
    let mut names: Vec<String> = chosen.iter().take(3).map(|entry| format!("“{}”", SMALL.fit(&entry.name, 480))).collect();
    if chosen.len() > 3 {
        names.push(format!("{} more", chosen.len() - 3));
    }
    let list = match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    };
    let rest = match (kinds.contains(&Kind::Folder), chosen.len()) {
        (true, 1) => " and everything in it will be removed from this tablet.",
        (true, _) => " will be removed from this tablet, folders with everything in them.",
        _ => " will be removed from this tablet.",
    };
    (title, list + rest)
}

/// Where the tick box goes on a picture while tiles are being chosen: its top right corner.
fn tick_box(picture: Rect) -> Rect {
    Rect::new(picture.x + picture.w - 56 - 16, picture.y + 16, 56, 56)
}

/// Where the mark of the cloud goes on a picture: its bottom right corner, inside the frame
/// (`folder`: inside a folder's heavier, rounded one); smaller on the `small` pictures of the
/// "Recent" row. Nowhere, if the picture is so low that it would meet the tick box.
fn mark_box(picture: Rect, small: bool, folder: bool, ticked: bool) -> Option<Rect> {
    let (side, inset) = (if small { 44 } else { 60 }, if folder { 10 } else { RULE });
    let place = Rect::new(picture.x + picture.w - side - inset, picture.y + picture.h - side - inset, side, side);
    (!ticked || place.y >= tick_box(picture).y + 56 + 8).then_some(place)
}

/// A folder, as tall as a page: a box with a tab at its top left, drawn in one line. Returns
/// the box.
fn folder(canvas: &mut Canvas, place: Rect) -> Rect {
    let (line, tab) = (EDGE - 1, Rect::new(place.x, place.y, place.w * 2 / 5, 36 + 2 * RADIUS));
    let body = Rect::new(place.x, place.y + 36, place.w, place.h - 36);
    canvas.ring(tab, RADIUS, line, BLACK);
    canvas.round(body, RADIUS, WHITE);
    canvas.ring(body, RADIUS, line, BLACK);
    // The two are one shape: no line between them, and one straight edge at the left.
    canvas.fill(Rect::new(body.x, body.y, tab.w - line, RADIUS + line), WHITE);
    canvas.fill(Rect::new(body.x, body.y, line, RADIUS + line), BLACK);
    body
}

/// Where the tablet's files and programs are; tests make one up.
#[derive(Clone)]
pub struct Env {
    pub files: PathBuf,
    pub state: PathBuf,
    /// Where programs are looked for, if not where this program's own PATH says.
    pub path: Option<OsString>,
    /// Programs are started through sway.
    pub sway: bool,
    /// Seconds since 1970 now, and how far the tablet's zone is ahead of UTC.
    pub clock: fn() -> (i64, i64),
}

impl Env {
    fn real() -> Self {
        let folder = |name: &str, default: &str| std::env::var_os(name).map_or(default.into(), PathBuf::from);
        Self {
            files: folder("NOMAD_FILES", "/cache/mainline/files"),
            state: folder("NOMAD_STATE", "/cache/mainline/settings"),
            path: None,
            sway: std::env::var_os("SWAYSOCK").is_some(),
            clock: || {
                let now = when::now();
                (now, when::offset(now))
            },
        }
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command.stdin(Stdio::null());
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        command
    }

    /// The cloud program, which keeps its login and its status where `settings` tells it to:
    /// in the state folder.
    fn cloud(&self) -> Command {
        let mut command = self.command("sncloud");
        command.env("XDG_CONFIG_HOME", &self.state).env("XDG_STATE_HOME", &self.state).stderr(Stdio::null());
        command
    }

    /// What `settings.txt` says under `name`.
    fn setting(&self, name: &str) -> Option<String> {
        ui::strips::kept(&fs::read_to_string(self.state.join("settings.txt")).unwrap_or_default(), name).map(String::from)
    }

    /// The program a touch opens a file of this kind with. KOReader has what our reader cannot
    /// read, and all documents if Settings says so; without its package on the tablet, neither.
    fn opener(&self, kind: Kind) -> Option<&'static str> {
        let koreader = matches!(kind, Kind::Pdf | Kind::Epub | Kind::Book) && self.state.with_file_name("koreader.sqfs").exists();
        match koreader && (kind == Kind::Book || self.setting("documents").as_deref() == Some("koreader")) {
            true => Some("koreader"),
            false => kind.program(),
        }
    }

    /// Starts another program on the screen, with `file` to open if it is given one.
    fn start(&self, program: &str, file: Option<&Path>) -> io::Result<()> {
        if self.sway {
            let line = file.map_or(program.to_string(), |file| format!("{program} {}", files::quote(&file.to_string_lossy())));
            let asked = self.command("swaymsg").args(["exec", "--", &line]).stdout(Stdio::null()).status()?;
            return if asked.success() { Ok(()) } else { Err(io::Error::other(format!("swaymsg: {asked}"))) };
        }
        let mut child = self.command(program).args(file).spawn()?;
        // Somebody has to wait for it, or it stays in the process table when it ends.
        thread::spawn(move || child.wait());
        Ok(())
    }
}

/// At the tablet's start, before anything is drawn: opens the notebook or document that was
/// opened last (`ui::last`) with its program, as a touch on its tile does, and waits until it
/// is closed; then says which folder it is in. Nothing if Settings says not to (`open_last=off`
/// in `settings.txt`), or if it is no longer among the files.
///
/// A file `opening` in the state folder keeps a document that cannot be opened from coming back
/// at every start: it is there from before the program starts until the document was closed in
/// the usual way, or has been open for `settled`. If the program fails or the tablet restarts
/// before that, the file stays, and the starts after it show the files until the person opens
/// something (`Home::launch`).
// shortcut: a document that stops its program later than `settled` comes back at every start;
// restarting once more within that time shows the files. Have the programs say that they still
// answer if that ever happens.
fn resume(env: &Env, settled: Duration) -> Option<PathBuf> {
    let off = env.setting("open_last").as_deref() == Some("off");
    let trying = env.state.join("opening");
    if off || trying.exists() {
        return None;
    }
    // `notes` names its own file; where that lies beside a Supernote notebook, the tile is the
    // Supernote one's, and so is this.
    let file = files::tile(&ui::last::kept(&env.state)?);
    // Only what the files show and a touch could open: nothing outside them or behind a link.
    let inside = files::plain(&env.files, &file) && !file.components().any(|part| part == Component::ParentDir);
    // And not what is locked: the files are shown, where it has its lock.
    let program = env.opener(files::entry(&file).filter(|entry| inside && !shut(entry))?.kind)?;
    fs::write(&trying, "").ok()?;
    // Our own child, not sway's as after a touch: this has to know when it is closed.
    let mut child = env.command(program).arg(&file).spawn().ok()?;
    // Onto the storage while the program starts: a restart nobody asked for must find it.
    let _ = fs::File::open(&trying).and_then(|note| note.sync_all());
    let _ = fs::File::open(&env.state).and_then(|folder| folder.sync_all());
    let (tell, told) = channel();
    thread::spawn(move || tell.send(child.wait().is_ok_and(|ended| ended.success())));
    let closed = told.recv_timeout(settled).unwrap_or_else(|_| {
        // Open for long enough. The fonts are read now, while nobody waits for the files.
        let _ = fs::remove_file(&trying);
        ui::text::warm();
        told.recv().unwrap_or(false)
    });
    if closed {
        let _ = fs::remove_file(&trying);
    }
    file.parent().filter(|_| closed).map(PathBuf::from)
}

/// Whether `entry` is locked and stays shut. A notebook goes to `notes` once that can ask for
/// the password (`ui::lock::CHECK`); a folder or a document has nobody to ask for it.
// shortcut: no password for folders and documents; build it with the check.
fn shut(entry: &Entry) -> bool {
    entry.locked && (ui::lock::CHECK.is_none() || entry.kind != Kind::Notebook)
}

/// What the helper threads answer.
enum Msg {
    /// The picture of this name was made, or could not be.
    Thumb(String, bool),
    /// When the cloud program says the last sync went well, in its own words.
    Status(String),
    /// A sync ended, and said this.
    Synced(String),
    /// How the files stand with the cloud, by their paths below the files folder.
    Marks(HashMap<String, Mark>),
}

/// A picture to make: of this file, for the path below the files folder, under this name,
/// by this program.
type Job = (PathBuf, String, String, &'static str);

/// Makes the pictures asked for, one after the other, and keeps their folder tidy.
fn draughtsman(env: Env, jobs: Receiver<Job>, done: Sender<Msg>) {
    let folder = env.files.join(".thumbs");
    for (file, path, name, program) in jobs {
        // Under another name until it is whole: a half-written picture is never shown.
        let (part, whole) = (folder.join(format!("{name}.part")), folder.join(&name));
        // Our own folder, not a link put in its place: pictures are written and removed only here.
        let made = fs::create_dir_all(&folder).is_ok()
            && fs::symlink_metadata(&folder).is_ok_and(|about| about.is_dir())
            && env.command(program).arg("thumb").arg(&file).arg(&part).args([TILE.0.to_string(), TILE.1.to_string()]).stdout(Stdio::null()).status().is_ok_and(|ended| ended.success())
            && thumbs::read(&part).is_some()
            && fs::rename(&part, &whole).is_ok();
        if made {
            thumbs::forget(&folder, &path, Some(&name));
            thumbs::trim(&folder, thumbs::ROOM);
        } else {
            let _ = fs::remove_file(&part);
        }
        if done.send(Msg::Thumb(name, made)).is_err() {
            return;
        }
    }
}

/// What a name is being typed for.
#[derive(Clone, Debug, PartialEq)]
enum Form {
    Notebook,
    Folder,
    Rename(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    Browse,
    /// The panel under "plus", or under the order's icon.
    Menu,
    /// Tiles have tick boxes; these are ticked.
    Select(Vec<PathBuf>),
    Form(Form),
    /// The list of folders to move these to: each with how deep it lies; the page shown.
    MoveTo(Vec<PathBuf>, Vec<(PathBuf, usize)>, usize),
    /// The question whether these shall go.
    Delete(Vec<PathBuf>),
}

/// What a touch on a place of the screen, as it was last drawn, means.
#[derive(Clone, Debug, PartialEq)]
enum Hit {
    Nothing,
    Up,
    Plus,
    /// Show this instead, from the top folder.
    Go(View),
    Select,
    Sync,
    Settings,
    Planner,
    /// The tile of this entry; in the "Recent" row.
    Open(usize),
    Recent(usize),
    Toggle(usize),
    /// The next page, or the one before.
    Page(bool),
    /// Leave the panel, the form, the list or selecting.
    Close,
    NewNotebook,
    NewFolder,
    /// Sort by this; if that holds already, the other way round.
    Sort(Order),
    /// Give what is ticked a star, or take it away.
    Favour,
    Rename,
    Move,
    Duplicate,
    Delete,
    Confirm,
    Target(usize),
    Submit,
    Field(Rect),
    Keys(Rect),
}

/// What the tiles are.
#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    /// What is in the folder `dir`.
    Folder,
    /// Every notebook and every e-book, whatever folder it is in; and what has a star. They
    /// take the place of the top folder's tiles.
    Notes,
    Books,
    Favourites,
    /// What was opened, the last first: a page of its own behind the "Recent" row.
    Recent,
}

pub struct Home {
    env: Env,
    kept: Kept,
    /// What `notes` and `reader` last said they opened.
    last: Option<PathBuf>,
    view: View,
    /// The folder shown (the top one unless `view` is `Folder`), what is in it, and the page of that.
    dir: PathBuf,
    entries: Vec<Entry>,
    page: usize,
    /// The last things opened that still exist.
    recents: Vec<Entry>,
    mode: Mode,
    field: Field,
    keyboard: Keyboard,
    /// Why the name in the form was refused.
    complaint: String,
    /// The notice over the foot; gone with the next touch.
    said: Option<String>,
    syncing: bool,
    /// When the last sync went well, as the cloud program last said; nothing until it has.
    synced: Option<String>,
    /// Local seconds when the clock was last read, for "Today", and how far the zone is ahead of UTC.
    now: i64,
    zone: i64,
    /// The screen as last drawn: where a touch means what, and its size.
    hits: Vec<(Rect, Hit)>,
    size: (i32, i32),
    /// A finger came down on a form, which answered at once: its lifting means nothing.
    eaten: bool,
    /// Where the pen's tip came down.
    tip: Option<(i32, i32)>,
    done: (Sender<Msg>, Receiver<Msg>),
    jobs: Sender<Job>,
    /// Pictures by file, each with its name in the pictures folder; those being made; those
    /// that could not be.
    pictures: HashMap<PathBuf, (String, Thumb)>,
    wanted: HashSet<String>,
    /// The locked files whose pictures from before were removed, by the names those would have.
    shut: HashSet<String>,
    /// Pictures that could not be made, by name: 1 after the first try, 2 when one more is due
    /// (a folder was opened since), 3 after that one failed too.
    failed: HashMap<String, u8>,
    /// How each file stands with the cloud, by its path below the files folder; and how many
    /// questions about that are under way.
    marks: HashMap<String, Mark>,
    marking: usize,
    /// Pictures have arrived that the screen does not show yet; when it last took some in,
    /// and how long it waits between.
    fresh: bool,
    took: Instant,
    pub pace: Duration,
    /// When the folder was last read, the notebooks or books gathered (nothing if that is due) and the cloud last asked.
    read: Instant,
    gathered: Option<Instant>,
    asked: Option<Instant>,
    /// Another program was started and may still have the screen: look often for what it changes.
    away: bool,
}

impl Home {
    pub fn new(env: Env) -> Self {
        let (done, jobs) = (channel(), channel());
        let (worker, answers) = (env.clone(), done.0.clone());
        thread::spawn(move || draughtsman(worker, jobs.1, answers));
        let mut home = Self {
            kept: Kept::load(&env.state),
            last: None,
            view: View::Folder,
            dir: env.files.clone(),
            entries: Vec::new(),
            page: 0,
            recents: Vec::new(),
            mode: Mode::Browse,
            field: Field::new(),
            keyboard: Keyboard::new(),
            complaint: String::new(),
            said: None,
            syncing: false,
            synced: None,
            now: 0,
            zone: 0,
            hits: Vec::new(),
            size: (1404, 1872),
            eaten: false,
            tip: None,
            done,
            jobs: jobs.0,
            pictures: HashMap::new(),
            wanted: HashSet::new(),
            shut: HashSet::new(),
            failed: HashMap::new(),
            marks: HashMap::new(),
            marking: 0,
            fresh: false,
            took: Instant::now(),
            pace: Duration::from_secs(2),
            read: Instant::now(),
            gathered: None,
            asked: None,
            away: false,
            env,
        };
        // A name of 80 letters is long enough, and short enough for any ending after it.
        home.field.limit = 80;
        home.look();
        home.refresh();
        home
    }

    /// Reads the clock; `true` if it is another day now: "Today" under a tile is no longer true.
    fn look(&mut self) -> bool {
        let (now, offset) = (self.env.clock)();
        let changed = (now + offset).div_euclid(86400) != self.now.div_euclid(86400);
        (self.now, self.zone) = (now + offset, offset);
        changed
    }

    /// Reads the folder again; `true` if it shows something else now.
    fn reload(&mut self) -> bool {
        self.gathered = None;
        self.reread()
    }

    /// The same for a look in passing, which goes through all folders for the notebooks or books only once a minute.
    fn reread(&mut self) -> bool {
        self.read = Instant::now();
        // The folder shown may have gone: a sync, or it was deleted. A link in its place is not it.
        let files = &self.env.files;
        // Nor is a folder shown that was locked since.
        if self.dir != *files && !(files::plain(files, &self.dir) && fs::symlink_metadata(&self.dir).is_ok_and(|about| about.is_dir()) && !ui::lock::locked(&self.dir)) {
            (self.dir, self.page) = (files.clone(), 0);
        }
        // Another program opened something by itself: that was the last thing opened.
        let last = ui::last::kept(&self.env.state);
        if last != self.last {
            if let Some(path) = last.as_deref().and_then(|path| self.below(&files::tile(path))) {
                // At the start it may be long known, and older than a book opened with KOReader, which says nothing.
                if self.last.is_some() || !self.kept.recent.contains(&path) {
                    self.kept.opened(&path);
                }
            }
            self.last = last;
        }
        self.kept.settle(&self.env.files);
        let files = &self.env.files;
        let there = |paths: &'_ [String]| paths.iter().map(|path| files.join(path)).filter(|path| files::plain(files, path)).filter_map(|path| files::entry(&path)).collect::<Vec<_>>();
        let opened = self.kept.recent.iter().filter_map(|path| there(std::slice::from_ref(path)).pop()).filter(|entry| self.env.opener(entry.kind).is_some());
        let recents: Vec<Entry> = opened.clone().take(4).collect();
        let known = self.gathered.filter(|at| at.elapsed() < Duration::from_secs(60));
        let entries = match self.view {
            View::Folder => files::list(&self.dir, self.kept.order, self.kept.back),
            View::Recent => opened.collect(),
            View::Books if known.is_some() => self.entries.clone(),
            View::Notes | View::Books | View::Favourites => {
                self.gathered = known.or(Some(Instant::now()));
                let mut entries = match self.view {
                    // Unlike books they change when they were open, and one made just now is among the recent ones.
                    View::Notes if known.is_some() => {
                        let mut paths: Vec<PathBuf> = self.entries.iter().chain(&recents).filter(|entry| entry.kind == Kind::Notebook).map(|entry| files::tile(&entry.path)).collect();
                        paths.sort();
                        paths.dedup();
                        paths.iter().filter_map(|path| files::entry(path)).collect()
                    }
                    View::Notes => files::notebooks(files),
                    View::Books => files::books(files),
                    _ => there(&self.kept.favourites),
                };
                files::sort(&mut entries, self.kept.order, self.kept.back);
                entries
            }
        };
        if let Mode::Select(chosen) | Mode::Delete(chosen) = &mut self.mode {
            chosen.retain(|path| entries.iter().any(|entry| entry.path == *path));
        }
        let changed = entries != self.entries || recents != self.recents;
        (self.entries, self.recents) = (entries, recents);
        // What changed here may wait for the cloud now.
        if changed {
            self.mark();
        }
        changed
    }

    /// Reads the folder again and asks the cloud program about it in any case.
    fn refresh(&mut self) {
        if !self.reload() {
            self.mark();
        }
    }

    /// Shows another folder, or what `view` gathers from all of them. Pictures that could not be made get one more try, and only one:
    /// a file that cannot be drawn should not cost a program run at every turn.
    fn enter(&mut self, view: View, dir: PathBuf) {
        (self.view, self.dir, self.page) = (view, dir, 0);
        self.failed.values_mut().filter(|tries| **tries == 1).for_each(|tries| *tries = 2);
        self.refresh();
    }

    /// Asks the cloud program how the files stand with it, off the drawing thread. Until it
    /// answers, what it said before holds. It is asked about all of them, whatever folder is
    /// shown: its list is kept for the files folder as a whole, and a folder's tile needs to
    /// know of everything below it.
    fn mark(&mut self) {
        self.marking += 1;
        let (env, done) = (self.env.clone(), self.done.0.clone());
        thread::spawn(move || {
            // No answer is one too: not logged in, no marks.
            let said = env.cloud().arg("marks").arg(&env.files).output().ok().filter(|output| output.status.success()).map(|output| String::from_utf8_lossy(&output.stdout).into_owned()).unwrap_or_default();
            let _ = done.send(Msg::Marks(files::marks(&said).into_iter().collect()));
        });
    }

    /// The mark for a tile: a file's own; a folder's only if something in it waits.
    fn mark_of(&self, entry: &Entry) -> Option<Mark> {
        let path = self.below(&entry.path)?;
        if entry.kind == Kind::Folder {
            let inside = format!("{path}/");
            return self.marks.iter().any(|(file, mark)| *mark == Mark::Waiting && file.starts_with(&inside)).then_some(Mark::Waiting);
        }
        self.marks.get(&path).copied()
    }

    fn keep(&mut self) {
        if let Err(e) = self.kept.save(&self.env.state) {
            eprintln!("home: {}: {e}", self.env.state.join("home.txt").display());
        }
    }

    /// The path below the files folder, as the pictures and the list of recent ones know it.
    fn below(&self, path: &Path) -> Option<String> {
        path.strip_prefix(&self.env.files).ok()?.to_str().map(String::from)
    }

    fn top(&self) -> bool {
        self.view != View::Recent && self.dir == self.env.files
    }

    fn recent_row(&self) -> bool {
        self.top() && !self.recents.is_empty()
    }

    /// How many tiles the first page holds, how many every other, and how many pages there are.
    fn paging(&self) -> (usize, usize, usize) {
        let (cols, rows) = grid(self.size.0, self.size.1, 0);
        let above = if self.top() { CHOICE } else { 0 } + if self.recent_row() { RECENT } else { 0 };
        let first = cols * grid(self.size.0, self.size.1, above).1;
        (first, cols * rows, pages(self.entries.len(), first, cols * rows))
    }

    /// The entries that are ticked.
    fn chosen(&self, paths: &[PathBuf]) -> Vec<Entry> {
        self.entries.iter().filter(|entry| paths.contains(&entry.path)).cloned().collect()
    }

    /// Takes the pictures for what the screen is about to show from their folder, and asks for
    /// those that are not there.
    fn gather(&mut self) {
        let (first, each, _) = self.paging();
        let mut seen: Vec<Entry> = self.entries[span(self.page, self.entries.len(), first, each)].to_vec();
        if self.recent_row() && self.page == 0 {
            seen.extend(self.recents.iter().take(grid(self.size.0, self.size.1, RECENT).0).cloned());
        }
        self.pictures.retain(|path, _| seen.iter().any(|entry| entry.path == *path));
        for entry in seen {
            let (Some(program), Some(path)) = (entry.kind.program(), self.below(&entry.path)) else { continue };
            let name = thumbs::name(&path, entry.size, entry.changed);
            // No picture of what is locked: none is asked for, none is read, and one from
            // before it was locked is removed (once for each state of the file).
            if entry.locked {
                self.pictures.remove(&entry.path);
                if self.shut.insert(name) {
                    thumbs::forget(&self.env.files.join(".thumbs"), &path, None);
                }
                continue;
            }
            if self.pictures.get(&entry.path).is_some_and(|(have, _)| *have == name) {
                continue;
            }
            // A picture of the file as it was stays until the new one is there.
            if let Some(thumb) = thumbs::read(&self.env.files.join(".thumbs").join(&name)) {
                self.pictures.insert(entry.path, (name, thumb));
            } else if self.failed.get(&name).is_none_or(|tries| *tries == 2) && self.wanted.insert(name.clone()) {
                let _ = self.jobs.send((entry.path, path, name, program));
            }
        }
    }

    fn open(&mut self, entry: &Entry) {
        if shut(entry) {
            self.said = Some(ui::lock::shut(&entry.name));
            return;
        }
        let Some(program) = self.env.opener(entry.kind) else {
            if entry.kind == Kind::Folder {
                self.enter(View::Folder, entry.path.clone());
            } else {
                self.said = Some("This kind of file cannot be opened here.".into());
            }
            return;
        };
        self.launch(program, &entry.path, &entry.name);
    }

    /// Starts the program for the file at `path` and remembers it as the last thing opened.
    /// The "Recent" row follows at the next look at the folder, when the program covers it.
    fn launch(&mut self, program: &str, path: &Path, name: &str) {
        if let Err(e) = self.env.start(program, Some(path)) {
            eprintln!("home: {program}: {e}");
            self.said = Some(format!("Could not open “{name}”. Restart the tablet and try again."));
            return;
        }
        if let Some(path) = self.below(path) {
            self.kept.opened(&path);
            self.keep();
        }
        // The person chose something: a start that did not go well (`resume`) is forgotten.
        let _ = fs::remove_file(self.env.state.join("opening"));
        self.away = true;
    }

    fn sync(&mut self) {
        if std::mem::replace(&mut self.syncing, true) {
            return;
        }
        let (env, done) = (self.env.clone(), self.done.0.clone());
        thread::spawn(move || {
            let said = match env.command("settings").arg("sync").output() {
                Ok(output) => {
                    let said = String::from_utf8_lossy(&output.stdout).lines().rev().map(str::trim).find(|line| !line.is_empty()).map(String::from);
                    said.unwrap_or_else(|| if output.status.success() { "Synced." } else { "The sync did not finish. Try again." }.into())
                }
                Err(e) => {
                    eprintln!("home: settings sync: {e}");
                    "The sync could not start. Restart the tablet and try again.".into()
                }
            };
            let _ = done.send(Msg::Synced(said));
        });
    }

    /// Asks the cloud program when the last sync was, off the drawing thread.
    fn ask(&mut self) {
        self.asked = Some(Instant::now());
        let (env, done) = (self.env.clone(), self.done.0.clone());
        thread::spawn(move || {
            let status = env.cloud().arg("status").output().map(|output| String::from_utf8_lossy(&output.stdout).into_owned()).unwrap_or_default();
            let _ = done.send(Msg::Status(status.lines().find_map(|line| line.strip_prefix("last_ok=")).unwrap_or_default().trim().to_string()));
        });
    }

    /// Opens the form for a name, with `name` to begin with.
    fn form(&mut self, form: Form, name: &str) {
        self.field.set(name);
        self.keyboard = Keyboard::new();
        self.complaint.clear();
        self.mode = Mode::Form(form);
    }

    /// The name in the form was confirmed.
    fn submit(&mut self) {
        let Mode::Form(form) = self.mode.clone() else { return };
        let name = self.field.text().to_string();
        let done = match &form {
            Form::Folder => files::new_folder(&self.dir, &name).map(drop),
            Form::Notebook => files::new_notebook(&self.env.files, &self.dir, &name).map(|path| {
                self.launch("notes", &path, name.trim());
                if path.parent() != Some(&self.dir) && self.said.is_none() {
                    self.said = Some("The notebook is in Note.".into());
                }
            }),
            Form::Rename(path) => match self.entries.iter().find(|entry| entry.path == *path).cloned() {
                Some(entry) => files::rename(&entry, &name).map(|to| self.moved(&entry.path, &to)),
                None => Ok(()),
            },
        };
        match done {
            // What can be mended by typing stays in the form.
            Err(said) if said == files::TAKEN || files::check(&name).is_err() => self.complaint = said,
            Err(said) => (self.said, self.mode) = (Some(said), Mode::Browse),
            Ok(()) => self.mode = Mode::Browse,
        }
        self.reload();
    }

    /// The list of recent things follows a file that was renamed or moved.
    fn moved(&mut self, from: &Path, to: &Path) {
        if let (Some(from), Some(to)) = (self.below(from), self.below(to)) {
            self.kept.moved(&from, &to);
            self.keep();
        }
    }

    /// Does `each` to every chosen entry; the first that fails is told. Then back to the tiles.
    fn every(&mut self, paths: &[PathBuf], mut each: impl FnMut(&mut Self, &Entry) -> Result<(), String>) {
        for entry in self.chosen(paths) {
            if let Err(said) = each(self, &entry) {
                self.said.get_or_insert(said);
            }
        }
        self.mode = Mode::Browse;
        self.reload();
    }

    /// To the next page, or the one before, if there is one.
    fn turn(&mut self, on: bool) {
        let files = self.paging().2 - 1;
        let (page, last) = match &mut self.mode {
            Mode::MoveTo(_, folders, page) => (page, pages(folders.len() + 1, ((self.size.1 - BAR - FOOT) / ROW).max(1) as usize, ((self.size.1 - BAR - FOOT) / ROW).max(1) as usize) - 1),
            Mode::Browse | Mode::Select(_) => (&mut self.page, files),
            _ => return,
        };
        *page = if on { (*page + 1).min(last) } else { page.saturating_sub(1) };
    }

    /// A finger or the pen's tip touched the screen at `at`, as it was last drawn.
    fn tap(&mut self, at: (i32, i32)) {
        // A touch means the screen is ours again.
        (self.said, self.away) = (None, false);
        if let Some(hit) = self.hits.iter().rev().find(|(place, _)| place.contains(at)).map(|(_, hit)| hit.clone()) {
            self.hit(hit, at);
        }
    }

    /// Does what a touch at `at` means.
    fn hit(&mut self, hit: Hit, at: (i32, i32)) {
        match (hit, self.mode.clone()) {
            // From "Recent" to the top folder, which it was opened from.
            (Hit::Up, _) => self.enter(View::Folder, self.dir.parent().filter(|_| self.view == View::Folder).map_or(self.env.files.clone(), PathBuf::from)),
            (Hit::Plus, _) => self.mode = Mode::Menu,
            (Hit::Go(view), _) => self.enter(view, self.env.files.clone()),
            (Hit::Select, _) => self.mode = Mode::Select(Vec::new()),
            (Hit::Sync, _) => self.sync(),
            (hit @ (Hit::Settings | Hit::Planner), _) => {
                let program = if hit == Hit::Planner { "planner" } else { "settings" };
                if let Err(e) = self.env.start(program, None) {
                    eprintln!("home: {program}: {e}");
                    self.said = Some(format!("The {program} cannot be opened. Restart the tablet and try again."));
                }
            }
            (Hit::Open(index), _) => {
                if let Some(entry) = self.entries.get(index).cloned() {
                    self.open(&entry);
                }
            }
            (Hit::Recent(index), _) => {
                if let Some(entry) = self.recents.get(index).cloned() {
                    self.open(&entry);
                }
            }
            (Hit::Toggle(index), Mode::Select(mut chosen)) => {
                let Some(path) = self.entries.get(index).map(|entry| entry.path.clone()) else { return };
                match chosen.iter().position(|old| *old == path) {
                    Some(at) => drop(chosen.remove(at)),
                    None => chosen.push(path),
                }
                self.mode = Mode::Select(chosen);
            }
            (Hit::Page(on), _) => self.turn(on),
            // Not sure after all: back to the ticks.
            (Hit::Close, Mode::MoveTo(chosen, ..) | Mode::Delete(chosen)) => self.mode = Mode::Select(chosen),
            (Hit::Close, _) => self.mode = Mode::Browse,
            (Hit::NewNotebook, _) => {
                let name = files::free_name(&files::notebook_folder(&self.env.files, &self.dir), "Notebook", Some("notes"));
                self.form(Form::Notebook, &name);
            }
            (Hit::NewFolder, _) => {
                let name = files::free_name(&self.dir, "Folder", None);
                self.form(Form::Folder, &name);
            }
            (Hit::Sort(order), _) => {
                self.kept.back = order == self.kept.order && !self.kept.back;
                (self.kept.order, self.mode, self.page) = (order, Mode::Browse, 0);
                self.keep();
                self.reload();
            }
            (Hit::Favour, Mode::Select(chosen)) => {
                let paths: Vec<String> = chosen.iter().filter_map(|path| self.below(path)).collect();
                self.kept.favour(&paths);
                self.keep();
                self.mode = Mode::Browse;
                self.reload();
            }
            (Hit::Rename, Mode::Select(chosen)) => {
                if let [entry] = &self.chosen(&chosen)[..] {
                    self.form(Form::Rename(entry.path.clone()), &entry.name);
                }
            }
            (Hit::Move, Mode::Select(chosen)) => {
                // Not into itself, nor into what is inside it.
                let folders = files::folders(&self.env.files, 1).into_iter().filter(|(folder, _)| !chosen.iter().any(|path| folder.starts_with(path))).collect();
                self.mode = Mode::MoveTo(chosen, folders, 0);
            }
            (Hit::Duplicate, Mode::Select(chosen)) => self.every(&chosen, |_, entry| files::duplicate(entry).map(drop)),
            (Hit::Delete, Mode::Select(chosen)) => self.mode = Mode::Delete(chosen),
            (Hit::Confirm, Mode::Delete(chosen)) => self.every(&chosen, |home, entry| {
                files::delete(entry)?;
                // shortcut: the pictures of what was inside a deleted folder stay until the oldest are cleared out.
                if let Some(path) = home.below(&entry.path) {
                    thumbs::forget(&home.env.files.join(".thumbs"), &path, None);
                    home.kept.gone(&path);
                    home.keep();
                }
                Ok(())
            }),
            (Hit::Target(index), Mode::MoveTo(chosen, folders, _)) => {
                let to = index.checked_sub(1).and_then(|index| folders.get(index)).map_or(self.env.files.clone(), |(folder, _)| folder.clone());
                self.every(&chosen, |home, entry| files::move_to(entry, &to).map(|at| home.moved(&entry.path, &at)));
            }
            (Hit::Submit, _) => self.submit(),
            (Hit::Field(place), _) => drop(self.field.touch(place, at)),
            (Hit::Keys(place), _) => {
                if let Some(key) = self.keyboard.touch(place, at) {
                    self.key(key);
                }
            }
            _ => {}
        }
    }

    /// A key for the name in the form.
    fn key(&mut self, key: Key) {
        if key == Key::Enter {
            self.submit();
        } else if self.field.key(key) {
            self.complaint.clear();
        }
    }

    /// Draws what stands for `entry` in `room`, at its foot (or its top, for the small ones),
    /// and says where: its first page if there is a picture of it, a sheet with an icon until
    /// then, a box for a folder.
    fn picture(&self, canvas: &mut Canvas, room: Rect, entry: &Entry) -> Rect {
        let small = room.h < TILE.1;
        let (w, h) = self.pictures.get(&entry.path).map_or((room.h * 3 / 4, room.h), |(_, thumb)| {
            let thumb = thumb.fit(room.w, room.h);
            (thumb.w, thumb.h)
        });
        let place = Rect::new(room.x, if small { room.y } else { room.y + room.h - h }, w, h);
        match self.pictures.get(&entry.path) {
            Some((_, thumb)) => {
                thumb.fit(room.w, room.h).draw(canvas, place.x, place.y);
                canvas.frame(place, RULE, BLACK);
            }
            // A tick box goes into the folder's box, not beside its tab.
            None if entry.kind == Kind::Folder => {
                let body = folder(canvas, place);
                if entry.locked {
                    canvas.icon(body, "lock", if small { ICON } else { 112 }, BLACK);
                }
                return body;
            }
            None => {
                canvas.frame(place, RULE, BLACK);
                canvas.icon(place, if entry.locked { "lock" } else { entry.kind.icon() }, if small { ICON } else { 112 }, BLACK);
            }
        }
        place
    }

    /// The small line under a name: what a folder holds, when a file was last changed; and
    /// before that the kind of what is not a notebook ("PDF · Today 12:34").
    fn plain(&self, entry: &Entry) -> (&'static str, String) {
        if entry.kind == Kind::Folder {
            return ("", if entry.locked { "Locked".into() } else { entry.about.clone() });
        }
        (if entry.locked { "Locked" } else { entry.kind.label() }, when::stamp(entry.changed + self.zone, self.now))
    }

    /// The same for a tile: its size, if they are sorted by that; and for a notebook its folder,
    /// where notebooks of one name from different folders can stand side by side.
    fn line(&self, entry: &Entry) -> (String, String) {
        let (kind, when) = self.plain(entry);
        let file = entry.kind != Kind::Folder && !entry.locked;
        let folder = entry.path.parent().filter(|folder| file && kind.is_empty() && self.view != View::Folder && *folder != self.env.files).and_then(Path::file_name);
        let sized = file && self.kept.order == Order::Size && self.view != View::Recent;
        (folder.map_or(kind.into(), |name| SMALL.fit(&name.to_string_lossy(), 200)), if sized { files::size(entry.size) } else { when })
    }

    /// The name on at most two lines and the small line, from (`x`, `y`) down. Where the room
    /// is too narrow for the kind and the date side by side, they stand under each other.
    fn words(&self, canvas: &mut Canvas, x: i32, mut y: i32, room: i32, entry: &Entry, (kind, when): (String, String)) {
        let (first, second) = two_lines(HEAD, &entry.name, room);
        let both = if kind.is_empty() { when.clone() } else { format!("{kind} · {when}") };
        let small = if SMALL.width(&both) <= room { [both, String::new()] } else { [kind, when] };
        for (line, kind) in [(first, HEAD), (second, HEAD)].into_iter().chain(small.map(|line| (line, SMALL))).filter(|(line, _)| !line.is_empty()) {
            canvas.text(&kind.fit(&line, room), x, if kind == SMALL { y + 2 } else { y }, kind, BLACK);
            y += 44;
        }
    }

    fn starred(&self, path: &Path) -> bool {
        self.below(path).is_some_and(|path| self.kept.favourites.contains(&path))
    }

    /// The mark of the cloud on `entry`'s picture, if it has one and there is room.
    fn stamp(&self, canvas: &mut Canvas, picture: Rect, entry: &Entry, small: bool, ticked: bool) {
        let Some((mark, place)) = self.mark_of(entry).zip(mark_box(picture, small, entry.kind == Kind::Folder, ticked)) else { return };
        let icon = match mark {
            Mark::Synced => "cloud-check",
            Mark::Waiting => "cloud-arrow-up",
            Mark::Local => "device-tablet",
        };
        // White under it: a page's own lines do not run through the mark.
        canvas.fill(place, WHITE);
        canvas.icon(place, icon, if small { 36 } else { 44 }, BLACK);
    }

    /// A tile: the picture, under it the name and the small line; with a tick box when
    /// tiles are being chosen.
    fn tile(&self, canvas: &mut Canvas, place: Rect, entry: &Entry, tick: Option<bool>) {
        let picture = self.picture(canvas, Rect::new(place.x, place.y, TILE.0, TILE.1), entry);
        self.stamp(canvas, picture, entry, false, tick.is_some());
        // The star, in the corner that neither the cloud's mark nor the tick box uses. Among the favourites all have one.
        if self.view != View::Favourites && self.starred(&entry.path) {
            let inset = if entry.kind == Kind::Folder { 10 } else { RULE };
            let corner = Rect::new(picture.x + inset, picture.y + inset, 60, 60);
            canvas.fill(corner, WHITE);
            canvas.icon(corner, "star", 44, BLACK);
        }
        if let Some(on) = tick {
            let tick = tick_box(picture);
            canvas.round(tick, RADIUS - 4, if on { BLACK } else { WHITE });
            canvas.ring(tick, RADIUS - 4, EDGE - 1, BLACK);
            if on {
                canvas.icon(tick, "check", 40, WHITE);
            }
        }
        self.words(canvas, place.x, place.y + TILE.1 + 22, place.w, entry, self.line(entry));
    }

    /// The folder shown, as tiles; over them the panel or the question if one is open.
    fn paint_files(&self, canvas: &mut Canvas, hits: &mut Vec<(Rect, Hit)>) {
        let (width, height) = (canvas.width(), canvas.height());
        let chosen = match &self.mode {
            Mode::Select(chosen) | Mode::Delete(chosen) => Some(chosen),
            _ => None,
        };
        if let Some(chosen) = chosen {
            let title = match chosen.len() {
                0 => "Select".to_string(),
                count => format!("{count} selected"),
            };
            hits.push((kit::bar(canvas, &title, "x", &[]).left, Hit::Close));
            // Words, not icons: there is no picture everybody reads as "move" or "duplicate".
            let mut right = width - MARGIN + 24;
            for (word, hit, on) in [("Delete", Hit::Delete, !chosen.is_empty()), ("Duplicate", Hit::Duplicate, !chosen.is_empty()), ("Move", Hit::Move, !chosen.is_empty()), ("Rename", Hit::Rename, chosen.len() == 1)] {
                let place = Rect::new(right - BODY.width(word) - 48, 0, BODY.width(word) + 48, BAR - RULE);
                canvas.label(place, word, BODY, if on { BLACK } else { PALE }, Align::Centre);
                hits.push((place, if on { hit } else { Hit::Nothing }));
                right = place.x;
            }
            // The star is a picture everybody reads, and "Remove from favourites" would not fit; black if all have it.
            let place = Rect::new(right - BAR, 0, BAR, BAR - RULE);
            let all = !chosen.is_empty() && chosen.iter().all(|path| self.starred(path));
            if all {
                canvas.round(place.inset(14), RADIUS, BLACK);
            }
            canvas.icon(place, "star", ICON, if all { WHITE } else if chosen.is_empty() { PALE } else { BLACK });
            hits.push((place, if chosen.is_empty() { Hit::Nothing } else { Hit::Favour }));
        } else {
            let title = match self.view {
                View::Recent => "Recent".to_string(),
                View::Notes => "Notes".to_string(),
                View::Books => "Books".to_string(),
                View::Favourites => "Favourites".to_string(),
                View::Folder if self.top() => "My files".to_string(),
                View::Folder => self.dir.file_name().map_or(String::new(), |name| name.to_string_lossy().into_owned()),
            };
            // Nothing is made among notes, books and favourites, only sorted; what was opened has its own order.
            let menu = match (self.view, self.mode == Mode::Menu) {
                (View::Folder, open) => Some(if open { "!plus" } else { "plus" }),
                (View::Notes | View::Books | View::Favourites, open) => Some(if open { "!sort-ascending" } else { "sort-ascending" }),
                (View::Recent, _) => None,
            };
            let sync = if self.syncing { "!arrows-clockwise" } else { "arrows-clockwise" };
            let planner = self.top().then_some("calendar-check");
            let icons: Vec<&str> = planner.into_iter().chain(menu).chain(["check-square", sync, "gear"]).collect();
            let bar = kit::bar(canvas, &title, if self.top() { "" } else { "caret-left" }, &icons);
            if !self.top() {
                hits.push((bar.left, Hit::Up));
            }
            // From the right, where the same three always stand.
            hits.extend(bar.right.into_iter().rev().zip([Hit::Settings, Hit::Sync, Hit::Select, Hit::Plus, Hit::Planner]));
        }

        let (cols, _) = grid(width, height, 0);
        let (first, each, total) = self.paging();
        // Columns of equal width; what is in one hangs from its left edge, as in a printed table.
        let pitch = (width - 2 * MARGIN) / cols as i32;
        let mut y = BAR;
        if self.recent_row() && self.page == 0 {
            let line = Rect::new(0, y, width, HEADING);
            y = kit::heading(canvas, y, "Recent") + 32;
            if chosen.is_none() {
                let all = Rect::new(width - MARGIN - 44, line.y + HEADING - 62, 44, 52);
                canvas.icon(all, "caret-right", 44, BLACK);
                canvas.label(Rect::new(all.x - 208, all.y, 200, all.h), "All", SMALL, BLACK, Align::Right);
                hits.push((line, Hit::Go(View::Recent)));
            }
            for (index, entry) in self.recents.iter().take(cols).enumerate() {
                let place = Rect::new(MARGIN + index as i32 * pitch, y, pitch - 24, CARD.1);
                let picture = self.picture(canvas, Rect::new(place.x, place.y, CARD.0, CARD.1), entry);
                self.stamp(canvas, picture, entry, true, false);
                // The same whatever the tiles under them are: nothing here changes with that.
                let (kind, when) = self.plain(entry);
                self.words(canvas, place.x + CARD.0 + 28, place.y + 2, place.w - CARD.0 - 28, entry, (kind.into(), when));
                // While tiles are being chosen these are only looked at.
                hits.push((place, if chosen.is_some() { Hit::Nothing } else { Hit::Recent(index) }));
            }
            y += CARD.1 + 8;
        }
        if self.top() && self.page == 0 {
            let views = [(View::Folder, "All files"), (View::Notes, "Notes"), (View::Books, "Books"), (View::Favourites, "Favourites")];
            let at = views.iter().position(|(view, _)| *view == self.view).unwrap_or(0);
            let parts = kit::choice(canvas, Rect::new(MARGIN, y + 24, width - 2 * MARGIN, CHOICE - 24), &views.map(|(_, name)| name), at, BODY);
            // A finger's breadth high, with the white around it. While tiles are being chosen it stays.
            hits.extend(parts.into_iter().zip(views).map(|(part, (view, _))| (Rect::new(part.x, y, part.w, CHOICE + 16), if chosen.is_some() { Hit::Nothing } else { Hit::Go(view) })));
            y += CHOICE;
        }
        // No notebook anywhere, or nothing but empty folders, as on the first day: the way to the first notebook, under them.
        let shown = span(self.page, self.entries.len(), first, each).len().div_ceil(cols) as i32;
        let room = Rect::new(0, y + shown * (TILE.1 + TEXT + GAP), width, height - FOOT - y - shown * (TILE.1 + TEXT + GAP));
        if !matches!(self.view, View::Folder | View::Notes) {
            if self.entries.is_empty() {
                let (icon, text) = match self.view {
                    View::Books => ("book-open", "No e-books yet. Put them in Document."),
                    View::Favourites => ("star", "No favourites yet. Select files and touch the star."),
                    _ => ("clock-counter-clockwise", "Nothing opened yet"),
                };
                kit::empty(canvas, room, icon, text);
            }
        } else if self.entries.iter().all(|entry| entry.kind == Kind::Folder && entry.about == "Empty") && chosen.is_none() && room.h >= 440 {
            kit::empty(canvas, room, "notebook", if self.entries.is_empty() && self.view == View::Folder { "Nothing here yet" } else { "No notebooks yet" });
            let button = Rect::new((width - 440) / 2, room.y + room.h * 2 / 5 + 140, 440, 112);
            kit::button(canvas, button, "New notebook", Look::Main);
            hits.push((button, Hit::NewNotebook));
        }
        for (slot, index) in span(self.page, self.entries.len(), first, each).enumerate() {
            let place = Rect::new(MARGIN + (slot % cols) as i32 * pitch, y + TOP + (slot / cols) as i32 * (TILE.1 + TEXT + GAP), pitch - 40, TILE.1 + TEXT);
            let entry = &self.entries[index];
            self.tile(canvas, place, entry, chosen.map(|chosen| chosen.contains(&entry.path)));
            hits.push((place, if chosen.is_some() { Hit::Toggle(index) } else { Hit::Open(index) }));
        }

        // The foot holds the pages and nothing else (the bar's icon says that a sync runs).
        if total > 1 {
            let (back, on) = kit::pager(canvas, Rect::new((width - 440) / 2, height - FOOT, 440, FOOT), self.page + 1, total);
            hits.extend([(back, Hit::Page(false)), (on, Hit::Page(true))]);
        }

        match &self.mode {
            Mode::Menu => {
                // A touch beside the panel closes it.
                hits.push((Rect::new(0, 0, width, height), Hit::Close));
                let mut rows = Vec::new();
                if self.view == View::Folder {
                    rows.push((Row { icon: "notebook", label: "New notebook", ..Row::default() }, Hit::NewNotebook));
                    rows.push((Row { icon: "folder-plus", label: "New folder", ..Row::default() }, Hit::NewFolder));
                }
                // The one that holds says which way round, and a touch turns it.
                for (order, icon, label, ways) in [
                    (Order::Name, "sort-ascending", "Sort by name", ["A to Z", "Z to A"]),
                    (Order::Changed, "clock", "Sort by last change", ["Newest first", "Oldest first"]),
                    (Order::Kind, "files", "Sort by kind", ["Notebooks first", "Notebooks last"]),
                    (Order::Size, "hard-drives", "Sort by size", ["Largest first", "Smallest first"]),
                ] {
                    let on = order == self.kept.order;
                    rows.push((Row { icon, label, value: if on { ways[self.kept.back as usize] } else { "" }, tail: Tail::Tick(on), ..Row::default() }, Hit::Sort(order)));
                }
                let (w, h) = (960, rows.len() as i32 * ROW);
                let panel = Rect::new(width - MARGIN / 2 - w, BAR + 10, w, h + 24);
                kit::panel(canvas, panel);
                for (index, (row, hit)) in rows.into_iter().enumerate() {
                    let place = Rect::new(panel.x + EDGE, panel.y + 12 + index as i32 * ROW, panel.w - 2 * EDGE, ROW);
                    kit::row(canvas, place, &row);
                    hits.push((place, hit));
                }
                // The last row needs no line under it: the panel's edge is there.
                canvas.fill(Rect::new(panel.x + EDGE, panel.y + 12 + h - RULE, panel.w - 2 * EDGE, RULE), WHITE);
            }
            Mode::Delete(chosen) => {
                hits.push((Rect::new(0, 0, width, height), Hit::Close));
                let entries = self.chosen(chosen);
                let (title, text) = question(&entries.iter().collect::<Vec<_>>());
                let buttons = kit::ask(canvas, &title, &text, &["Cancel", "Delete"]);
                hits.extend([(buttons[0], Hit::Close), (buttons[1], Hit::Confirm)]);
            }
            _ => {}
        }
    }

    /// The form for a name: a line to type in, the keyboard at the foot.
    fn paint_form(&self, canvas: &mut Canvas, hits: &mut Vec<(Rect, Hit)>, form: &Form) {
        let (width, height) = (canvas.width(), canvas.height());
        let title = match form {
            Form::Notebook => "New notebook",
            Form::Folder => "New folder",
            Form::Rename(_) => "Rename",
        };
        let bar = kit::bar(canvas, title, "x", &["check"]);
        hits.extend([(bar.left, Hit::Close), (bar.right[0], Hit::Submit)]);
        canvas.text("Name", MARGIN, BAR + 64, HEAD, BLACK);
        let (field, keys) = (Rect::new(MARGIN, BAR + 64 + HEAD.cap() + 24, width - 2 * MARGIN, 112), Rect::new(0, height - KEYS, width, KEYS));
        self.field.draw(canvas, field, true);
        canvas.text(&self.complaint, MARGIN, field.y + field.h + 28, SMALL, BLACK);
        self.keyboard.draw(canvas, keys);
        hits.extend([(field, Hit::Field(field)), (keys, Hit::Keys(keys))]);
    }

    /// The folders something can be moved to, as a list: the top one first.
    fn paint_targets(&self, canvas: &mut Canvas, hits: &mut Vec<(Rect, Hit)>, chosen: &[PathBuf], folders: &[(PathBuf, usize)], page: usize) {
        let (width, height) = (canvas.width(), canvas.height());
        hits.push((kit::bar(canvas, "Move to", "x", &[]).left, Hit::Close));
        let each = ((height - BAR - FOOT) / ROW).max(1) as usize;
        let total = pages(folders.len() + 1, each, each);
        let all = std::iter::once((self.env.files.as_path(), 0, "My files".to_string())).chain(folders.iter().map(|(folder, depth)| (folder.as_path(), *depth, folder.file_name().map_or(String::new(), |name| name.to_string_lossy().into_owned()))));
        for (slot, (index, (folder, depth, name))) in all.enumerate().skip(page * each).take(each).enumerate() {
            // Where everything chosen already is, there is nothing to move.
            let here = chosen.iter().all(|path| path.parent() == Some(folder));
            let indent = depth as i32 * 72;
            let place = Rect::new(indent, BAR + slot as i32 * ROW, width - indent, ROW);
            kit::row(canvas, place, &Row { icon: if index == 0 { "house" } else { "folder" }, label: &name, value: if here { "Here" } else { "" }, off: here, ..Row::default() });
            hits.push((Rect::new(0, place.y, width, ROW), if here { Hit::Nothing } else { Hit::Target(index) }));
        }
        if total > 1 {
            let (back, on) = kit::pager(canvas, Rect::new((width - 440) / 2, height - FOOT, 440, FOOT), page + 1, total);
            hits.extend([(back, Hit::Page(false)), (on, Hit::Page(true))]);
        }
    }

    /// Draws the screen as it should be now and says where a touch means what.
    fn paint(&self, canvas: &mut Canvas) -> Vec<(Rect, Hit)> {
        let mut hits = Vec::new();
        canvas.fill(Rect::new(0, 0, canvas.width(), canvas.height()), WHITE);
        match &self.mode {
            // The keyboard is where a notice would be; the form says its own.
            Mode::Form(form) => return (self.paint_form(canvas, &mut hits, form), hits).1,
            Mode::MoveTo(chosen, folders, page) => self.paint_targets(canvas, &mut hits, chosen, folders, *page),
            _ => self.paint_files(canvas, &mut hits),
        }
        if let Some(said) = &self.said {
            kit::notice(canvas, said);
        }
        hits
    }

    /// Makes the screen up anew and hands over what differs from what is shown.
    fn render(&mut self, canvas: &mut Canvas) {
        self.size = (canvas.width(), canvas.height());
        self.page = self.page.min(self.paging().2 - 1);
        self.gather();
        let mut image = Image::new(self.size.0, self.size.1);
        self.hits = self.paint(&mut image.canvas());
        canvas.update(image.pixels());
    }
}

impl App for Home {
    fn draw(&mut self, canvas: &mut Canvas) {
        self.render(canvas);
    }

    /// Typing answers when the finger comes down; everything else when it leaves, because it
    /// may have been a swipe.
    fn touch(&mut self, canvas: &mut Canvas, at: (i32, i32)) {
        self.eaten = matches!(self.mode, Mode::Form(_));
        if self.eaten {
            self.tap(at);
            self.render(canvas);
        }
    }

    fn release(&mut self, canvas: &mut Canvas, from: (i32, i32), to: (i32, i32), _held: Duration) {
        if std::mem::take(&mut self.eaten) {
            return;
        }
        match ui::swipe(from, to) {
            Some(Swipe::Left) => self.turn(true),
            Some(Swipe::Right) => self.turn(false),
            Some(_) => return,
            None => self.tap(from),
        }
        self.render(canvas);
    }

    /// A real keyboard types the name in a form and turns the pages; Esc leaves what is open
    /// over the tiles, then goes up, where there is a place to touch for that.
    fn typed(&mut self, canvas: &mut Canvas, key: Key) {
        let up = self.hits.iter().any(|(_, hit)| *hit == Hit::Up);
        // As a touch: the screen is ours again.
        (self.said, self.away) = (None, false);
        match (key, &self.mode) {
            (Key::Escape, Mode::Browse) if up => self.hit(Hit::Up, (0, 0)),
            (Key::Escape, Mode::Browse) => {}
            (Key::Escape, _) => self.hit(Hit::Close, (0, 0)),
            (key, Mode::Form(_)) => self.key(key),
            (Key::PageDown | Key::Right | Key::Down, _) => self.turn(true),
            (Key::PageUp | Key::Left | Key::Up, _) => self.turn(false),
            _ => {}
        }
        self.render(canvas);
    }

    /// The pen's tip is a finger that does not swipe. A pen that hovers is nothing.
    fn pen(&mut self, canvas: &mut Canvas, event: Pen) {
        let at = match event {
            Pen::Down { x, y, .. } if matches!(self.mode, Mode::Form(_)) => Some((x as i32, y as i32)),
            Pen::Down { x, y, .. } => return self.tip = Some((x as i32, y as i32)),
            Pen::Up => self.tip.take(),
            _ => None,
        };
        if let Some(at) = at {
            self.tap(at);
            self.render(canvas);
        }
    }

    fn wait(&self) -> Option<Duration> {
        let busy = self.away || self.syncing || self.fresh || !self.wanted.is_empty();
        // The cloud program answers at once: its marks should not stand out by coming late.
        Some(if self.marking > 0 { Duration::from_millis(200) } else { Duration::from_secs(if busy { 1 } else { 4 }) })
    }

    fn tick(&mut self, canvas: &mut Canvas) {
        let mut changed = self.look();
        while let Ok(answer) = self.done.1.try_recv() {
            match answer {
                Msg::Thumb(name, made) => {
                    self.wanted.remove(&name);
                    if made {
                        self.fresh = true;
                    } else {
                        *self.failed.entry(name).or_insert(0) += 1;
                    }
                }
                // Another program may have synced: the marks may have changed with the time.
                Msg::Status(said) => {
                    if self.synced.replace(said.clone()).is_some_and(|before| before != said) {
                        self.mark();
                    }
                }
                // What the sync fetched is looked for at once, and the cloud asked when it last went well.
                Msg::Synced(said) => {
                    (self.syncing, self.said, self.asked, changed) = (false, Some(said), None, true);
                    self.refresh();
                }
                Msg::Marks(marks) => {
                    self.marking -= 1;
                    if marks != self.marks {
                        (self.marks, changed) = (marks, true);
                    }
                }
            }
        }
        // Pictures come one by one; the screen takes them in together, not each with a flash.
        if self.fresh && self.took.elapsed() >= self.pace {
            (self.fresh, self.took, changed) = (false, Instant::now(), true);
        }
        if self.asked.is_none_or(|asked| asked.elapsed() >= Duration::from_secs(60)) {
            self.ask();
        }
        if self.away || self.read.elapsed() >= Duration::from_secs(4) {
            changed |= self.reread();
        }
        if changed {
            self.render(canvas);
        }
    }
}

fn main() {
    let env = Env::real();
    // First of all: what was opened last is the first thing on the panel, not the files and then it.
    let folder = resume(&env, SETTLED);
    ui::text::warm();   // the fonts are read while the folder is
    let mut home = Home::new(env);
    // Back from it as from one opened by a touch on its tile: in its folder.
    if let Some(folder) = folder {
        home.enter(View::Folder, folder);
    }
    if let Err(e) = ui::window::run(home, "Home", "home") {
        eprintln!("home: {e}");
        std::process::exit(1);
    }
}
