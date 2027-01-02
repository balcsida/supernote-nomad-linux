// SPDX-License-Identifier: Apache-2.0
//! Handwriting as text. The crate `recognise` reads it, with a model that is no part of the
//! program (`model`): without it nothing of this is offered. A line of writing takes the tablet a
//! quarter of a second, so it is done by programs of their own, which cannot hold up the pen:
//!
//!     notes read           the strokes on its input, one a line as `x,y x,y ...`; prints the text
//!     notes words FILE     brings up to date what is kept of the words of FILE's notebook, and of
//!                          all the others under the same top folder (`root`), at the lowest priority
//!     notes text FILE OUT  the text of all of FILE's pages, as a text file
//!
//! What is kept is a file for each notebook in `$NOMAD_STATE/words`, for the person's eyes only
//! (mode 600): of every page a number that changes with its ink, and its lines, each word with what
//! else it may say. Only pages whose ink has changed are read again. Of a notebook that is locked or
//! gone nothing is kept.

use crate::app::{list, load, Entry, View};
use crate::book::{fingerprint, print, Page, Pen, What};
use snformat::Notebook;
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use ui::lock;

/// What the first line of a kept file says; what an older or newer program kept is read anew.
const KEPT: &str = "words 1";

/// A stroke as the reader takes it.
pub type Ink = Vec<(f32, f32)>;
/// The words of a line, each with its readings, the likeliest first.
pub type Line = Vec<Vec<String>>;

/// The words of a page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    /// Of the ink and the rest these are from; 0 for a page that was not read yet.
    key: u64,
    /// What was read here.
    pub read: Vec<Line>,
    /// What a Supernote has read on it, and its keywords.
    pub told: Vec<Line>,
}

/// Where the model is: `model.onnx`, `letters.txt` and `words.tsv`. On the data partition,
/// where there is room for it; on the cache partition where an older, smaller one was put.
fn model() -> PathBuf {
    let folders = ["/var/lib/nomad/recognise", "/cache/mainline/recognise"];
    let found = folders.into_iter().find(|folder| Path::new(folder).join("model.onnx").is_file());
    env::var_os("NOMAD_READER").map_or(found.unwrap_or(folders[0]).into(), PathBuf::from)
}

/// Whether handwriting can be read here.
pub fn able() -> bool {
    model().join("model.onnx").is_file()
}

/// The reader, on so many of the processor's four cores.
pub fn reader(threads: usize) -> Result<recognise::Reader, String> {
    let file = |name: &str| fs::read(model().join(name)).map_err(|e| format!("{name}: {e}"));
    let text = |name: &str| file(name).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    // English and Hungarian: what the reader was measured with.
    recognise::Reader::new(file("model.onnx")?, &text("letters.txt")?, &text("words.tsv")?, threads, |c| c.is_ascii() || "áéíóöőúüűÁÉÍÓÖŐÚÜŰ".contains(c))
}

/// The lines of writing in `ink`.
pub fn read(reader: &recognise::Reader, ink: &[Ink]) -> Result<Vec<Line>, String> {
    let ink: Vec<&recognise::Points> = ink.iter().map(|stroke| &stroke[..]).collect();
    let word = |word: recognise::Word| word.readings.into_iter().map(|(text, _)| text).filter(|text| !text.is_empty()).collect();
    let line = |line: Vec<recognise::Word>| line.into_iter().map(word).filter(|word: &Vec<String>| !word.is_empty()).collect();
    Ok(reader.page(&ink)?.into_iter().map(line).filter(|line: &Line| !line.is_empty()).collect())
}

/// A text in which every word has only the one reading.
fn plain(text: &str) -> Vec<Line> {
    text.lines().map(|line| line.split_whitespace().map(|word| vec![word.to_string()]).collect()).filter(|line: &Line| !line.is_empty()).collect()
}

