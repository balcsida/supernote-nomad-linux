// SPDX-License-Identifier: Apache-2.0
//! Two-way sync of a folder here with the cloud's: what differs, what to do about it, doing it.
//!
//! `plan` knows nothing of Supernote: it compares three lists of checksums, the two sides now
//! and what they agreed on last time. `run` carries the plan out with `Cloud`'s calls (list,
//! download, upload, mkdir, delete, rename, relocate); another cloud would bring the same seven.
//!
//! What a run may never do: touch anything outside the folders it was given, lose a version of
//! a file, or delete a file that the state file does not show as synced and unchanged since.

use crate::cloud::{error, md5_of, plain, Cloud, Entry, Kind, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use std::{fs, io};

/// The end of the name a file has while it is being fetched.
const PART: &str = ".sncloud-part";
/// How the cloud refuses a file for its kind ("This file cannot be uploaded").
const NOT_TAKEN: &str = "E0324";
/// In `.sncloud`: the files the cloud refused at the last sync that could send, in the form of the state.
const REFUSED: &str = "refused.json";

/// Path (from the synced folder, with `/`) to checksum; a folder's checksum is empty.
pub type Sums = BTreeMap<String, String>;

#[derive(Debug, PartialEq, Clone)]
pub enum Step {
    /// Both sides agree: remember it. Changes nothing but the state.
    Record(String),
    /// Gone on both sides: forget it. Changes nothing but the state.
    Forget(String),
    MkdirHere(String),
    MkdirCloud(String),
    /// A file renamed or moved on the other side: the same done on this one, from, to.
    MoveHere(String, String),
    MoveCloud(String, String),
    Download(String),
    Upload(String),
    /// Changed on both sides: this side's version gets a new name, then both are on both sides.
    Conflict(String),
    /// Changed on both sides in a run that sends nothing: this side's version stays where it is.
    Wait(String),
    DeleteHere(String),
    DeleteCloud(String),
    RmdirHere(String),
    RmdirCloud(String),
}
use Step::*;

impl Step {
    /// The order of work: folders first, then moves, then content, deletions last.
    fn turn(&self) -> u8 {
        match self {
            Record(_) | Forget(_) => 0,
            MkdirHere(_) | MkdirCloud(_) => 1,
            MoveHere(..) | MoveCloud(..) => 2,
            Download(_) | Upload(_) | Conflict(_) | Wait(_) => 3,
            DeleteHere(_) | DeleteCloud(_) => 4,
            RmdirHere(_) | RmdirCloud(_) => 5,
        }
    }

    /// Whether the step changes something in the cloud.
    fn sends(&self) -> bool {
        matches!(self, MkdirCloud(_) | MoveCloud(..) | Upload(_) | DeleteCloud(_) | RmdirCloud(_))
    }

    fn path(&self) -> &str {
        match self {
            Record(path) | Forget(path) | MkdirHere(path) | MkdirCloud(path) | MoveHere(path, _) | MoveCloud(path, _) => path,
            Download(path) | Upload(path) | Conflict(path) | Wait(path) | DeleteHere(path) | DeleteCloud(path) | RmdirHere(path) | RmdirCloud(path) => path,
        }
    }

    /// The line that says what the step does; none for steps that change no file.
    fn line(&self) -> Option<String> {
        let word = match self {
            Record(_) | Forget(_) => return None,
            MoveHere(from, to) => return Some(format!("move-here {} -> {}", shown(from), shown(to))),
            MoveCloud(from, to) => return Some(format!("move-cloud {} -> {}", shown(from), shown(to))),
            MkdirHere(_) => "mkdir-here",
            MkdirCloud(_) => "mkdir-cloud",
            Download(_) => "download",
            Upload(_) => "upload",
            Conflict(_) => "conflict",
            Wait(_) => "waiting",
            DeleteHere(_) => "delete-here",
            DeleteCloud(_) => "delete-cloud",
            RmdirHere(_) => "rmdir-here",
            RmdirCloud(_) => "rmdir-cloud",
        };
        Some(format!("{word} {}", shown(self.path())))
    }
}

/// A path for a line of output: a name with a line break in it must not make two lines of it.
fn shown(path: &str) -> String {
    path.chars().map(|letter| if letter.is_control() { letter.escape_default().to_string() } else { letter.to_string() }).collect()
}

fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(parent, _)| parent)
}

