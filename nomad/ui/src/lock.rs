// SPDX-License-Identifier: Apache-2.0
//! What the Supernote software has locked with a password stays shut in this system too.
//!
//! That software keeps its locks to itself. Nothing in a notebook's file says that it is
//! locked, and its pages lie in the file as plain as any other's; which files and folders are
//! locked is in that software's own data, beside its storage on Android's data partition.
//! Ratta's help page says as much: a file's lock does not go with it to another device.
//!
//! Its lists are read where they lie: for the storage `media/0`, every
//! `data/*/databases/file_manage.db` next to `media`, an SQLite database each, of which the
//! table `encryption_file` has a row for each locked thing, with the path the Supernote
//! software knows it by. What any of them names is locked, and all that is in it. They are
//! only read, with their logs (`sqlite`), and read again when one of them has changed.
//!
//! Beside them there is a list of this system's own, kept by hand, for what those lists do
//! not say: a file `.locked` in a folder, a line for each thing below that folder that is
//! locked, a file or a folder with all that is in it. A line is the path from the list's
//! folder down, or the path the Supernote software knows the thing by, for a list in the
//! folder that is that software's storage:
//!
//! ```text
//! Note/Diary.note
//! /storage/emulated/0/Document/Private
//! ```
//!
//! Every program asks [`locked`] before it reads a file, draws a picture of it or tells
//! anything of what is in it, and [`guards`] before it renames, moves, copies or deletes
//! (the list goes by names, so a locked file under another name would be an open one).
//! What was written here on a locked Supernote notebook (`X.notes` beside `X.note`) is locked
//! with it. A list that is there but cannot be read locks everything below its folder, and
//! one of the Supernote software's that cannot be read locks everything in its storage.
//!
//! That software has one password for all its locks, and [`password`] reads it where it lies:
//! in the data of its settings program, `data/com.ratta.settings` next to `media`, the table
//! `t_varchar` of `databases/settings.db` has it under the name `file_lock_password`. Since a
//! firmware of 2026 it is encrypted there: `v1$`, then in base64 a nonce of 12 bytes and what
//! AES-256-GCM made of the password, with the 32 bytes of `files/secure_field.key` as the key.
//! Before that it stood there as it is. Notebooks are opened with it (`notes` asks for it);
//! for a folder or a document nothing asks yet, so those stay shut.
//!
//! This keeps a locked file shut in the tablet's own programs, and no more than that: the
//! file is not encrypted, here or in the Supernote software, so a shell, a cable or another
//! program reads it all the same.

use crate::sqlite;
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

/// The name of the list of what is locked below the folder it lies in.
pub const LIST: &str = ".locked";
/// What the Supernote software calls its storage: a path of its own lists that starts so
/// counts from the storage, and a line of a `.locked` from the list's folder.
const THEIRS: [&str; 2] = ["/storage/emulated/0/", "/sdcard/"];

/// The bytes behind base64 `text`.
fn unbase64(text: &str) -> Option<Vec<u8>> {
    const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let sixes: Vec<u32> = text.trim_end_matches('=').chars().map(|letter| LETTERS.find(letter).map(|at| at as u32)).collect::<Option<_>>()?;
    Some(sixes.chunks(4).flat_map(|four| {
        let bits = four.iter().fold(0, |bits, six| bits << 6 | six) << (6 * (4 - four.len()));
        bits.to_be_bytes().into_iter().skip(1).take(four.len() - 1)
    }).collect())
}

/// `path` with its links and dots resolved, as far up as it is there.
fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| match (path.parent(), path.file_name()) {
        (Some(folder), Some(name)) if !folder.as_os_str().is_empty() => real(folder).join(name),
        _ => path.to_path_buf(),
    })
}

/// Android's storage takes capitals and small letters for the same, so the lists do too.
fn small(path: &Path) -> PathBuf {
    path.to_string_lossy().to_lowercase().into()
}