/// Lines as text, by the likeliest readings.
pub fn text(lines: &[Line]) -> String {
    lines.iter().map(|line| line.iter().filter_map(|word| word.first()).map(String::as_str).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
}

/// `text` for comparing: small letters without their accents.
pub fn fold(text: &str) -> String {
    let bare = |c: char| match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ő' => 'o',
        'ú' | 'ù' | 'û' | 'ü' | 'ű' => 'u',
        c => c,
    };
    text.to_lowercase().chars().map(bare).collect()
}

/// The first line on a page that has every word of `wanted` (as `fold` gives it) in it, whichever
/// of their readings that is, from shortly before the first of them on.
pub fn find(page: &Words, wanted: &str) -> Option<String> {
    let wanted: Vec<&str> = wanted.split_whitespace().collect();
    page.told.iter().chain(&page.read).filter(|_| !wanted.is_empty()).find_map(|line| {
        let mut says: Vec<&str> = line.iter().map(|word| &*word[0]).collect();
        let mut first = line.len();
        for wanted in &wanted {
            let (at, reading) = line.iter().enumerate().find_map(|(at, word)| Some((at, word.iter().find(|reading| fold(reading).contains(wanted))?)))?;
            (says[at], first) = (reading, first.min(at));
        }
        let from = first.saturating_sub(3);
        Some(format!("{}{}", if from > 0 { "… " } else { "" }, says[from..].join(" ")))
    })
}

/// For `notes read`: strokes, and back.
pub fn spell<'a>(strokes: impl Iterator<Item = &'a Vec<(i32, i32)>>) -> String {
    strokes.map(|stroke| stroke.iter().map(|(x, y)| format!("{x},{y}")).collect::<Vec<_>>().join(" ") + "\n").collect()
}

pub fn unspell(text: &str) -> Vec<Ink> {
    let point = |point: &str| point.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
    text.lines().map(|line| line.split_whitespace().filter_map(point).collect()).filter(|stroke: &Ink| !stroke.is_empty()).collect()
}

/// The writing on `page`, whichever way up it was written on its Supernote.
// shortcut: a page of ours is read as held upright; try both ways when somebody writes lying.
fn ink(page: &Page, note: Option<&Notebook>) -> Vec<Ink> {
    let mut page = page.clone();
    let paper = note.zip(page.paper).filter(|(note, at)| *at < note.pages.len());
    if let (Some((note, at)), false) = (paper, page.taken) {
        crate::supernote::take(&mut page, note, at);
    }
    let lying = paper.is_some_and(|(note, at)| note.page_size(at).0 > note.page_size(at).1);
    let view = View { turns: !lying as u8, shrink: 1, at: (0, 0) };
    // Not the marker, which goes over words, nor white, which covers them.
    let strokes = page.layers.iter().filter(|layer| !layer.hidden).flat_map(|layer| &layer.strokes);
    strokes.filter(|stroke| stroke.pen != Pen::Marker && stroke.grey != 255 && !stroke.star).map(|stroke| stroke.points.iter().map(|&at| view.map(at)).map(|(x, y)| (x as f32, y as f32)).collect()).collect()
}

/// What a Supernote has read on `page`, if nothing was written on it here since.
fn told(page: &Page, note: Option<&Notebook>) -> Vec<Line> {
    let theirs = note.zip(page.paper).filter(|_| page.layers.iter().all(|layer| layer.strokes.is_empty()));
    theirs.and_then(|(note, at)| note.pages.get(at)).map_or(Vec::new(), |page| plain(&page.text()))
}

/// The folder right under the person's files that `file` is in, or else its own folder: where
/// the notebooks are that are searched together.
pub fn root(files: &Path, file: &Path) -> PathBuf {
    let top = file.strip_prefix(files).ok().and_then(|below| below.components().next()).map(|top| files.join(top));
    top.filter(|top| top != file).unwrap_or_else(|| file.parent().unwrap_or(Path::new("/")).to_path_buf())
}