fn name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// What brings `here` and `there` in line, given what they agreed on last time (`known`).
/// The caller leaves out paths that are a folder on one side and a file on the other.
pub fn plan(known: &Sums, here: &Sums, there: &Sums) -> Vec<Step> {
    let paths: BTreeSet<&String> = known.keys().chain(here.keys()).chain(there.keys()).collect();
    // Folders in which something stays.
    let mut kept: BTreeSet<&str> = BTreeSet::new();
    let mut steps = Vec::new();
    // Deepest first: a folder is decided once everything in it is.
    for path in paths.into_iter().rev() {
        let (was, own) = (known.get(path), path.clone());
        // A folder that was synced, is gone on one side and keeps nothing on the other, goes.
        // The folders at the top are the ones that were asked for: those are made, never removed.
        let gone = was.is_some_and(String::is_empty) && !kept.contains(path.as_str()) && parent(path).is_some();
        let step = match (here.get(path), there.get(path)) {
            (None, None) => Some(Forget(own)),
            (Some(h), Some(t)) if h == t => (was != Some(h)).then_some(Record(own)),
            (Some(h), Some(t)) if h.is_empty() || t.is_empty() => None,
            (Some(h), Some(_)) if was == Some(h) => Some(Download(own)),
            (Some(_), Some(t)) if was == Some(t) => Some(Upload(own)),
            (Some(_), Some(_)) => Some(Conflict(own)),
            (Some(h), None) if h.is_empty() => Some(if gone { RmdirHere(own) } else { MkdirCloud(own) }),
            // Deleted there only if unchanged here since; a new or changed file goes up.
            (Some(h), None) => Some(if was == Some(h) { DeleteHere(own) } else { Upload(own) }),
            (None, Some(t)) if t.is_empty() => Some(if gone { RmdirCloud(own) } else { MkdirHere(own) }),
            (None, Some(t)) => Some(if was == Some(t) { DeleteCloud(own) } else { Download(own) }),
        };
        if !matches!(step, Some(Forget(_) | DeleteHere(_) | DeleteCloud(_) | RmdirHere(_) | RmdirCloud(_))) {
            kept.extend(parent(path));
        }
        steps.extend(step);
    }
    // A file that went away on one side while its content came up under a new name there was
    // moved: the other side moves its own copy instead of fetching or sending the content again.
    let mut at = 0;
    while at < steps.len() {
        let twin = match &steps[at] {
            DeleteCloud(from) => steps.iter().position(|step| matches!(step, Upload(to) if !there.contains_key(to) && here[to] == known[from])),
            DeleteHere(from) => steps.iter().position(|step| matches!(step, Download(to) if !here.contains_key(to) && there[to] == known[from])),
            _ => None,
        };
        if let Some(twin) = twin {
            let (from, to) = (steps[at].path().to_string(), steps.remove(twin).path().to_string());
            at -= usize::from(twin < at);
            steps[at] = if matches!(steps[at], DeleteCloud(_)) { MoveCloud(from, to) } else { MoveHere(from, to) };
        }
        at += 1;
    }
    // Folders are made from the top down and removed from the bottom up.
    steps.sort_by(|a, b| a.turn().cmp(&b.turn()).then(if a.turn() == 5 { b.path().cmp(a.path()) } else { a.path().cmp(b.path()) }));
    steps
}

/// A file or folder as it was when both sides last agreed, or as it is here now.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    /// Empty for a folder.
    md5: String,
    size: u64,
    /// When it was last written, in nanoseconds: with the size, it spares reading the file again.
    mtime: u64,
}

type State = BTreeMap<String, Known>;

fn folder() -> Known {
    Known { md5: String::new(), size: 0, mtime: 0 }
}

/// Size and time of the file at `path`; none if nothing is there.
fn stat(path: &Path) -> io::Result<Option<(u64, u64)>> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(Some((found.len(), found.modified()?.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_nanos() as u64)))),
        Err(none) if none.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(other) => Err(other),
    }
}

/// Whether `path` is still as the scan saw it (`seen`): a file may change while a run is on.
fn same(path: &Path, seen: Option<&Known>) -> bool {
    stat(path).is_ok_and(|now| now == seen.map(|seen| (seen.size, seen.mtime)))
}

fn load(file: &Path) -> State {
    let Ok(text) = fs::read_to_string(file) else { return State::new() };
    let read = || -> Option<State> {
        let state: Value = serde_json::from_str(&text).ok()?;
        let entries = state["entries"].as_object().filter(|_| state["version"] == 1)?;
        let known = |entry: &Value| Some(Known { md5: entry["md5"].as_str()?.to_string(), size: entry["size"].as_u64()?, mtime: entry["mtime"].as_u64()? });
        entries.iter().map(|(path, entry)| Some((path.clone(), known(entry)?))).collect()
    };
    // Without the state nothing is known to have been synced: nothing gets deleted, files that
    // differ are both kept.
    read().unwrap_or_else(|| {
        eprintln!("sncloud: {} cannot be read: starting as if nothing had been synced yet", file.display());
        State::new()
    })
}

