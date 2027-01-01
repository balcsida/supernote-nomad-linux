// SPDX-License-Identifier: Apache-2.0
//! The person's files: what a folder shows and in which order, and what can be done to a file
//! (rename, move, duplicate, delete, make new). Nothing here overwrites: a name that is taken
//! is refused. What fails comes back as a sentence for the person; the cause goes to the log.
//!
//! A Supernote notebook `X.note` may have a companion `X.notes` beside it, in which `notes`
//! keeps what was written on it since: the two are shown as one and travel together.
//!
//! What the Supernote software has locked with a password (`ui::lock`) is listed by its name
//! and nothing else, and stays as it is and where it is: it is not renamed, moved, duplicated
//! or deleted here, and neither is a folder with something locked in it.

use std::{
    cmp::Ordering,
    fs, io,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const TAKEN: &str = "That name is taken. Choose another.";
/// How many of the last things opened are remembered.
const REMEMBERED: usize = 24;

/// Also the order "by kind" puts them in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Folder,
    Notebook,
    Pdf,
    Epub,
    /// A document that only KOReader reads.
    Book,
    Other,
}

impl Kind {
    pub fn of(name: &str, folder: bool) -> Kind {
        if folder {
            return Kind::Folder;
        }
        match name.rsplit_once('.').map(|(_, ending)| ending.to_ascii_lowercase()).as_deref() {
            Some("notes" | "note") => Kind::Notebook,
            Some("pdf") => Kind::Pdf,
            Some("epub") => Kind::Epub,
            Some(
                "azw" | "cbr" | "cbt" | "cbz" | "chm" | "djv" | "djvu" | "doc" | "docx" | "epub3" | "fb2" | "fb3" | "htm" | "html" | "htmlz" | "md" | "mobi" | "odt" | "pdb" | "prc"
                | "rtf" | "txt" | "xhtml" | "xps",
            ) => Kind::Book,
            Some("zip") if name.to_ascii_lowercase().ends_with(".fb2.zip") => Kind::Book,
            _ => Kind::Other,
        }
    }

    /// What stands for it while there is no picture of its first page.
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Folder => "folder",
            Kind::Notebook => "notebook",
            Kind::Pdf => "file-pdf",
            Kind::Epub | Kind::Book => "book-open",
            Kind::Other => "file",
        }
    }

    /// What the small line says before the date, for what is not a notebook: two files whose
    /// names differ only in the ending are told apart by it.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Pdf => "PDF",
            Kind::Epub => "EPUB",
            Kind::Book | Kind::Other => "File",
            Kind::Folder | Kind::Notebook => "",
        }
    }

    /// Our program for it, which also makes the picture of its first page; what a touch opens it
    /// with is `Env::opener`.
    pub fn program(self) -> Option<&'static str> {
        match self {
            Kind::Notebook => Some("notes"),
            Kind::Pdf | Kind::Epub => Some("reader"),
            Kind::Folder | Kind::Book | Kind::Other => None,
        }
    }
}

/// How a file stands with the cloud.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// As the cloud has it since the last sync.
    Synced,
    /// New or changed here since.
    Waiting,
    /// A kind of file the cloud does not take: it stays on this tablet.
    Local,
}

/// What `sncloud marks DIR` printed: a line for each file, the mark, a tab, the path below DIR.
/// (A notebook's hidden companion has a line of its own, which no tile asks for.)
/// Lines that say anything else are left out.
pub fn marks(said: &str) -> Vec<(String, Mark)> {
    let mark = |word: &str| Some(match word {
        "synced" => Mark::Synced,
        "waiting" => Mark::Waiting,
        "local" => Mark::Local,
        _ => return None,
    });
    said.lines().filter_map(|line| line.split_once('\t')).filter_map(|(word, path)| Some((path.to_string(), mark(word)?))).filter(|(path, _)| !path.is_empty()).collect()
}

/// One thing in a folder, as its tile shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    /// Without the ending, for the kinds that can be opened.
    pub name: String,
    pub kind: Kind,
    /// Seconds since 1970; of a notebook and its companion the later one.
    pub changed: i64,
    pub size: u64,
    /// A folder's small line: "12 notebooks", "Empty".
    pub about: String,
    /// Locked with a password in the Supernote software: nothing of what is in it is shown.
    pub locked: bool,
}