/// Every notebook in `folder` and in the folders in it, by name.
pub fn notebooks(folder: &Path) -> Vec<PathBuf> {
    fn look(folder: &Path, deep: usize, found: &mut Vec<PathBuf>) {
        for entry in list(folder) {
            match entry {
                Entry::File(name) => found.push(folder.join(name)),
                Entry::Folder(name) if deep > 0 && !folder.join(&name).is_symlink() => look(&folder.join(name), deep - 1, found),
                Entry::Folder(_) => {}
            }
        }
    }
    let mut found = Vec::new();
    look(folder, 8, &mut found);
    found
}

/// The file in the folder `kept` for `notebook`: `X.note` and what was written on it here, `X.notes`,
/// are one.
// shortcut: a notebook that is renamed or moved is read anew, whole; look for its pages in all
// that is kept when that takes too long.
fn kept_as(kept: &Path, notebook: &Path) -> PathBuf {
    kept.join(format!("{:016x}", fingerprint(notebook.with_extension("").as_os_str().as_encoded_bytes())))
}

/// What tells whether a notebook has changed: when its files were written, and their lengths.
fn stamp(notebook: &Path) -> String {
    let one = |ending: &str| {
        let about = fs::metadata(notebook.with_extension(ending)).ok()?;
        Some(format!("{ending}{}-{}", about.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos(), about.len()))
    };
    [one("note"), one("notes")].into_iter().flatten().collect()
}

/// What a kept file holds: the notebook, its `stamp` when all of it had been read, its pages.
fn parse(text: &str) -> Option<(PathBuf, String, Vec<Words>)> {
    let mut lines = text.lines();
    let (KEPT, file, stamp) = (lines.next()?, lines.next()?.strip_prefix("file ")?, lines.next()?.strip_prefix("stamp ")?) else { return None };
    let mut pages: Vec<Words> = Vec::new();
    for line in lines {
        // A line's first letter says what it is; its words have tabs between them, their readings spaces.
        let words = || line[1..].split('\t').map(|word| word.split(' ').map(String::from).collect()).collect();
        match line.as_bytes().first()? {
            b'p' => pages.push(Words { key: line[1..].parse().ok()?, ..Words::default() }),
            b'r' => pages.last_mut()?.read.push(words()),
            b't' => pages.last_mut()?.told.push(words()),
            _ => return None,
        }
    }
    Some((file.into(), stamp.into(), pages))
}

/// The words of the pages of `notebook`, as far as they were read.
pub fn kept(kept: &Path, notebook: &Path) -> Vec<Words> {
    fs::read_to_string(kept_as(kept, notebook)).ok().and_then(|text| parse(&text)).map_or(Vec::new(), |kept| kept.2)
}

fn keep(kept: &Path, notebook: &Path, stamp: &str, pages: &[Words]) -> io::Result<()> {
    let mut text = format!("{KEPT}\nfile {}\nstamp {stamp}\n", notebook.display());
    for page in pages {
        text.push_str(&format!("p{}\n", page.key));
        for (kind, lines) in [('r', &page.read), ('t', &page.told)] {
            lines.iter().for_each(|line| text.push_str(&format!("{kind}{}\n", line.iter().map(|word| word.join(" ")).collect::<Vec<_>>().join("\t"))));
        }
    }
    let file = kept_as(kept, notebook);
    let part = file.with_extension("part");
    OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?.write_all(text.as_bytes())?;
    fs::rename(part, file)
}

/// The `key` of a page that a Supernote has read.
const THEIRS: u64 = 1;

/// A number that is another one for other ink; never 0 or `THEIRS`.
fn key(ink: &[Ink]) -> u64 {
    let points: Vec<u8> = ink.iter().flat_map(|stroke| stroke.iter().flat_map(|(x, y)| [x.to_le_bytes(), y.to_le_bytes()]).chain([[0xff; 4]])).flatten().collect();
    print(&points).max(2)
}