/// Writes `text` to `file` so that the file is either the old or the new one, never half of one.
pub fn replace(file: &Path, text: &str) -> io::Result<()> {
    let fresh = file.with_extension("new");
    fs::write(&fresh, text)?;
    fs::rename(fresh, file)
}

fn save(file: &Path, state: &State) -> io::Result<()> {
    let entries: serde_json::Map<String, Value> = state.iter().map(|(path, known)| (path.clone(), json!({ "md5": known.md5, "size": known.size, "mtime": known.mtime }))).collect();
    replace(file, &json!({ "version": 1, "entries": entries }).to_string())
}

/// Lists what is in the folder `at` here, into `here`. Hidden files, links and other things that
/// are neither file nor folder are never sent anywhere: a link could lead out of the folder.
fn scan(root: &Path, at: &str, known: &State, tidy: bool, here: &mut State, alone: &mut Vec<(String, &'static str)>) -> io::Result<()> {
    here.insert(at.to_string(), folder());
    for entry in fs::read_dir(root.join(at))? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(String::from) else {
            eprintln!("sncloud: {}: a name that is not text, left alone", entry.path().display());
            continue;
        };
        let (path, kind) = (format!("{at}/{name}"), entry.file_type()?);
        if name.starts_with('.') {
            // What an interrupted run left of a file it was fetching.
            if tidy && name.ends_with(PART) && kind.is_file() {
                fs::remove_file(entry.path())?;
            }
        } else if kind.is_dir() {
            scan(root, &path, known, tidy, here, alone)?;
        } else if kind.is_file() {
            let Some((size, mtime)) = stat(&entry.path())? else { continue };
            // shortcut: a file of the same size and time as at the last sync counts as unchanged without being read; read every file if a program ever rewrites notebooks while keeping both.
            let md5 = match known.get(&path) {
                Some(known) if (known.size, known.mtime) == (size, mtime) && !known.md5.is_empty() => known.md5.clone(),
                _ => md5_of(&entry.path())?,
            };
            here.insert(path, Known { md5, size, mtime });
        } else {
            alone.push((path, "neither a file nor a folder here"));
        }
    }
    Ok(())
}

/// For a file list: how each file under `root` stands since the last sync, as (mark, path). "synced" is as
/// the cloud has it; "local" a file the cloud takes none of; "waiting" new or changed here. Asks nobody
/// and reads no file: size and time decide. Only the folders that have been synced are looked at.
pub fn marks(root: &Path) -> Vec<(&'static str, String)> {
    let hidden = root.join(".sncloud");
    let (state, refused, mut marks) = (load(&hidden.join("state.json")), load(&hidden.join(REFUSED)), Vec::new());
    let mut folders: Vec<String> = state.keys().filter(|path| !path.contains('/')).cloned().collect();
    while let Some(at) = folders.pop() {
        let Ok(entries) = fs::read_dir(root.join(&at)) else { continue };
        for entry in entries.flatten() {
            let (Some(name), Ok(kind)) = (entry.file_name().to_str().map(String::from), entry.file_type()) else { continue };
            let path = format!("{at}/{name}");
            if name.starts_with('.') {
            } else if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let now = stat(&entry.path()).ok().flatten();
                let as_in = |list: &State| now.is_some() && list.get(&path).map(|known| (known.size, known.mtime)) == now;
                // Our own notebooks are known not to be taken, tried or not.
                let mark = if as_in(&state) { "synced" } else if as_in(&refused) || name.ends_with(".notes") { "local" } else { "waiting" };
                marks.push((mark, path));
            }
        }
    }
    marks.sort_by(|a, b| a.1.cmp(&b.1));
    marks
}