/// A file's name without its ending, and the ending; folders and files of unknown kind keep
/// their whole name.
fn split(name: &str, kind: Kind) -> (&str, Option<&str>) {
    match kind {
        Kind::Folder | Kind::Book | Kind::Other => (name, None),
        _ => name.rsplit_once('.').map_or((name, None), |(stem, ending)| (stem, Some(ending))),
    }
}

/// Where the companion of a Supernote notebook is, or would be.
fn companion(path: &Path) -> Option<PathBuf> {
    path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("note")).then(|| path.with_extension("notes"))
}

/// The file whose tile stands for the one at `path`: a notebook and its companion are one tile,
/// and which of the two is there changes when `notes` writes the Supernote copy.
pub fn tile(path: &Path) -> PathBuf {
    let ways = [path.with_extension("note"), path.with_extension("notes")];
    let notebook = ways.iter().any(|way| way == path);
    ways.into_iter().find(|way| notebook && there(way)).unwrap_or_else(|| path.to_path_buf())
}

/// The companion that `entry` has.
fn friend(entry: &Entry) -> Option<PathBuf> {
    companion(&entry.path).filter(|friend| entry.kind == Kind::Notebook && there(friend))
}

/// What is at `path`, without following a link, and its kind. A link may lead out of the
/// files folder: it is a file that cannot be opened, whatever it points to.
// shortcut: a link that stays inside the files folder cannot be opened either; resolve and compare with the folder if such links come into use.
fn look(path: &Path) -> Option<(fs::Metadata, Kind)> {
    let about = fs::symlink_metadata(path).ok()?;
    let kind = if about.is_symlink() { Kind::Other } else { Kind::of(path.file_name()?.to_str()?, about.is_dir()) };
    Some((about, kind))
}

/// Whether `path` is below `root` with no link on the way down to it (it may be one itself).
pub fn plain(root: &Path, path: &Path) -> bool {
    let link = |folder: &Path| fs::symlink_metadata(folder).is_ok_and(|about| about.is_symlink());
    path.starts_with(root) && !path.ancestors().skip(1).take_while(|folder| *folder != root).any(link)
}

fn there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// The names a folder shows, unsorted: none that start with a dot, no `X.notes` beside an
/// `X.note`, and not the folders `X.sdr` in which KOReader keeps where a book was left.
// shortcut: names that are not UTF-8 are left out; show them once a file with such a name turns up.
fn shown(folder: &Path) -> Vec<String> {
    let names: Vec<String> = fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).collect();
    let hidden = |name: &String| name.starts_with('.') || name.ends_with(".sdr") || name.strip_suffix(".notes").is_some_and(|stem| names.contains(&format!("{stem}.note")));
    names.iter().filter(|name| !hidden(name)).cloned().collect()
}

/// "notebook" if all of them are, and so on; "item" for a mix.
pub fn noun(kinds: &[Kind]) -> &'static str {
    let all = |wanted: &[Kind]| kinds.iter().all(|kind| wanted.contains(kind));
    match () {
        () if all(&[Kind::Notebook]) => "notebook",
        () if all(&[Kind::Pdf, Kind::Epub, Kind::Book]) => "document",
        () if all(&[Kind::Folder]) => "folder",
        () => "item",
    }
}

/// "12 notebooks", "1 folder", "Empty".
pub fn count(kinds: &[Kind]) -> String {
    match kinds.len() {
        0 => "Empty".into(),
        1 => format!("1 {}", noun(kinds)),
        many => format!("{many} {}s", noun(kinds)),
    }
}

/// The file or folder at `path` as a tile shows it; nothing if it is not there.
pub fn entry(path: &Path) -> Option<Entry> {
    let ((about, kind), full) = (look(path)?, path.file_name()?.to_str()?);
    let seconds = |about: &fs::Metadata| about.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok()).map_or(0, |since| since.as_secs() as i64);
    let (mut changed, mut size) = (seconds(&about), about.len());
    if let Some(friend) = companion(path).filter(|_| kind == Kind::Notebook).and_then(|friend| fs::symlink_metadata(friend).ok()) {
        (changed, size) = (changed.max(seconds(&friend)), size + friend.len());
    }
    let locked = ui::lock::locked(path);
    // Not even how much a locked folder holds.
    let inside = if kind == Kind::Folder && !locked { count(&shown(path).iter().filter_map(|name| Some(look(&path.join(name))?.1)).collect::<Vec<_>>()) } else { String::new() };
    Some(Entry { path: path.to_path_buf(), name: split(full, kind).0.to_string(), kind, changed, size, about: inside, locked })
}