/// Whether nothing is there to read, which is not the same as something that cannot be read.
fn absent(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// When a file was changed and how long it is; nothing if it is not there.
type Stamp = Option<(Option<SystemTime>, u64)>;

/// The Supernote software's own lists for one storage, as they were read last.
struct Theirs {
    /// The databases that are there, each with its log (which need not be there).
    lists: Vec<[PathBuf; 2]>,
    /// What each of those files was like before they were read.
    seen: Vec<[Stamp; 2]>,
    /// What they lock, as whole paths in small letters; `None`: they cannot be read, so everything.
    lines: Option<Vec<PathBuf>>,
}

/// What was read for each storage that was asked about. Every look at a folder asks for each
/// thing in it, so the lists are kept and only looked at for a change: they change while
/// Android runs, which is never while this does.
static READ: Mutex<BTreeMap<PathBuf, Theirs>> = Mutex::new(BTreeMap::new());

/// What is in `columns` of a table in one of the Supernote software's databases, row by row;
/// no rows if the database is not there.
fn rows<const N: usize>(main: &Path, log: &Path, table: &str, columns: [&str; N]) -> Result<Vec<[Option<String>; N]>, String> {
    let read = |file: &Path| match fs::read(file) {
        Err(e) if absent(&e) => Ok(None),
        read => read.map(Some).map_err(|e| e.to_string()),
    };
    let Some(main) = read(main)? else { return Ok(Vec::new()) };
    Ok(sqlite::texts(&main, &read(log)?.unwrap_or_default(), table, columns)?)
}

/// The password that the Supernote software locks with, for what lies at `path` in its
/// storage. `None`: none is set there, or it cannot be read; then what is locked stays shut,
/// for there is nothing to hold a typed password against.
pub fn password(path: &Path) -> Option<String> {
    let path = real(path);
    let settings = path.ancestors().find(|folder| folder.ends_with("media/0"))?.join("../../data/com.ratta.settings");
    secret(&settings).unwrap_or_else(|fault| {
        eprintln!("lock: {}: {fault}", settings.display());
        None
    })
}

/// The password in the data of the Supernote software's `settings`, if one is set.
fn secret(settings: &Path) -> Result<Option<String>, String> {
    let main = settings.join("databases/settings.db");
    let mut all = rows(&main, &main.with_extension("db-wal"), "t_varchar", ["name", "value"])?.into_iter();
    let value = all.find_map(|[name, value]| value.filter(|_| name.as_deref() == Some("file_lock_password")));
    let Some(value) = value.filter(|value| !value.is_empty()) else { return Ok(None) };
    let Some(sealed) = value.strip_prefix("v1$") else { return Ok(Some(value)) };
    let sealed = unbase64(sealed).ok_or("a password that is not base64")?;
    let (nonce, sealed) = sealed.split_first_chunk::<12>().ok_or("a password that is cut short")?;
    let key = fs::read(settings.join("files/secure_field.key")).map_err(|e| format!("its key: {e}"))?;
    let key = Aes256Gcm::new_from_slice(&key).map_err(|_| "a key of another length")?;
    let plain = key.decrypt(nonce.into(), sealed).map_err(|_| "a password that its key does not open")?;
    String::from_utf8(plain).map(Some).map_err(|_| "a password that is not text".into())
}

impl Theirs {
    /// Finds the lists for `storage` (`media/0` on Android's data partition): one in the
    /// data of each of Android's programs that has one, in `data` beside `media`.
    // shortcut: which programs have a list is looked up once in a program's life, for it
    // takes a look into the folder of every program on Android. A list that a program gets
    // later (it can, only under Android) is seen at the next start of the program that asks.
    fn find(storage: &Path) -> Self {
        let data = storage.join("../../data");
        let programs = fs::read_dir(&data).and_then(|programs| programs.map(|program| Ok(program?.path())).collect::<io::Result<Vec<_>>>());
        let (lists, lines) = match programs {
            Ok(programs) => {
                let lists = programs.iter().map(|program| program.join("databases/file_manage.db")).filter(|list| list.try_exists().unwrap_or(true));
                (lists.map(|list| [list.clone(), list.with_extension("db-wal")]).collect(), Some(Vec::new()))
            }
            Err(e) if absent(&e) => (Vec::new(), Some(Vec::new())),
            Err(e) => {
                eprintln!("lock: {}: {e}", data.display());
                (Vec::new(), None)
            }
        };
        Self { lists, seen: Vec::new(), lines }
    }

    /// What the lists lock in `storage`, as whole paths in small letters; `None` if one of
    /// them cannot be read, or names something by a path that is not known for any storage.
    fn read(&self, storage: &Path) -> Option<Vec<PathBuf>> {
        let mut lines = Vec::new();
        for [list, log] in &self.lists {
            let named = rows(list, log, "encryption_file", ["path"]).map_err(|e| eprintln!("lock: {}: {e}", list.display())).ok()?;
            for path in named.into_iter().flatten().flatten() {
                match THEIRS.iter().find_map(|theirs| path.strip_prefix(theirs)) {
                    Some(below) => lines.push(small(&storage.join(below.trim_start_matches('/')))),
                    // shortcut: what is in another storage (a memory card) is left out, for no
                    // program here shows a card. Give it a line when one does.
                    None if path.starts_with("/storage/") => {}
                    None => {
                        eprintln!("lock: {}: a path that is in no storage", list.display());
                        return None;
                    }
                }
            }
        }
        Some(lines)
    }

    /// Reads the lists again if a file of theirs is not as it was before they were read last.
    fn refresh(&mut self, storage: &Path) {
        let look = |file: &PathBuf| -> Stamp { fs::metadata(file).ok().map(|about| (about.modified().ok(), about.len())) };
        let seen: Vec<_> = self.lists.iter().map(|files| files.each_ref().map(look)).collect();
        if seen != self.seen {
            self.seen = seen;
            self.lines = self.read(storage);
        }
    }
}

/// Whether `folder` is the Supernote software's storage and one of that software's own lists
/// has a line that `hit` says yes to. Lists that cannot be read have such a line.
fn theirs(folder: &Path, hit: &impl Fn(&Path) -> bool) -> bool {
    if !folder.ends_with("media/0") {
        return false;
    }
    let mut read = READ.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !read.contains_key(folder) {
        read.insert(folder.to_path_buf(), Theirs::find(folder));
    }
    let theirs = read.get_mut(folder).expect("it was just put there");
    theirs.refresh(folder);
    theirs.lines.as_ref().is_none_or(|lines| lines.iter().any(|line| hit(line)))
}

/// Whether a list in a folder above `path` has a line that `hit` says yes to, the line as a
/// whole path in small letters. A list that cannot be read has such a line.
fn listed(path: &Path, hit: impl Fn(&Path) -> bool) -> bool {
    path.ancestors().skip(1).any(|folder| {
        theirs(folder, &hit) || match fs::read_to_string(folder.join(LIST)) {
            Ok(list) => list.lines().map(str::trim).filter(|line| !line.is_empty()).any(|line| {
                let below = THEIRS.iter().find_map(|theirs| line.strip_prefix(theirs)).unwrap_or(line);
                hit(&small(&folder.join(below.trim_start_matches('/'))))
            }),
            Err(e) => !absent(&e),
        }
    })
}

/// Whether the file or folder at `path` is locked: it is listed, or a folder it is in is, or
/// it is what was written here on a listed Supernote notebook.
pub fn locked(path: &Path) -> bool {
    let path = real(path);
    let asked = small(&path);
    let note = path.extension().is_some_and(|ending| ending == "notes").then(|| small(&path.with_extension("note")));
    listed(&path, |line| asked.starts_with(line) || note.as_ref().is_some_and(|note| note.starts_with(line)))
}

/// Whether `path` is to stay as it is and where it is: it is locked, or it is a folder with
/// something listed in it.
// shortcut: a list that lies inside the folder is not looked for (it goes where the folder
// goes, so a rename or a move keeps its locks; a delete takes what it lists along). Look into
// the folder when lists are kept anywhere but at the top of the storage.
pub fn guards(path: &Path) -> bool {
    let path = real(path);
    let asked = small(&path);
    locked(&path) || listed(&path, |line| line.starts_with(&asked))
}

/// What a program says when something locked was to be opened. The same words everywhere.
pub fn shut(name: &str) -> String {
    format!("“{name}” is locked with a password. It can only be opened in the Supernote software.")
}

/// What a program says when something locked was to be renamed, moved, copied or deleted.
pub fn kept(name: &str) -> String {
    format!("“{name}” is locked, or something in it is. Unlock it in the Supernote software first.")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of our own with these files in it, empty ones.
    fn storage(test: &str, files: &[&str]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ui-lock-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for file in files {
            fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            fs::write(root.join(file), "").unwrap();
        }
        root
    }

    #[test]
    fn nothing_is_locked_without_a_list() {
        let root = storage("none", &["Note/Diary.note"]);
        assert!(!locked(&root.join("Note/Diary.note")) && !locked(&root.join("Note")) && !guards(&root.join("Note")));
        // An empty list locks nothing either.
        fs::write(root.join(LIST), "\n  \n").unwrap();
        assert!(!locked(&root.join("Note/Diary.note")) && !guards(&root));
    }

    #[test]
    fn what_the_list_names_is_locked_and_what_is_in_it() {
        let root = storage("named", &["Note/Diary.note", "Note/Diary.notes", "Note/Diary 2.note", "Note/Open.notes", "Document/Private/Letter.pdf", "Document/Other.pdf"]);
        fs::write(root.join(LIST), "Note/Diary.note\r\n/storage/emulated/0/Document/Private/\n").unwrap();
        // The notebook, and what was written on it here; not its neighbours, whose names begin alike.
        assert!(locked(&root.join("Note/Diary.note")) && locked(&root.join("Note/Diary.notes")));
        assert!(!locked(&root.join("Note/Diary 2.note")) && !locked(&root.join("Note/Open.notes")) && !locked(&root.join("Note")));
        // A folder, by the name the Supernote software has for it, with what is in it; even what is not there yet.
        assert!(locked(&root.join("Document/Private")) && locked(&root.join("Document/Private/Letter.pdf")) && locked(&root.join("Document/Private/New/Page.note")));
        assert!(!locked(&root.join("Document/Other.pdf")) && !locked(&root.join("Document")));
        // Folders with something locked in them stay where they are; the others may go.
        assert!(guards(&root.join("Note")) && guards(&root.join("Document")) && guards(&root.join("Note/Diary.note")));
        assert!(!guards(&root.join("Note/Open.notes")) && !guards(&root.join("Document/Other.pdf")));
        // The folder the list lies in takes its list along wherever it goes.
        assert!(!guards(&root));
    }

    #[test]
    fn another_way_to_the_same_file_is_locked_too() {
        let root = storage("ways", &["Note/Diary.note", "Other/x"]);
        fs::write(root.join(LIST), "/sdcard/Note/Diary.note\n").unwrap();
        // Dots, a link to the file, a link to its folder, other capitals.
        std::os::unix::fs::symlink(root.join("Note/Diary.note"), root.join("Other/Plain.note")).unwrap();
        std::os::unix::fs::symlink(root.join("Note"), root.join("Shelf")).unwrap();
        for way in ["Note/../Note/Diary.note", "Other/../Note/./Diary.note", "Other/Plain.note", "Shelf/Diary.note", "Shelf/Diary.notes", "note/DIARY.NOTE", "Note/diary.notes"] {
            assert!(locked(&root.join(way)), "{way}");
        }
        assert!(!locked(&root.join("Other/x")));
    }

    #[test]
    fn a_list_that_cannot_be_read_locks_everything_below_it() {
        let root = storage("broken", &["Note/Diary.note", "Note/Sub/Deep.note"]);
        // Not text; and something that is not a file where the list should be.
        fs::write(root.join("Note").join(LIST), [0xff, 0xfe, 0x00]).unwrap();
        assert!(locked(&root.join("Note/Diary.note")) && locked(&root.join("Note/Sub/Deep.note")) && locked(&root.join("Note/Sub")) && !locked(&root.join("Note")));
        fs::remove_file(root.join("Note").join(LIST)).unwrap();
        assert!(!locked(&root.join("Note/Diary.note")));
        fs::create_dir(root.join(LIST)).unwrap();
        assert!(locked(&root.join("Note/Diary.note")) && locked(&root.join("Note")));
    }

    #[test]
    fn a_second_list_only_adds() {
        let root = storage("second", &["Note/Diary.note", "Note/Other.note"]);
        fs::write(root.join(LIST), "Note/Diary.note\n").unwrap();
        // A list further down cannot open what one above it locks; it locks more.
        fs::write(root.join("Note").join(LIST), "Other.note\n").unwrap();
        assert!(locked(&root.join("Note/Diary.note")) && locked(&root.join("Note/Other.note")));
    }

    /// Android's data partition, made up: its storage `media/0` with these files in it, empty
    /// ones. The folder that is the storage.
    fn android(test: &str, files: &[&str]) -> PathBuf {
        let files: Vec<String> = files.iter().map(|file| format!("media/0/{file}")).collect();
        storage(test, &files.iter().map(String::as_str).collect::<Vec<_>>()).join("media/0")
    }

    /// Puts one of the made-up lists of the Supernote software (`fixtures/make.py` says what
    /// each names), with its log if `log` says so, where the `program` of that software
    /// keeps its list, in place of the one that was there.
    fn list(storage: &Path, program: &str, name: &str, log: bool) -> PathBuf {
        let (from, to) = (Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures"), storage.join("../../data").join(program).join("databases"));
        fs::create_dir_all(&to).unwrap();
        let _ = fs::remove_file(to.join("file_manage.db-wal"));
        fs::copy(from.join(name), to.join("file_manage.db")).unwrap();
        if log {
            fs::copy(from.join(format!("{name}-wal")), to.join("file_manage.db-wal")).unwrap();
        }
        to
    }

    #[test]
    fn what_the_supernote_software_locked_is_locked() {
        let files = ["Note/Diary.note", "Note/Diary.notes", "Note/Unlocked.note", "Note/Plans.note", "Note/Letters.note", "Note/Card.note", "Document/Private/Letter.pdf", "Document/Letter.pdf", "Document/Other.pdf"];
        let root = android("theirs", &files);
        // Two of its programs have a list, one with a log; a third has none, and something
        // in the data is no program's folder at all.
        let kept = [list(&root, "com.example.inbox", "journal.db", false), list(&root, "com.example.settings", "wal-deleted.db", true)];
        fs::create_dir_all(root.join("../../data/com.example.email/databases")).unwrap();
        fs::write(root.join("../../data/note"), "").unwrap();
        let before: Vec<Vec<u8>> = kept.iter().flat_map(|folder| [fs::read(folder.join("file_manage.db")).unwrap(), fs::read(folder.join("file_manage.db-wal")).unwrap_or_default()]).collect();

        // What either list names, by either name of the storage, with what was written here
        // on a notebook and what is in a folder; in whatever capitals.
        for path in ["Note/Diary.note", "Note/Diary.notes", "Note/Plans.note", "Note/Letters.note", "Document/Private", "Document/Private/Letter.pdf", "Document/Private/New.note", "Document/Letter.pdf", "note/DIARY.NOTE"] {
            assert!(locked(&root.join(path)), "{path}");
        }
        // Not what was unlocked again (the one list still has its letters, the other its row
        // in the database file, deleted in the log), not a neighbour, not the folders above;
        // and a notebook on a memory card is not the one of the same name here.
        for path in ["Note/Unlocked.note", "Note/Card.note", "Document/Other.pdf", "Note", "Document", ""] {
            assert!(!locked(&root.join(path)), "{path}");
        }
        assert!(guards(&root.join("Note")) && guards(&root.join("Document")) && guards(&root.join("Document/Letter.pdf")));
        assert!(!guards(&root.join("Note/Unlocked.note")) && !guards(&root.join("Document/Other.pdf")));
        // The list kept by hand still adds to them.
        fs::write(root.join(LIST), "Document/Other.pdf
").unwrap();
        assert!(locked(&root.join("Document/Other.pdf")) && locked(&root.join("Note/Diary.note")) && !locked(&root.join("Note/Unlocked.note")));

        // Asking left the lists as they were, and nothing new beside them.
        for (folder, files) in kept.iter().zip([1, 2]) {
            assert_eq!(fs::read_dir(folder).unwrap().count(), files);
        }
        let after: Vec<Vec<u8>> = kept.iter().flat_map(|folder| [fs::read(folder.join("file_manage.db")).unwrap(), fs::read(folder.join("file_manage.db-wal")).unwrap_or_default()]).collect();
        assert!(before == after);
    }

    #[test]
    fn without_a_list_of_the_supernote_software_nothing_is_locked() {
        // No data beside the storage (no Android here); data without a list in it; and a
        // storage that is not Android's first user's, whatever lies beside it.
        let bare = android("theirs-bare", &["Note/Diary.note"]);
        let empty = android("theirs-empty", &["Note/Diary.note"]);
        fs::create_dir_all(empty.join("../../data/com.example.inbox/databases")).unwrap();
        fs::write(empty.join("../../data/com.example.inbox/databases/other.db"), "").unwrap();
        let other = storage("theirs-other", &["media/10/Note/Diary.note"]).join("media/10");
        list(&other, "com.example.inbox", "journal.db", false);
        for root in [bare, empty, other] {
            assert!(!locked(&root.join("Note/Diary.note")) && !guards(&root.join("Note")), "{}", root.display());
        }
    }

    #[test]
    fn a_list_of_the_supernote_software_that_cannot_be_read_locks_its_whole_storage() {
        // A page of it overwritten; text in UTF-16; a folder where the database should be; a
        // database that is whole but not that software's (no such table); and one that names
        // something by a path that is neither in its storage nor in another.
        let other = |name: &'static str, from: &'static [u8], to: &'static [u8]| (name, "journal.db", Some((from, to)));
        let cases = [("theirs-corrupt", "corrupt.db", None), ("theirs-utf16", "utf16.db", None), ("theirs-folder", "", None), other("theirs-table", b"encryption_file", b"decryption_file"), other("theirs-path", b"/sdcard/", b"/mnt/sd/")];
        for (test, name, change) in cases {
            let root = android(test, &["Note/Diary.note", "Note/Sub/Deep.note", "Free.pdf"]);
            // Another program's list is fine: it does not help.
            list(&root, "com.example.inbox", "wal.db", true);
            match (name, change) {
                ("", _) => fs::create_dir_all(root.join("../../data/com.example.email/databases/file_manage.db")).unwrap(),
                (_, Some((from, to))) => {
                    let file = list(&root, "com.example.email", name, false).join("file_manage.db");
                    let whole = fs::read(&file).unwrap();
                    let at = whole.windows(from.len()).position(|letters| letters == from).unwrap();
                    fs::write(file, [&whole[..at], to, &whole[at + from.len()..]].concat()).unwrap();
                }
                _ => drop(list(&root, "com.example.email", name, false)),
            }
            for path in ["Note/Diary.note", "Note/Sub/Deep.note", "Note/Sub", "Note", "Free.pdf", "New.note"] {
                assert!(locked(&root.join(path)) && guards(&root.join(path)), "{test}: {path}");
            }
            // The storage itself is not below itself, nor is what lies beside it.
            assert!(!locked(&root) && !locked(&root.join("../1/Note/Diary.note")), "{test}");
        }
    }

    #[test]
    fn a_list_of_the_supernote_software_that_changed_is_read_again() {
        let root = android("theirs-changed", &["Note/Diary.note", "Note/Unlocked.note", "Note/Plans.note", "Note/Letters.note"]);
        let state = || ["Diary", "Unlocked", "Plans", "Letters"].map(|name| locked(&root.join(format!("Note/{name}.note"))));
        // As Android left it; asked twice, the second time from what was kept.
        let folder = list(&root, "com.example.inbox", "wal-deleted.db", false);
        assert_eq!((state(), state()), ([true, true, true, false], [true, true, true, false]));
        // A log beside it, which unlocks one and locks another.
        list(&root, "com.example.inbox", "wal-deleted.db", true);
        assert_eq!(state(), [true, false, true, true]);
        // Another database and log in their place.
        list(&root, "com.example.inbox", "wal.db", true);
        assert_eq!(state(), [true, false, false, false]);
        // Broken, and whole again.
        list(&root, "com.example.inbox", "corrupt.db", false);
        assert_eq!(state(), [true; 4]);
        list(&root, "com.example.inbox", "interior.db", false);
        assert_eq!(state(), [false; 4]);
        // Gone: no list.
        fs::remove_file(folder.join("file_manage.db")).unwrap();
        assert_eq!(state(), [false; 4]);
    }

    #[test]
    fn the_password_of_the_supernote_software_is_read_where_it_lies() {
        let root = android("password", &["Note/Diary.note"]);
        let (diary, settings) = (root.join("Note/Diary.note"), root.join("../../data/com.ratta.settings"));
        // No settings of that software, and no storage of Android's at all: no password.
        assert_eq!((password(&diary), password(Path::new("/nowhere/Diary.note"))), (None, None));
        let (file, key) = (settings.join("databases/settings.db"), settings.join("files/secure_field.key"));
        for file in [&file, &key] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
        }
        let bytes = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/settings.db")).unwrap();
        // The database as it is, or with these letters in place of as many others.
        let put = |from: &str, to: &str| {
            let at = bytes.windows(from.len()).position(|letters| letters == from.as_bytes()).unwrap();
            fs::write(&file, [&bytes[..at], to.as_bytes(), &bytes[at + from.len()..]].concat()).unwrap();
        };
        put("v1$", "v1$");
        // Without its key it cannot be told, nor with another one or half of one.
        assert_eq!(password(&diary), None);
        let right: Vec<u8> = (0..32).collect();
        for wrong in [vec![7; 32], right[..16].to_vec(), Vec::new()] {
            fs::write(&key, wrong).unwrap();
            assert_eq!(password(&diary), None);
        }
        fs::write(&key, right).unwrap();
        assert_eq!(password(&diary).as_deref(), Some("Made-up!1"));
        // Also for what is not there yet, and by another way to the same file.
        assert_eq!(password(&root.join("Note/../Note/New.note")).as_deref(), Some("Made-up!1"));
        // One letter of it changed, or something that is not base64: not another password, none.
        for broken in ["v1$ZGVmZ2hpamtsbW5vBXq6B", "v1$ZGVmZ2hpamtsbW5vBXq6*"] {
            put("v1$ZGVmZ2hpamtsbW5vBXq6A", broken);
            assert_eq!(password(&diary), None, "{broken}");
        }
        // No password that locks files is set; and one of an older firmware, kept as it is.
        put("file_lock_password", "file_lock_passwort");
        assert_eq!(password(&diary), None);
        put("v1$", "old");
        assert!(password(&diary).unwrap().starts_with("oldZGVm"));
    }

    #[test]
    fn the_words_name_the_thing_and_say_what_to_do() {
        assert_eq!(shut("Diary"), "“Diary” is locked with a password. It can only be opened in the Supernote software.");
        assert!(kept("Diary").starts_with("“Diary” is locked") && kept("Diary").ends_with("first."));
    }
}