/// Lists what is in the cloud's folder `id`, into `there`. In the top folder only `wanted` counts.
// shortcut: every run asks for the list of every folder, one request each; listen to the cloud's feed of changes (sncloud-go describes it) when that takes too long or too much battery.
fn tree(cloud: &mut Cloud, id: &Value, at: &str, wanted: &[String], there: &mut BTreeMap<String, Entry>, alone: &mut Vec<(String, &'static str)>) -> Result<()> {
    let mut seen = BTreeSet::new();
    for entry in cloud.list(id)? {
        if entry.name.starts_with('.') || (at.is_empty() && !(entry.folder && wanted.contains(&entry.name))) {
            continue;
        }
        let path = if at.is_empty() { entry.name.clone() } else { format!("{at}/{}", entry.name) };
        if !plain(&entry.name) {
            eprintln!("sncloud: {path:?}: a name from the cloud that cannot be a file here, left alone");
        } else if !seen.insert(entry.name.clone()) {
            alone.push((path, "two entries of this name in the cloud"));
        } else if !entry.folder && entry.md5.is_empty() {
            alone.push((path, "the cloud gives no checksum for it"));
        } else {
            let (id, folder) = (entry.id.clone(), entry.folder);
            there.insert(path.clone(), entry);
            if folder {
                tree(cloud, &id, &path, wanted, there, alone)?;
            }
        }
    }
    Ok(())
}

/// A date for people, from seconds since 1970 (UTC, as the tablet may not know its time zone).
fn date(seconds: u64) -> String {
    // Days to a date: Howard Hinnant's civil_from_days.
    let (days, rest) = (seconds / 86_400 + 719_468, seconds % 86_400);
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    let year = year + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}.{:02}.{:02}", rest / 3_600, rest % 3_600 / 60, rest % 60)
}

/// The name under which this side's version of `path` is kept when both sides changed it.
fn renamed(root: &Path, path: &str, now: u64) -> String {
    let (stem, kind) = match name(path).rfind('.') {
        Some(dot) if dot > 0 => path.split_at(path.len() - name(path).len() + dot),
        _ => (path, ""),
    };
    let fresh = |count: u32| format!("{stem} (conflict from this device {}{}){kind}", date(now), if count > 0 { format!(" {count}") } else { String::new() });
    (0..).map(fresh).find(|fresh| !root.join(fresh).exists()).unwrap_or_default()
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// What a run did.
#[derive(Default)]
pub struct Counts {
    pub downloaded: u32,
    pub uploaded: u32,
    pub deleted_here: u32,
    pub deleted_cloud: u32,
    pub moved: u32,
    pub conflicts: u32,
    /// Files changed on both sides that a run which sends nothing left as they are.
    pub waiting: u32,
    /// Files the cloud takes none of (our own `.notes`, for one): they stay on this device.
    pub skipped: u32,
    pub failed: u32,
}

struct Run<'a> {
    cloud: &'a mut Cloud,
    root: &'a Path,
    state: State,
    here: State,
    there: BTreeMap<String, Entry>,
    /// The cloud's numbers of its folders, by path.
    ids: BTreeMap<String, Value>,
    /// What this run sent to the cloud, and as what the file was sent.
    sent: Vec<(String, Known)>,
}