/// Brings what is `kept` (a folder) of `notebooks` up to date, one after the other; `read` reads the
/// lines of a page's ink. A page is kept as soon as it was read. If another program does this just
/// now, it is waited for: there is little left to do then.
pub fn update(kept: &Path, notebooks: &[PathBuf], read: &mut dyn FnMut(&[Ink]) -> Result<Vec<Line>, String>) -> Result<(), String> {
    let say = |e: io::Error| format!("{}: {e}", kept.display());
    fs::DirBuilder::new().recursive(true).mode(0o700).create(kept).map_err(say)?;
    let turn = File::create(kept.join("lock")).map_err(say)?;
    turn.lock().map_err(say)?;
    // Nothing is known to be gone while the person's files are not there at all (Android's storage).
    let files = crate::app::files();
    let gone = |notebook: &Path| !notebook.exists() && (files.is_dir() || !notebook.starts_with(&files));
    for file in fs::read_dir(kept).map_err(say)?.flatten().map(|entry| entry.path()) {
        let of = fs::read_to_string(&file).ok().and_then(|text| parse(&text));
        if of.is_some_and(|(notebook, ..)| gone(&notebook) || lock::locked(&notebook)) {
            fs::remove_file(&file).map_err(say)?;
        }
    }
    for notebook in notebooks {
        // Its name has to fit on a line.
        if lock::locked(notebook) || notebook.to_str().is_none_or(|name| name.contains('\n')) {
            continue;
        }
        let (now, old) = (stamp(notebook), fs::read_to_string(kept_as(kept, notebook)).ok().and_then(|text| parse(&text)));
        if old.as_ref().is_some_and(|old| old.1 == now) {
            continue;
        }
        let (book, note) = match load(notebook.clone()) {
            Ok((_, book, note)) => (book, note),
            Err(e) => {
                eprintln!("notes: {}: {e}", notebook.display());
                continue;
            }
        };
        let old = old.map_or(Vec::new(), |old| old.2);
        let mut left = Vec::new();
        let mut pages = Vec::new();
        for (at, page) in book.pages.iter().enumerate() {
            let mut told = told(page, note.as_ref());
            // A Supernote reads better than this: its text will do, for as long as it is there.
            let done = !told.is_empty();
            told.extend(page.marks.iter().filter_map(|mark| if let What::Keyword(words) = &mark.what { Some(plain(words)) } else { None }).flatten());
            let ink = ink(page, note.as_ref());
            let key = if done { THEIRS } else { key(&ink) };
            pages.push(match old.iter().find(|old| old.key == key) {
                _ if done || ink.is_empty() => Words { key, read: Vec::new(), told },
                Some(old) => Words { key, read: old.read.clone(), told },
                None => {
                    left.push((at, key, ink));
                    // Until it is read again, what it said before.
                    Words { key: 0, read: old.get(at).map_or(Vec::new(), |old| old.read.clone()), told }
                }
            });
        }
        for (at, key, ink) in left {
            pages[at].read = read(&ink)?;
            pages[at].key = key;
            keep(kept, notebook, "", &pages).map_err(say)?;
        }
        keep(kept, notebook, &now, &pages).map_err(say)?;
    }
    Ok(())
}

/// The text of all pages of `notebook`: what a Supernote has read on them, else what is `kept`, else
/// what `read` reads now; and what was typed. An empty line between two pages.
pub fn whole(kept: &Path, notebook: &Path, read: &mut dyn FnMut(&[Ink]) -> Result<Vec<Line>, String>) -> Result<String, String> {
    let (_, book, note) = load(notebook.to_path_buf())?;
    let known = self::kept(kept, notebook);
    let mut pages = Vec::new();
    for page in &book.pages {
        let mut lines = told(page, note.as_ref());
        let ink = ink(page, note.as_ref());
        if lines.is_empty() && !ink.is_empty() {
            let key = key(&ink);
            lines = match known.iter().find(|known| known.key == key) {
                Some(known) => known.read.clone(),
                None => read(&ink)?,
            };
        }
        let typed = page.marks.iter().filter_map(|mark| if let What::Text(_, words) = &mark.what { Some(words.replace('\n', " ")) } else { None });
        let all: Vec<String> = [text(&lines)].into_iter().filter(|text| !text.is_empty()).chain(typed).collect();
        if !all.is_empty() {
            pages.push(all.join("\n") + "\n");
        }
    }
    Ok(pages.join("\n"))
}