/// Letters without regard to capitals, and numbers by their value: "Notebook 2" before
/// "Notebook 10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.chars().peekable(), b.chars().peekable());
    let number = |letters: &mut std::iter::Peekable<std::str::Chars>| {
        let mut value = 0u64;
        while let Some(digit) = letters.peek().and_then(|letter| letter.to_digit(10)) {
            value = value.saturating_mul(10).saturating_add(digit as u64);
            letters.next();
        }
        value
    };
    loop {
        let order = match (left.peek().copied(), right.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => number(&mut left).cmp(&number(&mut right)),
            (Some(x), Some(y)) => {
                left.next();
                right.next();
                x.to_lowercase().cmp(y.to_lowercase())
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// What tiles are sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Name,
    /// The last changed first.
    Changed,
    Kind,
    /// The largest first; folders by name, as nobody has added up what is in them.
    Size,
}

/// Every order with its word in `home.txt`.
pub const ORDERS: [(Order, &str); 4] = [(Order::Name, "name"), (Order::Changed, "changed"), (Order::Kind, "kind"), (Order::Size, "size")];

/// Puts folders first, then the files, each in this order or (`back`) the other way round. What
/// is alike in that goes by name.
pub fn sort(entries: &mut [Entry], order: Order, back: bool) {
    entries.sort_by(|a, b| {
        let folder = a.kind == Kind::Folder;
        let name = natural(&a.name, &b.name);
        let by = match order {
            Order::Name => name,
            Order::Changed => b.changed.cmp(&a.changed),
            Order::Kind => a.kind.cmp(&b.kind),
            Order::Size if folder => Ordering::Equal,
            Order::Size => b.size.cmp(&a.size),
        };
        (b.kind == Kind::Folder).cmp(&folder).then(if back { by.reverse() } else { by }).then(name)
    });
}

/// What `folder` shows, sorted.
pub fn list(folder: &Path, order: Order, back: bool) -> Vec<Entry> {
    let mut entries: Vec<Entry> = shown(folder).iter().filter_map(|name| entry(&folder.join(name))).collect();
    sort(&mut entries, order, back);
    entries
}

/// "12 KB", "3.4 MB": as Settings has it, with a decimal where files differ by less.
pub fn size(bytes: u64) -> String {
    match bytes.div_ceil(1024) {
        kb @ 0..1024 => format!("{kb} KB"),
        kb => format!("{:.1} MB", kb as f64 / 1024.0),
    }
}

/// Whether a file of this name is an e-book or a comic. (A PDF may be one, and more often is not.
/// Nothing on the tablet opens an AZW3, and a touch says so: better than a book that is not to be found.)
fn ebook(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    ["epub", "epub3", "mobi", "azw", "azw3", "prc", "pdb", "fb2", "fb3", "htmlz", "cbz", "cbr", "cbt", "djvu", "djv"].contains(&ending) || name.ends_with(".fb2.zip")
}

/// Every e-book below `root`, whatever folder it is in, unsorted.
pub fn books(root: &Path) -> Vec<Entry> {
    everywhere(root, ebook)
}

/// The same for the notebooks, by their paths: two of one name always stand in the same order.
pub fn notebooks(root: &Path) -> Vec<Entry> {
    let mut all = everywhere(root, |name| Kind::of(name, false) == Kind::Notebook);
    all.retain(|entry| tile(&entry.path) == entry.path);
    all.sort_by(|a, b| a.path.cmp(&b.path));
    all
}

/// Every file below `root` whose name is `wanted`. The folders that Android's programs and
/// KOReader keep for themselves are not the person's, and what is in a locked one is not told.
// shortcut: goes through all folders each time (20 ms on the PC for 5000 files, several times that
// on the tablet), so `Home::reread` does it once a minute; remember the folders' times if that is felt.
fn everywhere(root: &Path, wanted: fn(&str) -> bool) -> Vec<Entry> {
    fn gather(folder: &Path, depth: usize, wanted: fn(&str) -> bool, all: &mut Vec<Entry>) {
        for inside in fs::read_dir(folder).into_iter().flatten().flatten() {
            let (Ok(kind), Ok(name)) = (inside.file_type(), inside.file_name().into_string()) else { continue };
            let theirs = name.starts_with('.') || name.ends_with(".sdr") || depth == 0 && ["Android", "koreader"].contains(&name.as_str());
            if theirs {
                continue;
            }
            let path = inside.path();
            if kind.is_dir() && depth < 8 && !ui::lock::locked(&path) {
                gather(&path, depth + 1, wanted, all);
            } else if kind.is_file() && wanted(&name) {
                all.extend(entry(&path));
            }
        }
    }
    let mut all = Vec::new();
    gather(root, 0, wanted, &mut all);
    all
}

/// Every folder under `root` with how deep it lies, a folder before what is in it.
pub fn folders(root: &Path, depth: usize) -> Vec<(PathBuf, usize)> {
    let mut all = Vec::new();
    // Eight deep is more than anybody files by hand, and ends a folder that links to itself.
    // (A locked folder is not gone into, here as anywhere.)
    for entry in list(root, Order::Name, false).into_iter().filter(|entry| entry.kind == Kind::Folder && !entry.locked && depth < 8) {
        all.push((entry.path.clone(), depth));
        all.extend(folders(&entry.path, depth + 1));
    }
    all
}

/// A name as typed, without the white around it, if a file may be called that: it must stay
/// in its folder (no slash, not `.` or `..`) and in sight (no dot in front).
pub fn check(name: &str) -> Result<&str, String> {
    let name = name.trim();
    Err(match () {
        () if name.is_empty() => "Type a name.",
        () if name.contains('/') => "A name cannot have a slash in it.",
        () if name.starts_with('.') => "A name cannot start with a dot.",
        () if name.ends_with(".sdr") => "A name cannot end with “.sdr”.",
        () if name.len() > 200 => "That name is too long.",
        () => return Ok(name),
    }
    .to_string())
}

/// Where the file called `stem` with `ending` would be in `folder`, if nothing is in its way.
/// A notebook is in the way under either of its endings: one would become the other's companion.
pub fn place(folder: &Path, stem: &str, ending: Option<&str>) -> Option<PathBuf> {
    let named = |ending: Option<&str>| folder.join(ending.map_or(stem.to_string(), |ending| format!("{stem}.{ending}")));
    let notebook = ending.is_some_and(|ending| Kind::of(&format!(".{ending}"), false) == Kind::Notebook);
    let ways = if notebook { vec![Some("note"), Some("notes"), ending] } else { vec![ending] };
    (!ways.into_iter().any(|ending| there(&named(ending)))).then(|| named(ending))
}

/// "Notebook 3": the first of its kind that is not taken in `folder`.
pub fn free_name(folder: &Path, word: &str, ending: Option<&str>) -> String {
    (1..).map(|number| format!("{word} {number}")).find(|name| place(folder, name, ending).is_some()).unwrap_or_default()
}

/// What to tell the person when the file system said no.
fn failed(doing: &str, name: &str, cause: io::Error) -> String {
    eprintln!("home: could not {doing} {name}: {cause}");
    match cause.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => "There is no room left. Delete something and try again.".into(),
        io::ErrorKind::NotFound => format!("“{name}” is no longer there."),
        _ => format!("Could not {doing} “{name}”. Restart the tablet and try again."),
    }
}

/// Refuses what is locked, or holds something locked: the locks go by names, so under another
/// name, in another place or as a copy a locked file would be an open one.
fn free(entry: &Entry) -> Result<(), String> {
    if ui::lock::guards(&entry.path) { Err(ui::lock::kept(&entry.name)) } else { Ok(()) }
}

/// Takes `entry` to `folder` under the name `stem`, its companion with it.
// shortcut: looking whether the name is free and renaming are two steps; renameat2 with
// RENAME_NOREPLACE if something else ever writes into these folders at the same moment.
fn carry(entry: &Entry, folder: &Path, stem: &str, doing: &str) -> Result<PathBuf, String> {
    free(entry)?;
    let full = entry.path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let target = place(folder, stem, split(full, entry.kind).1).ok_or(TAKEN)?;
    fs::rename(&entry.path, &target).map_err(|cause| failed(doing, &entry.name, cause))?;
    if let Some(friend) = friend(entry) {
        if let Err(cause) = fs::rename(&friend, target.with_extension("notes")) {
            // Not one without the other: the notebook goes back.
            let _ = fs::rename(&target, &entry.path);
            return Err(failed(doing, &entry.name, cause));
        }
    }
    // KOReader's place and marks in a book go with it; a book that went without them is still a book that went.
    // shortcut: `X.sdr` serves `X.pdf` and `X.epub` alike and stays with the one that stays; take its
    // metadata.ENDING.lua alone if somebody keeps a book in two forms and moves one.
    let (from, to) = (entry.path.with_extension("sdr"), target.with_extension("sdr"));
    let shared = || shown(entry.path.parent().unwrap_or(folder)).iter().any(|name| Path::new(name).file_stem() == entry.path.file_stem());
    if matches!(entry.kind, Kind::Pdf | Kind::Epub | Kind::Book) && there(&from) && !there(&to) && !shared() {
        if let Err(cause) = fs::rename(&from, &to) {
            eprintln!("home: KOReader's folder for {} stays: {cause}", entry.name);
        }
    }
    Ok(target)
}

pub fn rename(entry: &Entry, to: &str) -> Result<PathBuf, String> {
    let (to, folder) = (check(to)?, entry.path.parent().unwrap_or(Path::new("/")));
    if to == entry.name {
        return Ok(entry.path.clone());
    }
    carry(entry, folder, to, "rename")
}

pub fn move_to(entry: &Entry, folder: &Path) -> Result<PathBuf, String> {
    if folder.starts_with(&entry.path) {
        return Err("A folder cannot be moved into itself.".into());
    }
    if entry.path.parent() == Some(folder) {
        return Ok(entry.path.clone());
    }
    // Only into a folder of this tablet: a link may lead anywhere.
    if !fs::symlink_metadata(folder).is_ok_and(|about| about.is_dir()) {
        return Err("That folder is no longer there.".into());
    }
    let taken = |said: String| if said == TAKEN { format!("“{}” is already in that folder. Rename one of them first.", entry.name) } else { said };
    carry(entry, folder, &entry.name, "move").map_err(taken)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let about = fs::symlink_metadata(from)?;
    if about.is_symlink() {
        // A link is copied as a link: what it points to is not ours to read.
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    if !about.is_dir() {
        return fs::copy(from, to).map(drop);
    }
    fs::create_dir(to)?;
    fs::read_dir(from)?.try_for_each(|inside| inside.and_then(|inside| copy(&inside.path(), &to.join(inside.file_name()))))
}

fn remove(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }
}

/// A copy beside it: "Name copy", "Name copy 2", …
pub fn duplicate(entry: &Entry) -> Result<PathBuf, String> {
    free(entry)?;
    let (folder, full) = (entry.path.parent().unwrap_or(Path::new("/")), entry.path.file_name().and_then(|name| name.to_str()).unwrap_or_default());
    let ending = split(full, entry.kind).1;
    let names = (1..).map(|number| if number == 1 { format!("{} copy", entry.name) } else { format!("{} copy {number}", entry.name) });
    let Some(target) = names.take(1000).find_map(|name| place(folder, &name, ending)) else { return Err(TAKEN.into()) };
    let friend = friend(entry);
    let copied = copy(&entry.path, &target).and_then(|()| friend.map_or(Ok(()), |friend| copy(&friend, &target.with_extension("notes"))));
    if let Err(cause) = copied {
        // No half copies.
        let _ = (remove(&target), companion(&target).map(|friend| remove(&friend)));
        return Err(failed("duplicate", &entry.name, cause));
    }
    Ok(target)
}

/// Removes it for good: a folder with everything in it, a notebook with its companion.
pub fn delete(entry: &Entry) -> Result<(), String> {
    free(entry)?;
    let friend = friend(entry);
    remove(&entry.path).map_err(|cause| failed("delete", &entry.name, cause))?;
    match friend.map(|friend| remove(&friend)) {
        Some(Err(cause)) => Err(failed("delete", &entry.name, cause)),
        _ => Ok(()),
    }
}

pub fn new_folder(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let name = check(name)?;
    let target = place(folder, name, None).ok_or(TAKEN)?;
    fs::create_dir(&target).map_err(|cause| failed("make", name, cause))?;
    Ok(target)
}

/// Where a notebook made while `shown` is on the screen goes: there if that is in `Note`, the
/// folder the cloud keeps notebooks in; into `Note` itself otherwise.
pub fn notebook_folder(files: &Path, shown: &Path) -> PathBuf {
    let note = files.join("Note");
    if shown.starts_with(&note) { shown.to_path_buf() } else { note }
}

/// The path for a new notebook called `name`; `notes` makes the file when it is opened.
pub fn new_notebook(files: &Path, shown: &Path, name: &str) -> Result<PathBuf, String> {
    let (name, folder) = (check(name)?, notebook_folder(files, shown));
    // A folder of this tablet, or not there yet: through a link the notebook would land elsewhere.
    if fs::symlink_metadata(&folder).is_ok_and(|about| !about.is_dir()) || !plain(files, &folder) {
        return Err("“Note” is not a folder. Delete it and try again.".into());
    }
    fs::create_dir_all(&folder).map_err(|cause| failed("make", name, cause))?;
    Ok(place(&folder, name, Some("notes")).ok_or(TAKEN)?)
}

/// What of `path` comes after `folder`, if it is that or in it.
fn below<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    path.strip_prefix(folder).filter(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `text` as one word for the shell, whatever is in it.
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// What the home screen remembers, in `home.txt` of the state folder:
///
///     sort=name|changed|kind|size [back]    the order of the tiles, and if it is turned round
///     recent=PATH          what was opened, the last first; below the files folder
///     favourite=PATH       a file or folder with a star
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub order: Order,
    pub back: bool,
    pub recent: Vec<String>,
    pub favourites: Vec<String>,
}

impl Kept {
    pub fn load(folder: &Path) -> Kept {
        let text = fs::read_to_string(folder.join("home.txt")).unwrap_or_default();
        let values = |wanted: &'static str| text.lines().filter_map(|line| line.split_once('=')).filter(move |(name, _)| *name == wanted).map(|(_, value)| value.to_string());
        let sort = values("sort").next().unwrap_or_default();
        let (word, back) = sort.strip_suffix(" back").map_or((sort.as_str(), false), |word| (word, true));
        let order = ORDERS.iter().find(|(_, name)| *name == word).map_or(Order::Name, |(order, _)| *order);
        Kept { order, back, recent: values("recent").take(REMEMBERED).collect(), favourites: values("favourite").collect() }
    }

    pub fn save(&self, folder: &Path) -> io::Result<()> {
        let word = ORDERS.iter().find(|(order, _)| *order == self.order).map_or("name", |(_, word)| word);
        let paths = |name: &str, paths: &[String]| paths.iter().map(|path| format!("{name}={path}\n")).collect::<String>();
        let text = format!("sort={word}{}\n{}{}", if self.back { " back" } else { "" }, paths("recent", &self.recent), paths("favourite", &self.favourites));
        fs::create_dir_all(folder)?;
        // Under another name until it is whole: the favourites are nowhere else.
        fs::write(folder.join("home.part"), text)?;
        fs::rename(folder.join("home.part"), folder.join("home.txt"))
    }

    /// `path` was opened just now: it is the first.
    pub fn opened(&mut self, path: &str) {
        // A line of the file each: a name with a line break in it is not remembered.
        if !path.contains('\n') {
            self.recent.retain(|old| old != path);
            self.recent.insert(0, path.to_string());
            self.recent.truncate(REMEMBERED);
        }
    }

    /// What was at `from` (or in it, if that is a folder) is now at `to`.
    pub fn moved(&mut self, from: &str, to: &str) {
        for path in self.recent.iter_mut().chain(&mut self.favourites) {
            if let Some(rest) = below(path, from) {
                *path = format!("{to}{rest}");
            }
        }
    }

    /// What was at `path`, and in it, was deleted: a new file of that name is another one.
    pub fn gone(&mut self, path: &str) {
        self.recent.retain(|old| below(old, path).is_none());
        self.favourites.retain(|old| below(old, path).is_none());
    }

    /// Gives all of `paths` a star, or takes it from them if all have one.
    pub fn favour(&mut self, paths: &[String]) {
        if paths.iter().all(|path| self.favourites.contains(path)) {
            self.favourites.retain(|old| !paths.contains(old));
        } else {
            let new: Vec<String> = paths.iter().filter(|path| !path.contains('\n') && !self.favourites.contains(path)).cloned().collect();
            self.favourites.extend(new);
        }
    }

    /// Names every notebook as its tile does now (see `tile`), each once.
    pub fn settle(&mut self, files: &Path) {
        for paths in [&mut self.recent, &mut self.favourites] {
            let mut seen = std::collections::HashSet::new();
            for path in paths.iter_mut() {
                if let Some(now) = tile(&files.join(&*path)).strip_prefix(files).ok().and_then(Path::to_str) {
                    *path = now.to_string();
                }
            }
            paths.retain(|path| seen.insert(path.clone()));
        }
    }
}