impl Run<'_> {
    /// The cloud's number of the folder that `path` is in.
    fn folder_of(&self, path: &str) -> Result<Value> {
        match parent(path) {
            None => Ok(Cloud::top()),
            Some(parent) => Ok(self.ids.get(parent).ok_or("its folder is not in the cloud")?.clone()),
        }
    }

    /// Fetches the cloud's `path` to its place here, if what is there is still what `seen` says.
    fn fetch(&mut self, path: &str, seen: Option<&Known>) -> Result<()> {
        let (to, entry) = (self.root.join(path), &self.there[path]);
        let part = to.with_file_name(format!(".{}{PART}", name(path)));
        fs::create_dir_all(to.parent().ok_or("no folder for it")?)?;
        self.cloud.download(&entry.id, &part)?;
        // Only what the cloud says it has is kept: not half a file, not an error page.
        let (md5, unchanged) = (md5_of(&part)?, same(&to, seen));
        if md5 != entry.md5 || !unchanged {
            fs::remove_file(&part)?;
            return error(Kind::Other, if unchanged { "what came is not the file that the cloud lists" } else { "it changed here meanwhile; the next run deals with it" });
        }
        fs::File::open(&part)?.sync_all()?;
        fs::rename(&part, &to)?;
        let (size, mtime) = stat(&to)?.ok_or("it is gone again")?;
        self.state.insert(path.to_string(), Known { md5, size, mtime });
        Ok(())
    }

    /// Sends the file `path` here to the cloud. The state learns of it in `confirm`.
    fn send(&mut self, path: &str, seen: &Known) -> Result<()> {
        let (file, folder) = (self.root.join(path), self.folder_of(path)?);
        if !same(&file, Some(seen)) {
            return error(Kind::Other, "it changed here meanwhile; the next run deals with it");
        }
        // shortcut: a changed file is deleted in the cloud and sent anew, so each old version lands in the cloud's recycle bin; send over it once someone has seen what the cloud does with a second file of a name.
        if let Some(old) = self.there.get(path) {
            self.cloud.delete(&old.parent, &old.id)?;
        }
        self.cloud.upload(&folder, name(path), &file, &seen.md5, seen.size, || same(&file, Some(seen)))?;
        self.sent.push((path.to_string(), seen.clone()));
        Ok(())
    }

    /// Remembers what was sent, once the cloud lists it: the state only holds what was seen on
    /// both sides. Returns how many files the cloud does not show as they were sent.
    fn confirm(&mut self) -> Result<u32> {
        let (mut lists, mut missing) = (BTreeMap::new(), 0);
        for (path, seen) in std::mem::take(&mut self.sent) {
            let folder = parent(&path).map(String::from);
            if !lists.contains_key(&folder) {
                let id = self.folder_of(&path)?;
                lists.insert(folder.clone(), self.cloud.list(&id)?);
            }
            let mut listed = lists[&folder].iter().filter(|entry| entry.name == name(&path));
            match (listed.next(), listed.next()) {
                (Some(entry), None) if entry.md5 == seen.md5 && !entry.folder => {
                    // If it changed here since, the next run finds that out by itself.
                    self.state.insert(path, seen);
                }
                _ => {
                    missing += 1;
                    eprintln!("sncloud: {}: sent, but the cloud does not list it as it was sent", shown(&path));
                }
            }
        }
        Ok(missing)
    }

    /// Does one step; says whether anything was done.
    fn act(&mut self, step: &Step, counts: &mut Counts) -> Result<bool> {
        let root = self.root;
        let changed = || error(Kind::Other, "it changed here meanwhile; the next run deals with it");
        match step {
            Record(path) => drop(self.state.insert(path.clone(), self.here[path].clone())),
            Forget(path) => drop(self.state.remove(path)),
            MkdirHere(path) => {
                fs::create_dir_all(root.join(path))?;
                self.state.insert(path.clone(), folder());
            }
            MkdirCloud(path) => {
                let above = self.folder_of(path)?;
                let id = self.cloud.mkdir(&above, name(path))?;
                self.ids.insert(path.clone(), id);
                self.state.insert(path.clone(), folder());
            }
            MoveHere(from, to) => {
                let (old, new, seen) = (root.join(from), root.join(to), self.here[from].clone());
                if !same(&old, Some(&seen)) || !same(&new, None) {
                    return changed();
                }
                fs::create_dir_all(new.parent().ok_or("no folder for it")?)?;
                fs::rename(old, new)?;
                self.state.remove(from);
                self.state.insert(to.clone(), seen);
                counts.moved += 1;
            }
            MoveCloud(from, to) => {
                let (entry, folder) = (self.there[from].clone(), self.folder_of(to)?);
                // shortcut: two calls when both name and folder change; a run cut between them leaves the file under its new name in the old folder, and the next run treats that as a new file.
                if name(from) != name(to) {
                    self.cloud.rename(&entry.id, name(to))?;
                }
                if parent(from) != parent(to) {
                    self.cloud.relocate(&entry.id, &entry.parent, &folder)?;
                }
                self.state.remove(from);
                self.sent.push((to.clone(), self.here[to].clone()));
                counts.moved += 1;
            }
            Download(path) => {
                let seen = self.here.get(path).cloned();
                self.fetch(path, seen.as_ref())?;
                counts.downloaded += 1;
            }
            Upload(path) => {
                let seen = self.here[path].clone();
                self.send(path, &seen)?;
                counts.uploaded += 1;
            }
            Conflict(path) => {
                let (seen, copy) = (self.here[path].clone(), renamed(root, path, now()));
                if !same(&root.join(path), Some(&seen)) {
                    return changed();
                }
                // This side's version steps aside, the cloud's takes the name, and the cloud gets this side's too.
                fs::rename(root.join(path), root.join(&copy))?;
                counts.conflicts += 1;
                self.fetch(path, None)?;
                let folder = self.folder_of(&copy)?;
                self.cloud.upload(&folder, name(&copy), &root.join(&copy), &seen.md5, seen.size, || same(&root.join(&copy), Some(&seen)))?;
                self.sent.push((copy, seen));
            }
            Wait(_) => counts.waiting += 1,
            DeleteHere(path) => {
                // Not gone for good: the cloud is not the only one that can be wrong.
                let (file, bin) = (root.join(path), root.join(".sncloud/trash").join(path));
                if !same(&file, self.here.get(path)) {
                    return changed();
                }
                // shortcut: the trash is never emptied, add an age limit when it takes too much of the tablet's storage.
                fs::create_dir_all(bin.parent().ok_or("no folder for it")?)?;
                fs::rename(file, bin)?;
                self.state.remove(path);
                counts.deleted_here += 1;
            }
            DeleteCloud(path) => {
                let entry = &self.there[path];
                self.cloud.delete(&entry.parent, &entry.id)?;
                self.state.remove(path);
                counts.deleted_cloud += 1;
            }
            RmdirHere(path) => {
                self.state.remove(path);
                // Only an empty folder goes; one with hidden files in it stays, and comes back in the cloud.
                return Ok(fs::remove_dir(root.join(path)).is_ok());
            }
            RmdirCloud(path) => {
                self.state.remove(path);
                let entry = self.there[path].clone();
                // Something may have been put into it since it was listed.
                if !self.cloud.list(&entry.id)?.is_empty() {
                    return Ok(false);
                }
                self.cloud.delete(&entry.parent, &entry.id)?;
            }
        }
        Ok(true)
    }
}

/// Brings the folders `folders` of `root` and of the cloud in line. With `dry`, only says how.
pub fn run(cloud: &mut Cloud, root: &Path, folders: &[String], dry: bool, allow_deletes: bool, counts: &mut Counts) -> Result<()> {
    let hidden = root.join(".sncloud");
    // Held until the run is over, also when the run is killed.
    let _lock = match dry {
        true => None,
        false => {
            fs::create_dir_all(&hidden)?;
            let lock = fs::File::create(hidden.join("lock"))?;
            if lock.try_lock().is_err() {
                return error(Kind::Other, "another sync of this folder is running");
            }
            Some(lock)
        }
    };
    let state = load(&hidden.join("state.json"));
    let (mut here, mut there, mut alone) = (State::new(), BTreeMap::new(), Vec::new());
    for folder in folders {
        match fs::symlink_metadata(root.join(folder)) {
            Ok(found) if found.is_dir() => scan(root, folder, &state, !dry, &mut here, &mut alone)?,
            Ok(_) => alone.push((folder.clone(), "neither a file nor a folder here")),
            Err(none) if none.kind() == io::ErrorKind::NotFound => {}
            Err(other) => return Err(other.into()),
        }
    }
    tree(cloud, &Cloud::top(), "", folders, &mut there, &mut alone)?;
    for (path, found) in &here {
        if there.get(path).is_some_and(|entry| entry.folder != found.md5.is_empty()) {
            alone.push((path.clone(), "a folder on one side and a file on the other"));
        }
    }
    // What cannot be compared is not touched, and neither is anything inside it.
    for (path, why) in &alone {
        eprintln!("sncloud: {}: {why}, left alone", shown(path));
    }
    let apart = |path: &String| alone.iter().any(|(alone, _)| path == alone || path.starts_with(&format!("{alone}/")));
    here.retain(|path, _| !apart(path));
    there.retain(|path, _| !apart(path));

    let sums = |state: &State| -> Sums { state.iter().map(|(path, known)| (path.clone(), known.md5.clone())).collect() };
    let far: Sums = there.iter().map(|(path, entry)| (path.clone(), if entry.folder { String::new() } else { entry.md5.clone() })).collect();
    let mut steps = plan(&sums(&state), &sums(&here), &far);
    // Download only: what would change the cloud is left for a later run in both directions.
    // So is a file changed on both sides: Android sends the same file from this tablet, so the cloud's
    // version is mostly an older one of ours, which must not take the name from the newest.
    if cloud.read_only {
        steps.retain(|step| !step.sends());
        steps.iter_mut().for_each(|step| if let Conflict(path) = step { *step = Wait(std::mem::take(path)) });
    }
    if dry {
        steps.iter().filter_map(Step::line).for_each(|line| println!("{line}"));
    }
    // A list from the cloud that is wrong, or a folder here that is not the one it was, would
    // look like many files deleted: that many are deleted only on the user's word.
    let (deletes, files) = (steps.iter().filter(|step| step.turn() == 4).count(), state.values().filter(|known| !known.md5.is_empty()).count());
    if !allow_deletes && deletes > 10 && deletes * 2 > files {
        return error(Kind::Other, format!("{deletes} of the {files} synced files would be deleted: nothing was done; if that is what you want, run it once with --allow-deletes"));
    }
    if dry {
        return Ok(());
    }

    let ids = there.iter().filter(|(_, entry)| entry.folder).map(|(path, entry)| (path.clone(), entry.id.clone())).collect();
    let mut run = Run { cloud, root, state, here, there, ids, sent: Vec::new() };
    let mut result = Ok(());
    // Which files the cloud would not take, as they were then: `marks` tells them from files that wait.
    let mut refused = State::new();
    for step in &steps {
        match run.act(step, counts) {
            Ok(done) => step.line().filter(|_| done).into_iter().for_each(|line| println!("{line}")),
            // The real cloud takes only kinds of file it knows (seen 2026-12-25: .note .mark .pdf .epub .txt
            // .png .jpg .docx .zip yes; .notes .json .bin and names without an ending no). That is no failure.
            // shortcut: such a file is offered again at every sync, one request each; remember them if that gets slow.
            Err(one) if one.kind == Kind::Other && matches!(step, Step::Upload(_)) && one.text.contains(NOT_TAKEN) => {
                counts.skipped += 1;
                if let Ok(Some((size, mtime))) = stat(&root.join(step.path())) {
                    refused.insert(step.path().to_string(), Known { md5: String::new(), size, mtime });
                }
                eprintln!("sncloud: {}: the cloud takes no files of this kind; it stays on this device", shown(step.path()));
            }
            Err(one) if one.kind == Kind::Other => {
                counts.failed += 1;
                eprintln!("sncloud: {}: {one}", shown(step.path()));
            }
            // Without the cloud the rest of the plan cannot be done either.
            Err(all) => {
                result = Err(all);
                break;
            }
        }
    }
    if result.is_ok() {
        result = run.confirm().map(|missing| counts.failed += missing);
    }
    save(&hidden.join("state.json"), &run.state)?;
    if !run.cloud.read_only {
        save(&hidden.join(REFUSED), &refused)?;
    }
    result
}

#[cfg(test)]
fn sums(of: &[(&str, &str)]) -> Sums {
    of.iter().map(|(path, md5)| (path.to_string(), md5.to_string())).collect()
}

#[test]
fn a_file_goes_where_it_is_missing_or_older() {
    let s = |path: &str| path.to_string();
    // Never synced: each side gets what the other has; equal files are only remembered.
    let (here, there) = (sums(&[("N", ""), ("N/a", "1"), ("N/same", "5")]), sums(&[("N", ""), ("N/b", "2"), ("N/same", "5")]));
    assert_eq!(plan(&sums(&[]), &here, &there), [Record(s("N")), Record(s("N/same")), Upload(s("N/a")), Download(s("N/b"))]);
    // Synced, then changed on one side.
    let known = sums(&[("N", ""), ("N/a", "1"), ("N/b", "2")]);
    assert_eq!(plan(&known, &sums(&[("N", ""), ("N/a", "9"), ("N/b", "2")]), &known), [Upload(s("N/a"))]);
    assert_eq!(plan(&known, &known, &sums(&[("N", ""), ("N/a", "1"), ("N/b", "9")])), [Download(s("N/b"))]);
    assert_eq!(plan(&known, &known, &known), []);
}

#[test]
fn no_version_is_lost() {
    let s = |path: &str| path.to_string();
    let known = sums(&[("N", ""), ("N/a", "1")]);
    // Changed on both sides, or never synced and different: both are kept.
    assert_eq!(plan(&known, &sums(&[("N", ""), ("N/a", "2")]), &sums(&[("N", ""), ("N/a", "3")])), [Conflict(s("N/a"))]);
    assert_eq!(plan(&sums(&[]), &sums(&[("N", ""), ("N/a", "2")]), &sums(&[("N", ""), ("N/a", "3")])), [Record(s("N")), Conflict(s("N/a"))]);
    // Changed on both sides to the same content: nothing to do but remember.
    assert_eq!(plan(&known, &sums(&[("N", ""), ("N/a", "2")]), &sums(&[("N", ""), ("N/a", "2")])), [Record(s("N/a"))]);
    // Changed on one side and deleted on the other: the change wins.
    assert_eq!(plan(&known, &sums(&[("N", ""), ("N/a", "2")]), &sums(&[("N", "")])), [Upload(s("N/a"))]);
    assert_eq!(plan(&known, &sums(&[("N", "")]), &sums(&[("N", ""), ("N/a", "3")])), [Download(s("N/a"))]);
}

#[test]
fn a_deletion_needs_proof() {
    let s = |path: &str| path.to_string();
    let (known, without) = (sums(&[("N", ""), ("N/a", "1")]), sums(&[("N", "")]));
    assert_eq!(plan(&known, &without, &known), [DeleteCloud(s("N/a"))]);
    assert_eq!(plan(&known, &known, &without), [DeleteHere(s("N/a"))]);
    assert_eq!(plan(&known, &without, &without), [Forget(s("N/a"))]);
    // Without the state, a file on one side only is new, not deleted on the other.
    assert_eq!(plan(&sums(&[]), &without, &known), [Record(s("N")), Download(s("N/a"))]);
    assert_eq!(plan(&sums(&[]), &known, &without), [Record(s("N")), Upload(s("N/a"))]);
    // A state that knows another content proves nothing about this one.
    assert_eq!(plan(&sums(&[("N", ""), ("N/a", "0")]), &known, &without), [Upload(s("N/a"))]);
}

#[test]
fn folders_come_and_go_with_what_is_in_them() {
    let s = |path: &str| path.to_string();
    let top = sums(&[("N", "")]);
    let full = sums(&[("N", ""), ("N/d", ""), ("N/d/e", ""), ("N/d/e/a", "1")]);
    // New on one side: made on the other, from the top down.
    assert_eq!(plan(&top, &full, &top), [MkdirCloud(s("N/d")), MkdirCloud(s("N/d/e")), Upload(s("N/d/e/a"))]);
    assert_eq!(plan(&top, &top, &full), [MkdirHere(s("N/d")), MkdirHere(s("N/d/e")), Download(s("N/d/e/a"))]);
    // Synced and then deleted on one side: removed on the other, from the bottom up.
    assert_eq!(plan(&full, &top, &full), [DeleteCloud(s("N/d/e/a")), RmdirCloud(s("N/d/e")), RmdirCloud(s("N/d"))]);
    assert_eq!(plan(&full, &full, &top), [DeleteHere(s("N/d/e/a")), RmdirHere(s("N/d/e")), RmdirHere(s("N/d"))]);
    // Deleted in the cloud while a new file was put into it here: the folder is made again for
    // the new file, and only the file that was synced goes.
    let more = sums(&[("N", ""), ("N/d", ""), ("N/d/e", ""), ("N/d/e/a", "1"), ("N/d/e/new", "7")]);
    assert_eq!(plan(&full, &more, &top), [MkdirCloud(s("N/d")), MkdirCloud(s("N/d/e")), Upload(s("N/d/e/new")), DeleteHere(s("N/d/e/a"))]);
    // The folders at the top stay, whatever happened to them on one side.
    assert_eq!(plan(&top, &sums(&[]), &top), [MkdirHere(s("N"))]);
    assert_eq!(plan(&top, &top, &sums(&[])), [MkdirCloud(s("N"))]);
    // A folder on one side and a file on the other is not for `plan` to solve.
    assert_eq!(plan(&top, &sums(&[("N", ""), ("N/x", "")]), &sums(&[("N", ""), ("N/x", "1")])), []);
}

#[test]
fn a_moved_file_is_moved_not_sent_again() {
    let s = |path: &str| path.to_string();
    let known = sums(&[("N", ""), ("N/a", "1"), ("N/b", "2")]);
    let moved = sums(&[("N", ""), ("N/d", ""), ("N/d/c", "1"), ("N/b", "2")]);
    assert_eq!(plan(&known, &moved, &known), [MkdirCloud(s("N/d")), MoveCloud(s("N/a"), s("N/d/c"))]);
    assert_eq!(plan(&known, &known, &moved), [MkdirHere(s("N/d")), MoveHere(s("N/a"), s("N/d/c"))]);
    // Moved here and changed in the cloud: not the same file any more, so both stay.
    let changed = sums(&[("N", ""), ("N/a", "9"), ("N/b", "2")]);
    assert_eq!(plan(&known, &moved, &changed), [MkdirCloud(s("N/d")), Download(s("N/a")), Upload(s("N/d/c"))]);
    // Two files of one content, both moved: each is moved once.
    let (two, both) = (sums(&[("N", ""), ("N/a", "1"), ("N/b", "1")]), sums(&[("N", ""), ("N/x", "1"), ("N/y", "1")]));
    assert_eq!(plan(&two, &both, &two), [MoveCloud(s("N/a"), s("N/x")), MoveCloud(s("N/b"), s("N/y"))]);
}

#[test]
fn names_and_dates() {
    assert_eq!(date(1_798_200_000), "2026-12-25 12.00.00");
    assert_eq!((date(0), date(951_782_399), date(4_107_542_400)), ("1970-01-01 00.00.00".into(), "2000-02-28 23.59.59".into(), "2100-03-01 00.00.00".into()));
    let nowhere = Path::new("/nonexistent");
    assert_eq!(renamed(nowhere, "Note/a.b.note", 1_798_200_000), "Note/a.b (conflict from this device 2026-12-25 12.00.00).note");
    assert_eq!(renamed(nowhere, "Note/x.d/.hidden", 0), "Note/x.d/.hidden (conflict from this device 1970-01-01 00.00.00)");
    assert_eq!(renamed(nowhere, "Note/plain", 0), "Note/plain (conflict from this device 1970-01-01 00.00.00)");
    assert_eq!((parent("a/b/c"), parent("a"), name("a/b/c"), name("a")), (Some("a/b"), None, "c", "a"));
}
