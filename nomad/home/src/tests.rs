// SPDX-License-Identifier: Apache-2.0
//! The home screen on a made-up tablet: a folder of made-up files, and made-up programs
//! (`notes`, `reader`, `settings`, `sncloud`, `swaymsg`) that are the only ones it can reach.
//! Tiles, buttons and keys are touched where they were drawn.
//!
//! For a look at every screen: `HOME_SHOTS=/some/folder cargo test --release screen`, then
//! `ffmpeg -i top-upright.ppm top-upright.png`.

use super::*;
use ui::shutter::{self, Shutter, Stage};
use std::{
    os::unix::fs::PermissionsExt as _,
    sync::atomic::{AtomicU32, Ordering},
    time::UNIX_EPOCH,
};

/// Friday 25 December 2026, 14:32 where the made-up tablet is: an hour ahead of UTC.
const NOW: i64 = 1_798_205_520;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

/// `notes` and `reader`: write down what they were asked to open, stay open while the tablet has
/// a file `reading`, and fail if it has a file `breaks`; `thumb` copies the made-up page, unless
/// the tablet has a file `no-thumbs`.
const OPENER: &str = r#"#!/bin/sh
R=${0%/*}/..
if [ "$1" = thumb ]; then
    echo "${0##*/} $2 $4 $5" >> "$R/thumbed"
    [ -e "$R/no-thumbs" ] && exit 1
    /bin/cp "$R/page.ppm" "$3"
else
    echo "${0##*/} $1" >> "$R/opened"
    while [ -e "$R/reading" ]; do /bin/sleep 0.02; done
    [ ! -e "$R/breaks" ]
fi
"#;

/// `settings sync` waits while the tablet has a file `hold`, then says how it went;
/// `settings status` says what the shutter asks.
const SETTINGS: &str = r#"#!/bin/sh
R=${0%/*}/..
if [ "$1" = status ]; then
    echo "wifi=Cafe Corner 2"; echo "last_ok=1798204800"; echo "zone=3600"
elif [ "$1" = sync ]; then
    while [ -e "$R/hold" ]; do /bin/sleep 0.02; done
    echo "Looking at 14 files"
    [ -e "$R/offline" ] && { echo "No connection. Turn on Wi-Fi and try again."; exit 1; }
    echo "3 notebooks fetched, 1 sent."
else
    echo "settings $*" >> "$R/opened"
fi
"#;

/// `sncloud status` prints the tablet's file `cloud`; `sncloud marks DIR` the file `marks`
/// (it fails if there is none) and keeps the DIR it was asked for in `marked`.
const SNCLOUD: &str = r#"#!/bin/sh
R=${0%/*}; R=${R%/bin}
[ -n "$XDG_STATE_HOME" ] && [ "$XDG_STATE_HOME" = "$XDG_CONFIG_HOME" ] && [ -d "$XDG_STATE_HOME" ] || exit 1   # asked as settings asks
case "$1" in
status) while IFS= read -r line; do echo "$line"; done < "$R/cloud" ;;
marks) echo "$2" >> "$R/marked"; while IFS= read -r line; do echo "$line"; done < "$R/marks" ;;
*) exit 1 ;;
esac
"#;

/// What sway does with `exec`: it hands the rest to the shell.
const SWAYMSG: &str = r#"#!/bin/sh
echo "$1 $2" >> "${0%/*}/../sway"
shift 2
exec /bin/sh -c "$*"
"#;

static NUMBER: AtomicU32 = AtomicU32::new(0);

/// A made-up first page, as `notes thumb` (ruled, with some writing) or `reader thumb`
/// (print) would hand it over.
fn sheet(width: i32, height: i32, print: bool) -> Vec<u8> {
    let mut image = Image::new(width, height);
    let mut canvas = image.canvas();
    if print {
        canvas.fill(Rect::new(width / 9, height / 9, width / 2, 9), BLACK);
        for line in 0..(height * 6 / 9) / 11 {
            let short = if line % 7 == 6 { width / 3 } else { 0 };
            canvas.fill(Rect::new(width / 9, height * 2 / 9 + line * 11, width * 7 / 9 - short, 3), 0x0060_6060);
        }
    } else {
        for line in 1..height / 26 {
            canvas.fill(Rect::new(0, line * 26, width, 1), 0x00c0_c0c0);
            // A pen's line of words: waves with gaps between.
            for x in (20..width - 30 - (line * 53) % 120).filter(|x| line < 9 && (x / 31 + line) % 4 != 0) {
                let wave = ((x as f32 * 0.45).sin() * (x as f32 * 0.13 + line as f32).sin() * 7.0) as i32;
                canvas.fill(Rect::new(x, line * 26 - 9 + wave, 2, 2), BLACK);
            }
        }
    }
    canvas.ppm()
}

/// The made-up tablet's folder and where the home screen finds everything in it.
fn made_up() -> (PathBuf, Env) {
    let root = std::env::temp_dir().join(format!("home-test-{}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&root);
    for folder in ["bin", "files", "state", "sys/class/net/wlan0", "sys/class/power_supply/rk817-battery"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    for (name, script) in [("notes", OPENER), ("reader", OPENER), ("koreader", OPENER), ("planner", OPENER), ("settings", SETTINGS), ("sncloud", SNCLOUD), ("swaymsg", SWAYMSG)] {
        fs::write(root.join("bin").join(name), script).unwrap();
        fs::set_permissions(root.join("bin").join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(root.join("sys/class/net/wlan0/operstate"), "up\n").unwrap();
    fs::write(root.join("sys/class/power_supply/rk817-battery/capacity"), "73\n").unwrap();
    fs::write(root.join("sys/class/power_supply/rk817-battery/status"), "Discharging\n").unwrap();
    fs::write(root.join("cloud"), format!("logged_in=yes\nstate=ok\nlast_ok={}\n", NOW - 12 * 60)).unwrap();
    fs::write(root.join("page.ppm"), sheet(258, 344, false)).unwrap();
    let env = Env { files: root.join("files"), state: root.join("state"), path: Some(root.join("bin").into()), sway: false, clock: || (NOW, HOUR) };
    (root, env)
}

/// Makes the file `path` in the files folder, last changed `ago` seconds before now; a folder
/// if it ends with a slash.
fn put(root: &Path, path: &str, ago: i64) -> PathBuf {
    let file = root.join("files").join(path);
    if path.ends_with('/') {
        fs::create_dir_all(&file).unwrap();
        return file;
    }
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, path).unwrap();
    fs::File::options().write(true).open(&file).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs((NOW - ago) as u64)).unwrap();
    file
}

/// Puts a picture of the file's first page where the home screen keeps them.
fn picture(root: &Path, path: &str, ppm: &[u8]) {
    let entry = files::entry(&root.join("files").join(path)).unwrap();
    fs::create_dir_all(root.join("files/.thumbs")).unwrap();
    fs::write(root.join("files/.thumbs").join(thumbs::name(path, entry.size, entry.changed)), ppm).unwrap();
}

fn names(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.name.as_str()).collect()
}

struct Tablet {
    root: PathBuf,
    home: Home,
    screen: Image,
}

impl Tablet {
    fn start(root: PathBuf, env: Env, width: i32, height: i32) -> Self {
        let (mut home, mut screen) = (Home::new(env), Image::new(width, height));
        // No waiting between pictures in a test.
        home.pace = Duration::ZERO;
        home.draw(&mut screen.canvas());
        Self { root, home, screen }
    }

    /// The same, with the files on the screen: what the first screen's button leads to.
    fn browse(root: PathBuf, env: Env, width: i32, height: i32) -> Self {
        let mut tablet = Self::start(root, env, width, height);
        tablet.hit(Hit::Go(View::Folder));
        tablet
    }

    /// A finger comes down and leaves, as the window tells it.
    fn tap(&mut self, at: (i32, i32)) {
        let mut canvas = self.screen.canvas();
        self.home.touch(&mut canvas, at);
        self.home.release(&mut canvas, at, at, Duration::from_millis(80));
    }

    fn swipe(&mut self, from: (i32, i32), to: (i32, i32)) {
        let mut canvas = self.screen.canvas();
        self.home.touch(&mut canvas, from);
        self.home.release(&mut canvas, from, to, Duration::from_millis(200));
    }

    /// Touches the middle of what was drawn for `hit`: the one drawn last, which lies on top.
    fn hit(&mut self, hit: Hit) {
        let place = self.home.hits.iter().rev().find(|(_, drawn)| *drawn == hit).unwrap_or_else(|| panic!("no {hit:?} on the screen: {:?}", self.home.hits)).0;
        self.tap((place.x + place.w / 2, place.y + place.h / 2));
    }

    /// Touches the tile with this name, after turning to the page it is on.
    fn tile(&mut self, name: &str) {
        let index = self.home.entries.iter().position(|entry| entry.name == name).unwrap_or_else(|| panic!("no {name} in {:?}", names(&self.home.entries)));
        let hit = if matches!(self.home.mode, Mode::Select(_)) { Hit::Toggle(index) } else { Hit::Open(index) };
        (0..self.home.page).for_each(|_| self.hit(Hit::Page(false)));
        while !self.home.hits.iter().any(|(_, drawn)| *drawn == hit) {
            self.hit(Hit::Page(true));
        }
        self.hit(hit);
    }

    fn key(&mut self, key: Key) {
        let keys = self.home.hits.iter().find_map(|(_, hit)| if let Hit::Keys(place) = hit { Some(*place) } else { None }).expect("a keyboard on the screen");
        let mut places = (keys.y..keys.y + keys.h).step_by(16).flat_map(|y| (keys.x..keys.x + keys.w).step_by(16).map(move |x| (x, y)));
        let at = places.find(|at| self.home.keyboard.clone().touch(keys, *at) == Some(key)).unwrap_or_else(|| panic!("no key {key:?}"));
        self.tap(at);
    }

    /// Types `text` in place of what the form holds.
    fn name(&mut self, text: &str) {
        for _ in 0..self.home.field.text().chars().count() {
            self.key(Key::Backspace);
        }
        for letter in text.chars() {
            // Shift stays on until it is touched again.
            let shift = letter.is_uppercase();
            (0..shift as u8).for_each(|_| self.key(Key::Layout));
            self.key(Key::Char(letter));
            (0..shift as u8).for_each(|_| self.key(Key::Layout));
        }
    }

    /// Lets time pass; `true` if the screen changed.
    fn tick(&mut self) -> bool {
        let mut canvas = self.screen.canvas();
        self.home.tick(&mut canvas);
        canvas.damage().is_some()
    }

    /// Waits until the helpers have nothing more to say.
    fn settle(&mut self) {
        for _ in 0..1000 {
            self.tick();
            if !(self.home.syncing || self.home.fresh || !self.home.wanted.is_empty() || self.home.synced.is_none() || self.home.marking > 0) {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the helpers did not come to an end");
    }

    /// What the made-up programs wrote down in `file`, once it has `lines` lines.
    fn log(&self, file: &str, lines: usize) -> Vec<String> {
        for _ in 0..1000 {
            let text = fs::read_to_string(self.root.join(file)).unwrap_or_default();
            if text.lines().count() >= lines {
                return text.lines().map(String::from).collect();
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("{file} never had {lines} lines");
    }

    fn files(&self, folder: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.root.join("files").join(folder)).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    fn shot(&mut self, name: &str) {
        let (width, height) = self.screen.size();
        // Only the four quick greys anywhere, pictures of pages too.
        assert!(self.screen.pixels().iter().all(|pixel| [0, 0x0055_5555, 0x00aa_aaaa, WHITE].contains(pixel)), "{name}");
        if let Some(folder) = std::env::var_os("HOME_SHOTS") {
            fs::write(Path::new(&folder).join(format!("{name}-{}.ppm", if width > height { "lying" } else { "upright" })), self.screen.canvas().ppm()).unwrap();
        }
    }
}

impl Drop for Tablet {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn what_a_folder_shows() {
    let (root, env) = made_up();
    for (path, ago) in [
        ("Note/", 0),
        ("Document/", 0),
        (".thumbs/x.ppm", 0),
        (".hidden.notes", 0),
        ("Note/Notebook 10.notes", 5 * 60),
        ("Note/Notebook 2.notes", 50 * 60),
        ("Note/apples.notes", DAY),
        ("Note/Zebra.NOTE", 3 * DAY),
        // A Supernote notebook and what was written on it since: one tile, the later time.
        ("Note/Lecture.note", 30 * DAY),
        ("Note/Lecture.notes", 60),
        ("Note/Old/", 0),
        ("Note/Old/a.notes", 0),
        ("Note/Old/b.note", 0),
        ("Document/Manual.pdf", 0),
        ("Document/Novel.EPUB", 0),
        ("Document/table.xlsx", 0),
        ("Document/no ending", 0),
    ] {
        put(&root, path, ago);
    }
    let top = files::list(&env.files, Order::Name, false);
    assert_eq!(names(&top), ["Document", "Note"]);
    assert_eq!((top[0].about.as_str(), top[1].about.as_str(), top[0].kind), ("4 items", "6 items", Kind::Folder));

    let note = files::list(&env.files.join("Note"), Order::Name, false);
    assert_eq!(names(&note), ["Old", "apples", "Lecture", "Notebook 2", "Notebook 10", "Zebra"]);
    assert_eq!(note[0].about, "2 notebooks");
    assert!(note[1..].iter().all(|entry| entry.kind == Kind::Notebook));
    let lecture = &note[2];
    assert_eq!((lecture.path.file_name().unwrap().to_str(), lecture.changed, lecture.size), (Some("Lecture.note"), NOW - 60, 2 * "Note/Lecture.note".len() as u64 + 1));
    // The last changed first; folders stay in front.
    assert_eq!(names(&files::list(&env.files.join("Note"), Order::Changed, false)), ["Old", "Lecture", "Notebook 10", "Notebook 2", "apples", "Zebra"]);

    let document = files::list(&env.files.join("Document"), Order::Name, false);
    assert_eq!(names(&document), ["Manual", "no ending", "Novel", "table.xlsx"]);
    assert_eq!(document.iter().map(|entry| entry.kind).collect::<Vec<_>>(), [Kind::Pdf, Kind::Other, Kind::Epub, Kind::Other]);
    assert_eq!(document.iter().map(|entry| entry.kind.program()).collect::<Vec<_>>(), [Some("reader"), None, Some("reader"), None]);

    assert_eq!((files::count(&[]), files::count(&[Kind::Pdf]), files::count(&[Kind::Pdf, Kind::Epub]), files::count(&[Kind::Folder, Kind::Folder])), ("Empty".into(), "1 document".into(), "2 documents".into(), "2 folders".into()));
    assert_eq!(files::folders(&env.files, 1), [(env.files.join("Document"), 1), (env.files.join("Note"), 1), (env.files.join("Note/Old"), 2)]);
    assert_eq!(files::natural("a2", "A10"), std::cmp::Ordering::Less);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn pages_of_tiles() {
    // Upright three across and three rows; lying four across and two rows.
    assert_eq!((grid(1404, 1872, 0), grid(1872, 1404, 0)), ((3, 3), (4, 2)));
    // Under the choice one row less upright; lying there is just room for both.
    assert_eq!((grid(1404, 1872, CHOICE), grid(1872, 1404, CHOICE)), ((3, 2), (4, 2)));
    // A screen too small for a row still shows one.
    assert_eq!(grid(600, 500, CHOICE).1, 1);
    // Everything fits above the foot.
    for (width, height) in [(1404, 1872), (1872, 1404)] {
        for above in [0, CHOICE] {
            let (cols, rows) = grid(width, height, above);
            assert!(BAR + above + TOP + rows as i32 * (TILE.1 + TEXT + GAP) - GAP <= height - FOOT, "{width} {height} {above}");
            assert!(MARGIN * 2 + cols as i32 * TILE.0 <= width);
        }
    }

    assert_eq!([0, 1, 9, 10, 18, 19].map(|count| pages(count, 9, 9)), [1, 1, 1, 2, 2, 3]);
    assert_eq!([0, 6, 7, 15, 16].map(|count| pages(count, 6, 9)), [1, 1, 2, 2, 3]);
    assert_eq!([4, 5, 12, 13].map(|count| pages(count, 4, 8)), [1, 2, 2, 3]);
    assert_eq!((span(0, 20, 6, 9), span(1, 20, 6, 9), span(2, 20, 6, 9), span(3, 20, 6, 9)), (0..6, 6..15, 15..20, 20..20));
    assert_eq!((span(0, 3, 9, 9), span(0, 0, 9, 9)), (0..3, 0..0));
    // Every tile is on exactly one page.
    for count in 0..40 {
        let shown: Vec<usize> = (0..pages(count, 4, 8)).flat_map(|page| span(page, count, 4, 8)).collect();
        assert_eq!(shown, (0..count).collect::<Vec<_>>());
    }
}

#[test]
fn names_that_are_refused_and_free_ones() {
    let (root, env) = made_up();
    assert_eq!(files::check("  Plans 2027 "), Ok("Plans 2027"));
    for bad in ["", "   ", "a/b", "/", ".", "..", ".secret", "../up", &"x".repeat(201)] {
        assert!(files::check(bad).is_err(), "{bad}");
    }
    for path in ["Note/Notebook 1.notes", "Note/Notebook 2.note", "Note/Folder 1/", "Document/a.pdf"] {
        put(&root, path, 0);
    }
    let note = env.files.join("Note");
    // A notebook's name is taken by either kind of notebook, and by nothing else.
    assert_eq!(files::free_name(&note, "Notebook", Some("notes")), "Notebook 3");
    assert_eq!((files::free_name(&note, "Folder", None), files::free_name(&env.files, "Folder", None)), ("Folder 2".into(), "Folder 1".into()));
    assert_eq!(files::place(&note, "Notebook 2", Some("notes")), None);
    assert_eq!(files::place(&note, "Notebook 2", Some("pdf")), Some(note.join("Notebook 2.pdf")));
    assert_eq!(files::place(&env.files.join("Document"), "a", Some("pdf")), None);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_operations() {
    let (root, env) = made_up();
    for path in ["Note/Plan.notes", "Note/Lecture.note", "Note/Lecture.notes", "Note/Other.notes", "Note/Work/", "Note/Work/deep/x.notes", "Document/Manual.pdf", "Document/Plan.notes"] {
        put(&root, path, 0);
    }
    let note = env.files.join("Note");
    let entry = |path: &str| files::entry(&env.files.join(path)).unwrap_or_else(|| panic!("no {path}"));
    let in_note = || {
        let mut names: Vec<String> = fs::read_dir(&note).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    };

    // Rename keeps the ending and takes the companion along; the same name is no change.
    assert_eq!(files::rename(&entry("Note/Lecture.note"), " Physics "), Ok(note.join("Physics.note")));
    assert_eq!(in_note(), ["Other.notes", "Physics.note", "Physics.notes", "Plan.notes", "Work"]);
    assert_eq!(files::rename(&entry("Note/Plan.notes"), "Plan"), Ok(note.join("Plan.notes")));
    // Taken, also by the other kind of notebook; and names that would leave the folder.
    assert_eq!(files::rename(&entry("Note/Plan.notes"), "Physics"), Err(files::TAKEN.into()));
    assert_eq!(files::rename(&entry("Note/Plan.notes"), "Other"), Err(files::TAKEN.into()));
    assert_eq!(files::rename(&entry("Note/Work"), "Plan.notes"), Err(files::TAKEN.into()));
    assert!(files::rename(&entry("Note/Plan.notes"), "../Plan").is_err() && files::rename(&entry("Note/Plan.notes"), "..").is_err());
    assert_eq!(fs::read_to_string(note.join("Other.notes")).unwrap(), "Note/Other.notes");
    assert_eq!(files::rename(&entry("Note/Work"), "Office"), Ok(note.join("Office")));
    assert!(note.join("Office/deep/x.notes").exists());

    // Duplicate: a copy beside it, a second one with a number, the companion and a folder's inside too.
    assert_eq!(files::duplicate(&entry("Note/Physics.note")), Ok(note.join("Physics copy.note")));
    assert_eq!(files::duplicate(&entry("Note/Physics.note")), Ok(note.join("Physics copy 2.note")));
    assert_eq!(files::duplicate(&entry("Note/Office")), Ok(note.join("Office copy")));
    assert_eq!(fs::read_to_string(note.join("Office copy/deep/x.notes")).unwrap(), "Note/Work/deep/x.notes");
    assert_eq!(in_note(), ["Office", "Office copy", "Other.notes", "Physics copy 2.note", "Physics copy 2.notes", "Physics copy.note", "Physics copy.notes", "Physics.note", "Physics.notes", "Plan.notes"]);
    assert_eq!(fs::read_to_string(note.join("Physics copy.notes")).unwrap(), "Note/Lecture.notes");

    // Move: with the companion; not onto something of that name, not into itself; to where it is, nothing.
    assert_eq!(files::move_to(&entry("Note/Physics.note"), &note.join("Office")), Ok(note.join("Office/Physics.note")));
    assert!(note.join("Office/Physics.notes").exists() && !note.join("Physics.notes").exists());
    assert_eq!(files::move_to(&entry("Document/Plan.notes"), &note), Err("“Plan” is already in that folder. Rename one of them first.".into()));
    assert_eq!(fs::read_to_string(note.join("Plan.notes")).unwrap(), "Note/Plan.notes");
    assert_eq!(files::move_to(&entry("Note/Office"), &note.join("Office/deep")), Err("A folder cannot be moved into itself.".into()));
    assert_eq!(files::move_to(&entry("Note/Office"), &note.join("Office")), Err("A folder cannot be moved into itself.".into()));
    assert_eq!(files::move_to(&entry("Note/Plan.notes"), &note), Ok(note.join("Plan.notes")));
    assert_eq!(files::move_to(&entry("Note/Office"), &env.files), Ok(env.files.join("Office")));

    // Delete: the companion goes too, a folder with what is in it; what is gone is said so.
    let gone = entry("Note/Physics copy.note");
    assert_eq!(files::delete(&gone), Ok(()));
    assert_eq!(files::delete(&gone), Err("“Physics copy” is no longer there.".into()));
    assert_eq!(files::delete(&entry("Office")), Ok(()));
    assert_eq!(in_note(), ["Office copy", "Other.notes", "Physics copy 2.note", "Physics copy 2.notes", "Plan.notes"]);
    assert!(!env.files.join("Office").exists());

    // New folder and new notebook: refused if taken; a notebook goes into Note unless the folder shown is in it.
    assert_eq!(files::new_folder(&note, "Letters"), Ok(note.join("Letters")));
    assert_eq!(files::new_folder(&note, "Letters"), Err(files::TAKEN.into()));
    assert_eq!(files::new_folder(&note, "Plan.notes"), Err(files::TAKEN.into()));
    assert!(files::new_folder(&note, "a/b").is_err() && !note.join("a").exists());
    assert_eq!(files::new_notebook(&env.files, &env.files, "First"), Ok(note.join("First.notes")));
    assert_eq!(files::new_notebook(&env.files, &env.files.join("Document"), "First"), Ok(note.join("First.notes")));
    assert_eq!(files::new_notebook(&env.files, &note.join("Letters"), "First"), Ok(note.join("Letters/First.notes")));
    assert_eq!(files::new_notebook(&env.files, &env.files, "Physics copy 2"), Err(files::TAKEN.into()));
    assert_eq!(files::new_notebook(&env.files, &env.files, "Plan"), Err(files::TAKEN.into()));
    // The file itself is for `notes` to make.
    assert!(!note.join("First.notes").exists());
    // A files folder without Note gets one.
    fs::remove_dir_all(&note).unwrap();
    assert_eq!(files::new_notebook(&env.files, &env.files, "First"), Ok(note.join("First.notes")));
    assert!(note.is_dir());

    // What the file system refuses is said in the person's words.
    fs::set_permissions(env.files.join("Document"), fs::Permissions::from_mode(0o555)).unwrap();
    assert_eq!(files::delete(&entry("Document/Manual.pdf")), Err("Could not delete “Manual”. Restart the tablet and try again.".into()));
    assert_eq!(files::duplicate(&entry("Document/Manual.pdf")), Err("Could not duplicate “Manual”. Restart the tablet and try again.".into()));
    assert_eq!(files::rename(&entry("Document/Manual.pdf"), "Handbook"), Err("Could not rename “Manual”. Restart the tablet and try again.".into()));
    assert_eq!(files::new_folder(&env.files.join("Document"), "New"), Err("Could not make “New”. Restart the tablet and try again.".into()));
    fs::set_permissions(env.files.join("Document"), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(env.files.join("Document/Manual.pdf").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn start_commands_are_quoted() {
    assert_eq!(files::quote("/cache/mainline/files/Note/Plan.notes"), "'/cache/mainline/files/Note/Plan.notes'");
    assert_eq!(files::quote("it's"), r"'it'\''s'");
    // The shell reads every name back as it was.
    for name in ["plain", "two words", "it's", "\"quoted\" & $HOME; `id` \\ *", "'", "''a'", "tab\tand\nline"] {
        let read = Command::new("/bin/sh").args(["-c", &format!("printf %s {}", files::quote(name))]).output().unwrap();
        assert_eq!(String::from_utf8(read.stdout).unwrap(), name);
    }

    // Through sway: one line for its `exec`, which the shell takes apart again.
    let (root, mut env) = made_up();
    env.sway = true;
    let odd = put(&root, "Note/Tom's \"plan\"; echo no > x $(id).notes", 0);
    put(&root, "Document/Manual.pdf", 0);
    let mut tablet = Tablet::browse(root, env.clone(), 1404, 1872);
    tablet.tile("Note");
    tablet.tile("Tom's \"plan\"; echo no > x $(id)");
    assert_eq!(tablet.log("opened", 1), [format!("notes {}", odd.display())]);
    tablet.hit(Hit::Settings);
    assert_eq!(tablet.log("opened", 2)[1], "settings ");
    assert_eq!(tablet.log("sway", 2), ["exec --", "exec --"]);
    assert_eq!(tablet.files("Note"), ["Tom's \"plan\"; echo no > x $(id).notes"]);
    // To another device, by Settings.
    tablet.hit(Hit::Select);
    tablet.tile("Tom's \"plan\"; echo no > x $(id)");
    tablet.hit(Hit::Send);
    assert_eq!((tablet.log("opened", 3)[2].as_str(), &tablet.home.mode), (format!("settings send {}", odd.display()).as_str(), &Mode::Browse));

    // Without sway the programs are started as they are.
    env.sway = false;
    env.start("reader", &[&env.files.join("Document/Manual.pdf")]).unwrap();
    assert_eq!(tablet.log("opened", 4)[3], format!("reader {}", env.files.join("Document/Manual.pdf").display()));
    // A program that is not there is an error, and the person is told.
    assert!(env.start("nothing-of-that-name", &[]).is_err());
    fs::remove_file(tablet.root.join("bin/notes")).unwrap();
    env.sway = false;
    let mut tablet = Tablet::browse(tablet.root.clone(), env, 1404, 1872);
    tablet.tile("Note");
    tablet.tile("Tom's \"plan\"; echo no > x $(id)");
    assert_eq!(tablet.home.said.as_deref(), Some("Could not open “Tom's \"plan\"; echo no > x $(id)”. Restart the tablet and try again."));
    assert!(tablet.home.kept.recent.len() == 1 && !tablet.home.away);
    // The first made-up tablet has cleared the folder away with this one.
    std::mem::forget(tablet);
}

#[test]
fn the_last_things_opened() {
    let mut kept = Kept::default();
    for path in ["Note/a.notes", "Note/b.notes", "Document/c.pdf", "Note/a.notes"] {
        kept.opened(path);
    }
    assert_eq!(kept.recent, ["Note/a.notes", "Document/c.pdf", "Note/b.notes"]);
    (0..30).for_each(|number| kept.opened(&format!("Note/{number}.notes")));
    kept.opened("Note/line\nbreak.notes");
    assert_eq!((kept.recent.len(), kept.recent[0].as_str()), (24, "Note/29.notes"));
    // A renamed file and a moved folder take their places along; a name that only begins alike does not.
    kept.recent = vec!["Note/Work/a.notes".into(), "Note/Work.notes".into(), "Note/Workshop/b.notes".into()];
    kept.moved("Note/Work", "Office");
    kept.moved("Note/Work.notes", "Note/Job.notes");
    assert_eq!(kept.recent, ["Office/a.notes", "Note/Job.notes", "Note/Workshop/b.notes"]);

    let (root, env) = made_up();
    kept.order = Order::Changed;
    kept.save(&env.state).unwrap();
    assert_eq!(fs::read_to_string(env.state.join("home.txt")).unwrap(), "sort=changed\nrecent=Office/a.notes\nrecent=Note/Job.notes\nrecent=Note/Workshop/b.notes\n");
    assert_eq!(Kept::load(&env.state), kept);
    assert_eq!(Kept::load(&env.files), Kept::default());

    // On the screen: the first thing there is, those that still exist and no folder; opening puts one in front.
    for path in ["Note/one.notes", "Note/two.notes", "Note/three.notes", "Document/four.pdf", "Document/five.epub"] {
        put(&root, path, 0);
    }
    fs::write(env.state.join("home.txt"), "sort=name\nrecent=Note/gone.notes\nrecent=Note/one.notes\nrecent=Document/four.pdf\nrecent=Note/two.notes\nrecent=Note/three.notes\n").unwrap();
    let mut tablet = Tablet::start(root, env, 1404, 1872);
    assert_eq!((tablet.home.view, names(&tablet.home.entries)), (View::Recent, vec!["one", "four", "two", "three"]));
    tablet.tile("four");
    assert_eq!(tablet.log("opened", 1), [format!("reader {}", tablet.root.join("files/Document/four.pdf").display())]);
    tablet.tick();
    assert_eq!(names(&tablet.home.entries), ["four", "one", "two", "three"]);
    // What is opened from its folder is in front here as well.
    tablet.hit(Hit::Go(View::Folder));
    tablet.tile("Document");
    tablet.tile("five");
    tablet.hit(Hit::Up);
    tablet.hit(Hit::Up);
    assert_eq!((tablet.home.view, names(&tablet.home.entries)), (View::Recent, vec!["five", "four", "one", "two", "three"]));
    assert!(fs::read_to_string(tablet.root.join("state/home.txt")).unwrap().starts_with("sort=name\nrecent=Document/five.epub\nrecent=Document/four.pdf\nrecent=Note/gone.notes\n"));
    // What is deleted drops out.
    fs::remove_dir_all(tablet.root.join("files/Document")).unwrap();
    tablet.home.away = true;
    assert!(tablet.tick());
    assert_eq!(names(&tablet.home.entries), ["one", "two", "three"]);
    fs::remove_dir_all(tablet.root.join("files/Note")).unwrap();
    assert!(tablet.tick() && tablet.home.entries.is_empty());
}

/// Back from a program is the screen that the file was touched on: the home screen stays there under it.
#[test]
fn a_file_is_closed_to_the_page_it_was_opened_from() {
    let (root, env) = made_up();
    lived_in(&root);
    let mut tablet = Tablet::start(root, env, 1404, 1872);
    let place = |tablet: &Tablet| (tablet.home.view, tablet.home.dir.clone(), tablet.home.page);
    let (files, note) = (tablet.home.env.files.clone(), tablet.home.env.files.join("Note"));
    for (number, (way, name, shown)) in [
        (vec![], "Agenda", (View::Recent, files.clone(), 1)),
        (vec![Hit::Go(View::Folder)], "Tax form 2026", (View::Folder, files.clone(), 1)),
        (vec![Hit::Up, Hit::Go(View::Folder), Hit::Go(View::Notes)], "Recipes", (View::Notes, files.clone(), 1)),
        (vec![Hit::Page(false), Hit::Go(View::Books)], "A room with a view", (View::Books, files.clone(), 0)),
        (vec![Hit::Go(View::Folder), Hit::Open(2)], "Sketches", (View::Folder, note, 1)),
    ].into_iter().enumerate() {
        way.into_iter().for_each(|hit| tablet.hit(hit));
        tablet.tile(name);
        assert_eq!(tablet.log("opened", number + 1).len(), number + 1, "{name}");
        // The program has the screen; what it opened goes to the front of the recent ones meanwhile.
        (0..3).for_each(|_| _ = tablet.tick());
        assert_eq!(place(&tablet), shown, "{name}");
    }
    // And from there back step by step: out of the folder, out of the files.
    tablet.hit(Hit::Up);
    assert!(tablet.home.top());
    tablet.hit(Hit::Up);
    assert_eq!((place(&tablet), names(&tablet.home.entries)[0]), ((View::Recent, files, 0), "Sketches"));
}

#[test]
fn sorted_every_way() {
    let (root, env) = made_up();
    // Every file holds its own path: "Bigger name.pdf" is the largest.
    for (path, ago) in [("b.notes", 10), ("A.notes", 30), ("Bigger name.pdf", 20), ("c.epub", 20), ("Old/", 0), ("New/", 0)] {
        put(&root, path, ago);
    }
    let sorted = |order, back| names(&files::list(&env.files, order, back)).join(" ");
    assert_eq!(sorted(Order::Name, false), "New Old A b Bigger name c");
    assert_eq!(sorted(Order::Name, true), "Old New c Bigger name b A");
    // Alike in what they are sorted by: by name, whichever way round.
    assert!(sorted(Order::Changed, false).ends_with("b Bigger name c A") && sorted(Order::Changed, true).ends_with("A Bigger name c b"));
    assert_eq!((sorted(Order::Kind, false), sorted(Order::Kind, true)), ("New Old A b Bigger name c".into(), "New Old c Bigger name A b".into()));
    assert_eq!((sorted(Order::Size, false), sorted(Order::Size, true)), ("New Old Bigger name A b c".into(), "New Old c A b Bigger name".into()));
    assert_eq!((files::size(0), files::size(1), files::size(1024 * 1024 - 1), files::size(3_565_158)), ("0 KB".into(), "1 KB".into(), "1.0 MB".into(), "3.4 MB".into()));

    // On the screen: a touch on another order takes it, one on the same turns it round; both are remembered.
    let mut tablet = Tablet::browse(root, env, 1404, 1872);
    for (order, back, kept) in [(Order::Size, false, "sort=size\n"), (Order::Size, true, "sort=size back\n"), (Order::Size, false, "sort=size\n"), (Order::Name, false, "sort=name\n"), (Order::Name, true, "sort=name back\n"), (Order::Kind, false, "sort=kind\n")] {
        tablet.hit(Hit::Plus);
        tablet.hit(Hit::Sort(order));
        assert_eq!((tablet.home.kept.order, tablet.home.kept.back), (order, back));
        assert_eq!(fs::read_to_string(tablet.root.join("state/home.txt")).unwrap(), kept);
        assert_eq!(Kept::load(&tablet.root.join("state")), tablet.home.kept);
        let size = tablet.home.entries.iter().find(|entry| entry.name == "c").map(|entry| tablet.home.line(entry)).unwrap();
        assert_eq!(size, ("EPUB".to_string(), if order == Order::Size { "1 KB" } else { "Today 14:31" }.to_string()));
    }
}

#[test]
fn recent_and_favourites() {
    let (root, env) = made_up();
    for (path, ago) in [("Note/Plan.notes", 9), ("Note/Work/Plan.notes", 8), ("Note/Work/b.notes", 7), ("Document/c.pdf", 6), ("Document/d.docx", 5), ("top.notes", 4), ("readme.txt", 3)] {
        put(&root, path, ago);
    }
    fs::write(env.state.join("home.txt"), "sort=name\nrecent=Document/d.docx\nrecent=Document/c.pdf\nrecent=Note/Work/Plan.notes\nrecent=Note/Plan.notes\n").unwrap();
    let mut tablet = Tablet::start(root, env, 1404, 1872);
    let state = tablet.root.join("state");
    let kept = || fs::read_to_string(state.join("home.txt")).unwrap();

    // Without KOReader nothing opens the DOCX; with it, it is among the recent ones.
    assert_eq!(names(&tablet.home.entries), ["c", "Plan", "Plan"]);
    fs::write(tablet.root.join("koreader.sqfs"), "").unwrap();
    tablet.home.away = true;
    tablet.tick();
    assert_eq!(names(&tablet.home.entries), ["d.docx", "c", "Plan", "Plan"]);
    // Two of one name are told apart by their folders.
    let told: Vec<String> = tablet.home.entries.iter().map(|entry| tablet.home.line(entry).0).collect();
    assert_eq!(told, ["File", "PDF", "Work", "Note"]);
    assert!(!tablet.home.hits.iter().any(|(_, hit)| matches!(hit, Hit::Plus)));

    // What `notes` opened from its own list is the last thing opened; a file outside the files is not.
    ui::last::keep(&state, &tablet.root.join("files/Note/Work/b.notes")).unwrap();
    tablet.home.away = true;
    assert!(tablet.tick() && names(&tablet.home.entries)[0] == "b");
    // It stays so after a restart.
    assert_eq!(Kept::load(&state).recent[0], "Note/Work/b.notes");
    ui::last::keep(&state, Path::new("/elsewhere/x.notes")).unwrap();
    tablet.tick();
    assert_eq!(names(&tablet.home.entries), ["b", "d.docx", "c", "Plan", "Plan"]);
    // A touch opens; and as long as KOReader has not said what it opened, nothing else comes in front.
    tablet.tile("d.docx");
    assert!((0..3).all(|_| tablet.tick() || !tablet.home.entries.is_empty()));
    assert_eq!(names(&tablet.home.entries), ["d.docx", "b", "c", "Plan", "Plan"]);
    // The Supernote copy that `notes` writes beside a notebook takes its tile over, once.
    put(&tablet.root.clone(), "Note/Work/b.note", 0);
    tablet.tick();
    assert_eq!(tablet.home.entries.iter().filter(|entry| entry.name == "b").map(|entry| entry.path.clone()).collect::<Vec<_>>(), [tablet.root.join("files/Note/Work/b.note")]);

    // The books, from every folder but the programs' own; no DOCX, and an AZW3 though nothing opens it.
    for path in ["Document/n.epub", "Download/Deep/er/m.mobi", "Download/f.fb2.zip", "x.azw3", "Android/data/a.epub", "koreader/help.epub", ".hidden/h.epub", "Document/m.sdr/s.epub"] {
        put(&tablet.root.clone(), path, 0);
    }
    tablet.hit(Hit::Go(View::Folder));
    tablet.hit(Hit::Go(View::Books));
    assert_eq!(names(&tablet.home.entries), ["f.fb2.zip", "m.mobi", "n", "x.azw3"]);
    assert!(tablet.home.top());
    tablet.tile("m.mobi");
    assert_eq!(tablet.log("opened", 2)[1], format!("koreader {}", tablet.root.join("files/Download/Deep/er/m.mobi").display()));
    tablet.tile("x.azw3");
    assert_eq!(tablet.home.said.as_deref(), Some("This kind of file cannot be opened here."));
    // A new one is seen within the minute, not at every tick; a touch that changes the view looks at once.
    put(&tablet.root.clone(), "Download/new.epub", 0);
    tablet.home.away = true;
    tablet.tick();
    assert_eq!(tablet.home.entries.len(), 4);
    tablet.home.gathered = Instant::now().checked_sub(Duration::from_secs(61));
    tablet.tick();
    assert_eq!(tablet.home.entries.len(), 5);
    fs::remove_file(tablet.root.join("files/Download/new.epub")).unwrap();
    tablet.hit(Hit::Go(View::Books));
    assert_eq!(tablet.home.entries.len(), 4);
    tablet.hit(Hit::Go(View::Folder));
    fs::remove_dir_all(tablet.root.join("files/Download")).unwrap();
    tablet.tick();

    // The notebooks, from every folder but the programs' own; one and its companion once.
    for path in ["Work/Deep/b.notes", "Android/data/a.notes", ".hidden/h.note", "Work/old.sdr/o.note"] {
        put(&tablet.root.clone(), path, 2);
    }
    tablet.hit(Hit::Go(View::Notes));
    let told: Vec<(String, String)> = tablet.home.entries.iter().map(|entry| (entry.name.clone(), tablet.home.line(entry).0)).collect();
    assert_eq!(told, [("b", "Work"), ("b", "Deep"), ("Plan", "Note"), ("Plan", "Work"), ("top", "")].map(|(name, folder)| (name.to_string(), folder.to_string())));
    assert!(tablet.home.top());
    // What was written in one shows at the next look, and so does one that `notes` has just made.
    tablet.home.away = true;
    put(&tablet.root.clone(), "top.notes", 1);
    tablet.tick();
    assert_eq!((tablet.home.entries.len(), tablet.home.entries[4].changed), (5, NOW - 1));
    ui::last::keep(&state, &put(&tablet.root.clone(), "Note/Work/fresh.notes", 0)).unwrap();
    tablet.tick();
    assert_eq!(names(&tablet.home.entries), ["b", "b", "fresh", "Plan", "Plan", "top"]);
    // What is gone goes at the next look, too; and the Supernote copy takes the tile over here as well.
    fs::remove_dir_all(tablet.root.join("files/Work")).unwrap();
    put(&tablet.root.clone(), "Note/Work/fresh.note", 0);
    tablet.tick();
    assert_eq!(names(&tablet.home.entries), ["b", "fresh", "Plan", "Plan", "top"]);
    assert!(tablet.home.entries[1].path.ends_with("Note/Work/fresh.note"));
    for name in ["fresh.note", "fresh.notes"] {
        fs::remove_file(tablet.root.join("files/Note/Work").join(name)).unwrap();
    }
    tablet.hit(Hit::Go(View::Folder));

    // To-dos and the calendar are one touch away, on the first screen and nowhere else.
    assert!(!tablet.home.hits.iter().any(|(_, hit)| *hit == Hit::Planner));
    tablet.hit(Hit::Up);
    tablet.hit(Hit::Planner);
    assert_eq!(tablet.log("opened", 3)[2], "planner ");
    tablet.hit(Hit::Go(View::Folder));

    // Stars: nothing yet, then given to a file and a folder, from the folders and from "Recent".
    tablet.hit(Hit::Go(View::Favourites));
    assert!(tablet.home.entries.is_empty());
    tablet.hit(Hit::Go(View::Folder));
    tablet.hit(Hit::Select);
    assert!(!tablet.home.hits.iter().any(|(_, hit)| *hit == Hit::Favour));
    tablet.tile("Note");
    tablet.tile("top");
    tablet.hit(Hit::Favour);
    assert_eq!(tablet.home.mode, Mode::Browse);
    tablet.hit(Hit::Up);
    tablet.hit(Hit::Select);
    tablet.tile("b");
    tablet.hit(Hit::Favour);
    assert!(kept().ends_with("favourite=Note\nfavourite=top.notes\nfavourite=Note/Work/b.note\n"));
    tablet.hit(Hit::Go(View::Folder));
    tablet.hit(Hit::Go(View::Favourites));
    assert_eq!(names(&tablet.home.entries), ["Note", "b", "top"]);
    tablet.hit(Hit::Plus);
    assert!(!tablet.home.hits.iter().any(|(_, hit)| matches!(hit, Hit::NewNotebook | Hit::NewFolder)));
    tablet.hit(Hit::Sort(Order::Name));
    assert_eq!(names(&tablet.home.entries), ["Note", "top", "b"]);

    // A star goes with what is renamed or moved, also inside a folder that is.
    tablet.hit(Hit::Select);
    tablet.tile("top");
    tablet.hit(Hit::Rename);
    tablet.name("first");
    tablet.hit(Hit::Submit);
    assert_eq!(names(&tablet.home.entries), ["Note", "first", "b"]);
    // A folder opened from here is an ordinary folder: back leads to its parent.
    tablet.tile("Note");
    tablet.hit(Hit::Select);
    tablet.tile("Work");
    tablet.hit(Hit::Move);
    tablet.hit(Hit::Target(0));
    assert!(kept().contains("favourite=Work/b.note\n") && kept().contains("recent=Work/b.note\n"));
    tablet.hit(Hit::Up);
    assert!(tablet.home.top());
    // Deleting the folder takes the stars in it: a new file of the same name has none.
    tablet.hit(Hit::Select);
    tablet.tile("Work");
    tablet.hit(Hit::Delete);
    tablet.hit(Hit::Confirm);
    assert!(!kept().contains("Work"));
    // What is away for now (a card not in, a sync under way) keeps its star; two with stars lose them together.
    let (here, away) = (tablet.root.join("files/first.notes"), tablet.root.join("first.notes"));
    fs::rename(&here, &away).unwrap();
    tablet.hit(Hit::Go(View::Favourites));
    assert_eq!(names(&tablet.home.entries), ["Note"]);
    fs::rename(&away, &here).unwrap();
    tablet.home.away = true;
    tablet.tick();
    tablet.hit(Hit::Select);
    tablet.tile("Note");
    tablet.tile("first");
    tablet.hit(Hit::Favour);
    assert!(tablet.home.entries.is_empty() && !kept().contains("favourite"));
}

/// What the made-up programs were asked to open so far.
fn opened(root: &Path) -> Vec<String> {
    fs::read_to_string(root.join("opened")).unwrap_or_default().lines().map(String::from).collect()
}

/// Waits until `came` says yes.
fn until(what: &str, came: impl Fn() -> bool) {
    for _ in 0..2000 {
        if came() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("never: {what}");
}

#[test]
fn a_start_opens_what_was_opened_last() {
    let (root, env) = made_up();
    let (plan, manual) = (put(&root, "Note/Garden plan.notes", 0), put(&root, "Document/Manual.pdf", 0));
    let files = root.join("files");
    let long = Duration::from_secs(60);
    // Nothing was ever opened: the first screen.
    assert_eq!(resume(&env, long), None);
    // The last one is opened as a touch on its tile opens it.
    ui::last::keep(&env.state, &plan).unwrap();
    assert_eq!(resume(&env, long), Some(()));
    ui::last::keep(&env.state, &manual).unwrap();
    assert_eq!(resume(&env, long), Some(()));
    assert_eq!(opened(&root), [format!("notes {}", plan.display()), format!("reader {}", manual.display())]);
    assert!(!env.state.join("opening").exists());

    // Switched off in Settings: the first screen. Only "off" is off, and a line said twice counts as said last.
    fs::write(env.state.join("settings.txt"), "# The Nomad's settings\nopen_last=off\nwifi=on\n").unwrap();
    assert_eq!(resume(&env, long), None);
    fs::write(env.state.join("settings.txt"), " open_last = off \n").unwrap();
    assert_eq!(resume(&env, long), None);
    assert_eq!(opened(&root).len(), 2);
    fs::write(env.state.join("settings.txt"), "open_last=off\nopen_last=on\nwifi=off\n").unwrap();
    assert_eq!(resume(&env, long), Some(()));
    assert_eq!(opened(&root).len(), 3);

    // `notes` wrote down its own file. Beside a Supernote notebook, written on or not, the tile
    // is the Supernote one's, and that is what is opened.
    let trip = put(&root, "Note/Travel/Trip.note", 0);
    ui::last::keep(&env.state, &trip.with_extension("notes")).unwrap();
    assert_eq!(resume(&env, long), Some(()));
    put(&root, "Note/Travel/Trip.notes", 0);
    assert_eq!(resume(&env, long), Some(()));
    assert_eq!(opened(&root)[3..], [format!("notes {}", trip.display()), format!("notes {}", trip.display())]);

    // What the files do not show, or a touch would not open, is not opened: a file that is gone,
    // a folder, another kind of file, one outside the files (by a way around too), one behind a
    // link. No word about it.
    let outside = root.join("elsewhere/Letter.pdf");
    fs::create_dir_all(outside.parent().unwrap()).unwrap();
    fs::write(&outside, "Letter").unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), files.join("Linked")).unwrap();
    std::os::unix::fs::symlink(&outside, files.join("Document/Link.pdf")).unwrap();
    let (gone, list) = (files.join("Note/Gone.notes"), put(&root, "Document/List.txt", 0));
    for not in [&gone, &files.join("Note"), &list, &outside, &files.join("Linked/Letter.pdf"), &files.join("Document/Link.pdf"), &files.join("Note/../../elsewhere/Letter.pdf"), Path::new("Manual.pdf"), Path::new("")] {
        ui::last::keep(&env.state, not).unwrap();
        assert_eq!(resume(&env, long), None, "{not:?}");
    }
    // A record cut short names a file that is not there.
    fs::write(env.state.join("last.txt"), &manual.to_str().unwrap()[..manual.to_str().unwrap().len() - 3]).unwrap();
    assert_eq!(resume(&env, long), None);
    assert!(opened(&root).len() == 5 && !env.state.join("opening").exists());
    // And the home screen comes as on any day.
    let tablet = Tablet::start(root.clone(), env.clone(), 1404, 1872);
    assert!(tablet.home.view == View::Recent && tablet.home.said.is_none() && tablet.home.entries.is_empty());
    // It does too when what was opened is closed: not its folder, but what was opened, with that in front.
    fs::write(env.state.join("home.txt"), "recent=Note/Garden plan.notes\nrecent=Document/Manual.pdf\n").unwrap();
    ui::last::keep(&env.state, &manual).unwrap();
    assert_eq!(resume(&env, long), Some(()));
    let again = Tablet::start(root, env, 1404, 1872);
    assert!(again.home.view == View::Recent && names(&again.home.entries) == ["Manual", "Garden plan"]);
}

#[test]
fn a_start_that_did_not_go_well_is_not_tried_again() {
    let (root, env) = made_up();
    let plan = put(&root, "Note/Garden plan.notes", 0);
    let (trying, long) = (env.state.join("opening"), Duration::from_secs(60));
    ui::last::keep(&env.state, &plan).unwrap();
    // The program fails, as with a notebook it cannot read: the first screen shows, and the next start,
    // when it could be read again, does not try.
    fs::write(root.join("breaks"), "").unwrap();
    assert_eq!(resume(&env, long), None);
    assert!(trying.exists() && opened(&root).len() == 1);
    fs::remove_file(root.join("breaks")).unwrap();
    assert_eq!(resume(&env, long), None);
    assert!(trying.exists() && opened(&root).len() == 1);
    // The home screen says nothing about it. Once the person has opened something, starts try again.
    let mut tablet = Tablet::start(root.clone(), env.clone(), 1404, 1872);
    assert!(tablet.home.view == View::Recent && tablet.home.said.is_none());
    tablet.tile("Garden plan");
    assert!(tablet.log("opened", 2).len() == 2 && !trying.exists());
    assert_eq!(resume(&env, long), Some(()));
    assert_eq!(opened(&root).len(), 3);

    // While the notebook has only just been opened the note of the try is there: a restart now
    // (the power goes, the tablet hangs) finds it, and shows the first screen as above.
    fs::write(root.join("reading"), "").unwrap();
    let start = thread::spawn({
        let env = env.clone();
        move || resume(&env, long)
    });
    until("the notebook is open", || opened(&root).len() == 4);
    assert!(trying.exists() && !start.is_finished());
    // Closed in the usual way, however soon: it went well.
    fs::remove_file(root.join("reading")).unwrap();
    assert_eq!(start.join().unwrap(), Some(()));
    assert!(!trying.exists());

    // Open for long enough: it went well, while it is still open. A restart from here opens it again.
    fs::write(root.join("reading"), "").unwrap();
    let start = thread::spawn({
        let env = env.clone();
        move || resume(&env, Duration::from_millis(100))
    });
    until("the notebook is open", || opened(&root).len() == 5);
    until("it has been open for long enough", || !trying.exists());
    assert!(!start.is_finished());
    fs::remove_file(root.join("reading")).unwrap();
    assert_eq!(start.join().unwrap(), Some(()));
    // Closed after that because it failed: the first screen; the next start tries it again.
    fs::write(root.join("reading"), "").unwrap();
    fs::write(root.join("breaks"), "").unwrap();
    let start = thread::spawn({
        let env = env.clone();
        move || resume(&env, Duration::from_millis(100))
    });
    until("it has been open for long enough", || opened(&root).len() == 6 && !trying.exists());
    fs::remove_file(root.join("reading")).unwrap();
    assert_eq!(start.join().unwrap(), None);
    assert!(!trying.exists());
}

#[test]
fn pictures_of_first_pages() {
    // A name from the path, the size and the time of change; all of one file's begin alike.
    let name = thumbs::name("Note/Plan.notes", 1234, NOW);
    assert_eq!(name, format!("{}1234-{NOW}.ppm", thumbs::prefix("Note/Plan.notes")));
    assert_eq!(thumbs::prefix("Note/Plan.notes").len(), 17);
    assert!(thumbs::name("Note/Plan.notes", 1235, NOW) != name && thumbs::name("Note/Plan.notes", 1234, NOW + 1) != name);
    assert_ne!(thumbs::prefix("Note/Plan.notes"), thumbs::prefix("Note/Plan.note"));
    assert_eq!(thumbs::prefix("Note/Plan.notes"), "93a9952230c26e36-", "the same on every run and machine");

    // Read: only whole pictures no larger than asked for; reduced to the four greys, leaning dark.
    let ppm = |width: i32, height: i32, pixels: &[u8]| [format!("P6\n{width} {height}\n255\n").as_bytes(), pixels].concat();
    let read = thumbs::parse(&ppm(4, 1, &[255, 255, 255, 236, 236, 236, 200, 200, 200, 0, 0, 0])).unwrap();
    assert_eq!((read.w, read.h, read.grey), (4, 1, vec![0xff, 0xff, 0xaa, 0x00]));
    assert_eq!([0, 71, 72, 128, 159, 160, 231, 232, 255].map(thumbs::four), [0, 0, 0x55, 0x55, 0x55, 0xaa, 0xaa, 0xff, 0xff]);
    assert!(thumbs::parse(&ppm(2, 2, &[0; 11])).is_none() && thumbs::parse(&ppm(0, 2, &[])).is_none() && thumbs::parse(b"P5\n1 1\n255\n\0\0\0").is_none() && thumbs::parse(b"").is_none());
    assert!(thumbs::parse(&ppm(345, 1, &[0; 345 * 3])).is_none() && thumbs::parse(&ppm(344, 344, &vec![9; 344 * 344 * 3])).is_some());

    // Old pictures of a file go when a new one is there, the oldest of all when the folder is full.
    let (root, env) = made_up();
    let folder = env.files.join(".thumbs");
    fs::create_dir_all(&folder).unwrap();
    let old = [thumbs::name("Note/a.notes", 10, 1), thumbs::name("Note/a.notes", 11, 2), thumbs::name("Note/b.notes", 10, 1)];
    for (age, name) in old.iter().enumerate() {
        fs::write(folder.join(name), [0; 1000]).unwrap();
        fs::File::options().write(true).open(folder.join(name)).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(1000 + age as u64)).unwrap();
    }
    thumbs::forget(&folder, "Note/a.notes", Some(&old[1]));
    assert!(!folder.join(&old[0]).exists() && folder.join(&old[1]).exists() && folder.join(&old[2]).exists());
    thumbs::trim(&folder, 2000);
    assert!(folder.join(&old[1]).exists() && folder.join(&old[2]).exists());
    thumbs::trim(&folder, 1999);
    assert!(!folder.join(&old[1]).exists() && folder.join(&old[2]).exists());
    thumbs::forget(&folder, "Note/b.notes", None);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);

    // On the screen: asked for once, shown when they are there.
    let plan = put(&root, "Plan.notes", HOUR);
    put(&root, "Manual.pdf", HOUR);
    put(&root, "table.xlsx", HOUR);
    put(&root, "Work/", 0);
    let mut tablet = Tablet::browse(root, env, 1404, 1872);
    let before = tablet.screen.pixels().to_vec();
    assert_eq!(tablet.home.wanted.len(), 2);
    tablet.settle();
    let mut asked = tablet.log("thumbed", 2);
    asked.sort();
    assert_eq!(asked, [format!("notes {} 344 344", plan.display()), format!("reader {} 344 344", tablet.root.join("files/Manual.pdf").display())]);
    let first = thumbs::name("Plan.notes", 10, NOW - HOUR);
    assert!(folder.join(&first).exists() && tablet.files(".thumbs").len() == 2 && tablet.home.pictures.len() == 2);
    assert!(tablet.screen.pixels() != before);
    // Nothing more happens by itself.
    assert!(!tablet.tick() && tablet.log("thumbed", 2).len() == 2);

    // The notebook was written in: a new picture, the old one goes; it stays on the screen until then.
    put(&tablet.root.clone(), "Plan.notes", 0);
    tablet.home.away = true;
    tablet.tick();
    assert_eq!(tablet.home.pictures[&plan].0, first);
    tablet.settle();
    let second = thumbs::name("Plan.notes", 10, NOW);
    assert_eq!((tablet.home.pictures[&plan].0.as_str(), tablet.files(".thumbs").contains(&first), tablet.files(".thumbs").contains(&second)), (second.as_str(), false, true));

    // A picture that cannot be made is not asked for again; the tile keeps its icon.
    fs::write(tablet.root.join("no-thumbs"), "").unwrap();
    let letter = put(&tablet.root.clone(), "Letter.notes", 0);
    tablet.tick();
    tablet.settle();
    assert!(tablet.home.failed.len() == 1 && !tablet.home.pictures.contains_key(&letter));
    (0..3).for_each(|_| _ = tablet.tick());
    assert_eq!(tablet.log("thumbed", 4).len(), 4);
    assert_eq!(tablet.files(".thumbs").len(), 2);
    // When a folder is opened it gets one more try, and no further one if that fails too.
    for _ in 0..2 {
        tablet.tile("Work");
        tablet.hit(Hit::Up);
        tablet.settle();
        (0..3).for_each(|_| _ = tablet.tick());
        assert!(tablet.log("thumbed", 5).len() == 5 && tablet.home.failed.values().eq([&3]) && !tablet.home.pictures.contains_key(&letter));
    }
    // The file as it is after a change is another picture: it is tried, and once more when a folder is opened.
    put(&tablet.root.clone(), "Letter.notes", -60);
    tablet.home.away = true;
    tablet.tick();
    tablet.settle();
    assert_eq!((tablet.log("thumbed", 6).len(), tablet.home.failed.len()), (6, 2));
    fs::remove_file(tablet.root.join("no-thumbs")).unwrap();
    (0..3).for_each(|_| _ = tablet.tick());
    assert_eq!(tablet.log("thumbed", 6).len(), 6);
    tablet.tile("Work");
    tablet.hit(Hit::Up);
    tablet.settle();
    assert!(tablet.log("thumbed", 7)[6].starts_with("notes ") && tablet.home.pictures[&letter].0 == thumbs::name("Letter.notes", 12, NOW + 60));

    // Deleting a file takes its picture along.
    tablet.hit(Hit::Select);
    tablet.tile("Plan");
    tablet.hit(Hit::Delete);
    tablet.hit(Hit::Confirm);
    let mut left = [thumbs::name("Manual.pdf", 10, NOW - HOUR), thumbs::name("Letter.notes", 12, NOW + 60)];
    left.sort();
    assert_eq!(tablet.files(".thumbs"), left);
}

#[test]
fn the_clock_and_the_cloud_are_looked_at_without_drawing() {
    let (root, env) = made_up();
    put(&root, "Note/", 0);
    put(&root, "Shopping.notes", HOUR);
    let mut tablet = Tablet::browse(root, env, 1404, 1872);
    // The cloud is asked off the drawing thread when its last sync was, and not again within the minute.
    assert_eq!(tablet.home.synced, None);
    tablet.settle();
    assert_eq!(tablet.home.synced, Some((NOW - 12 * 60).to_string()));
    fs::write(tablet.root.join("cloud"), format!("logged_in=yes\nstate=ok\nlast_ok={NOW}\n")).unwrap();
    assert!(!tablet.tick() && !tablet.tick());
    // Another program has synced since: the marks are asked for again. Nothing on the screen
    // says when: that is in the shutter.
    let marked = tablet.log("marked", 1).len();
    let before = tablet.screen.pixels().to_vec();
    tablet.home.asked = Some(Instant::now() - Duration::from_secs(61));
    for _ in 0..1000 {
        tablet.tick();
        if tablet.home.synced == Some(NOW.to_string()) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    tablet.settle();
    assert!(tablet.log("marked", marked + 1).len() == marked + 1 && tablet.screen.pixels() == before);
    // The minutes go by without a change of the screen. A new day is one: "Today" under a tile is over.
    tablet.home.env.clock = || (NOW + 60, HOUR);
    assert!(!tablet.tick());
    tablet.home.env.clock = || (NOW + DAY, HOUR);
    assert!(tablet.tick());
    // The foot holds the pages only, and nothing at all while there is one page.
    assert!((1872 - FOOT..1872).all(|y| (0..1404).all(|x| tablet.screen.pixels()[(y * 1404 + x) as usize] == WHITE)));
}

#[test]
fn a_real_keyboard_types_names_turns_pages_and_goes_back() {
    let (root, env) = made_up();
    (0..40).for_each(|n| drop(put(&root, &format!("Document/{n}.pdf"), n)));
    let mut tablet = Tablet::start(root, env, 1404, 1872);
    let typed = |tablet: &mut Tablet, keys: &[Key]| keys.iter().for_each(|&key| tablet.home.typed(&mut tablet.screen.canvas(), key));
    // On the first screen there is nothing to go back to.
    typed(&mut tablet, &[Key::Escape, Key::Enter, Key::Char('x')]);
    assert!(tablet.home.mode == Mode::Browse && tablet.home.view == View::Recent);
    tablet.hit(Hit::Go(View::Folder));
    tablet.tile("Document");
    for (on, back) in [(Key::PageDown, Key::PageUp), (Key::Right, Key::Left), (Key::Down, Key::Up)] {
        typed(&mut tablet, &[on]);
        assert_eq!(tablet.home.page, 1, "{on:?}");
        typed(&mut tablet, &[back, back]);
        assert_eq!(tablet.home.page, 0, "{back:?}");
    }
    // A name, in place of the one that is suggested; Esc leaves the form, Enter makes the folder.
    for (key, made) in [(Key::Escape, false), (Key::Enter, true)] {
        tablet.hit(Hit::Plus);
        tablet.hit(Hit::NewFolder);
        let old = tablet.home.field.text().chars().count();
        typed(&mut tablet, &[Key::Home]);
        typed(&mut tablet, &vec![Key::Delete; old]);
        typed(&mut tablet, &[Key::Char('Ő'), Key::Char('x'), Key::Backspace, Key::Char('z'), key]);
        assert_eq!((&tablet.home.mode, tablet.home.env.files.join("Document/Őz").is_dir()), (&Mode::Browse, made));
    }
    typed(&mut tablet, &[Key::Escape]);
    assert!(tablet.home.top());
    typed(&mut tablet, &[Key::Escape]);
    assert_eq!(tablet.home.view, View::Recent);
}

#[test]
fn names_on_two_lines() {
    assert_eq!(two_lines(HEAD, "Plan", 372), ("Plan".into(), String::new()));
    assert_eq!(two_lines(HEAD, "Nomad manual", HEAD.width("Nomad manua")), ("Nomad".into(), "manual".into()));
    let long = "Letters to write before the end of the year and after it";
    let (first, second) = two_lines(HEAD, long, 372);
    // Broken between two words.
    assert!(long.starts_with(&format!("{first} ")) && first.len() > 12 && second.starts_with(long[first.len() + 1..].split(' ').next().unwrap()), "{first}|{second}");
    assert!(second.ends_with('…') && HEAD.width(&first) <= 372 && HEAD.width(&second) <= 372, "{second}");
    // A word longer than the line is broken where the line ends.
    let (first, second) = two_lines(HEAD, "Donaudampfschifffahrtsgesellschaftskapitän", 200);
    assert!(HEAD.width(&first) <= 200 && first.len() > 5 && format!("{first}{second}").starts_with("Donaudampfschiff"), "{first} {second}");
    let (first, second) = two_lines(HEAD, "A wordthatgoesonandonandonandonandonandon", 372);
    assert!(first.len() > 10 && !second.is_empty(), "{first}");
}

#[test]
fn what_is_asked_before_deleting() {
    let entry = |name: &str, kind: Kind| Entry { path: name.into(), name: name.into(), kind, changed: 0, size: 0, about: String::new(), locked: false };
    let (plan, work, manual) = (entry("Plan", Kind::Notebook), entry("Work", Kind::Folder), entry("Manual", Kind::Pdf));
    assert_eq!(question(&[&plan]), ("Delete this notebook?".into(), "“Plan” will be removed from this tablet.".into()));
    assert_eq!(question(&[&work]), ("Delete this folder?".into(), "“Work” and everything in it will be removed from this tablet.".into()));
    assert_eq!(question(&[&plan, &plan]), ("Delete 2 notebooks?".into(), "“Plan” and “Plan” will be removed from this tablet.".into()));
    assert_eq!(question(&[&plan, &work, &manual, &manual, &manual]).1, "“Plan”, “Work”, “Manual” and 2 more will be removed from this tablet, folders with everything in them.");
    assert_eq!(question(&[&manual, &plan]).0, "Delete 2 items?");
}

/// What they opened, the last first.
const RECENT: [&str; 12] = [
    "Note/Meeting notes.notes", "Document/Nomad manual.pdf", "Note/Sketches.notes", "Shopping list.notes", "Document/A room with a view.epub", "Document/Slides from the autumn meeting.pdf",
    "Note/Reading journal.note", "Tax form 2026.pdf", "Ideas for the garden and the new shed behind the house.notes", "Note/Travel plans 2027.notes", "Work/Agenda.notes", "Note/Letters to write before the end of the year and some for after.notes",
];

/// The files of somebody who uses the tablet.
fn lived_in(root: &Path) {
    let notebooks = [
        ("Note/Meeting notes.notes", 22 * 60),
        ("Note/Sketches.notes", 5 * HOUR + 27 * 60),
        ("Note/Reading journal.note", 40 * DAY),
        ("Note/Reading journal.notes", DAY),
        ("Note/Travel plans 2027.notes", 2 * DAY),
        ("Note/Notebook 1.notes", 13 * DAY),
        ("Note/Notebook 2.notes", 20 * DAY),
        ("Note/Notebook 10.notes", 21 * DAY),
        ("Note/Recipes.notes", 50 * DAY),
        ("Note/Budget.notes", 80 * DAY),
        ("Note/Letters to write before the end of the year and some for after.notes", 400 * DAY),
        ("Note/Garden.notes", 3 * DAY),
        ("Shopping list.notes", 3 * HOUR),
        ("Ideas for the garden and the new shed behind the house.notes", 9 * DAY),
    ];
    let documents = [("Document/Nomad manual.pdf", 6 * DAY), ("Document/A room with a view.epub", 30 * DAY), ("Document/Scan 0042.pdf", 2 * HOUR), ("Document/trial.pdf", 2 * HOUR), ("Document/trial.epub", 400 * DAY), ("Tax form 2026.pdf", 16 * DAY)];
    for (path, ago) in notebooks.iter().chain(&documents).chain(&[("Note/Archive/", 0), ("Note/Archive/2025.notes", 0), ("EXPORT/", 0), ("Work/Minutes/", 0), ("Work/Agenda.notes", 0), ("Document/Slides from the autumn meeting.pdf", 45 * DAY), ("readme.txt", 70 * DAY), (".sncloud/state", 0)]) {
        put(root, path, *ago);
    }
    // Pictures for most; "Budget" and the EPUB wait for theirs, which never come.
    for (path, _) in notebooks.iter().filter(|(path, _)| !path.ends_with(".notes") || !path.contains("journal")).filter(|(path, _)| !path.contains("Budget")) {
        picture(root, path, &sheet(258, 344, false));
    }
    picture(root, "Document/Nomad manual.pdf", &sheet(258, 344, true));
    picture(root, "Tax form 2026.pdf", &sheet(243, 344, true));
    picture(root, "Document/Slides from the autumn meeting.pdf", &sheet(344, 194, true));
    // The cloud has most of it; some wait for the next sync, some it does not take.
    let waiting = ["Note/Meeting notes.notes", "Note/Garden.notes", "Note/Reading journal.notes", "Document/Scan 0042.pdf", "Shopping list.notes"];
    let marks: String = notebooks.iter().chain(&documents).map(|(path, _)| *path).chain(["Note/Archive/2025.notes", "Document/Slides from the autumn meeting.pdf", "readme.txt"]).map(|path| {
        let mark = if waiting.contains(&path) { "waiting" } else if path.ends_with(".txt") || path.starts_with("Tax") { "local" } else { "synced" };
        format!("{mark}\t{path}\n")
    }).collect();
    fs::write(root.join("marks"), marks).unwrap();
    fs::write(root.join("no-thumbs"), "").unwrap();
    fs::write(root.join("state/home.txt"), format!("sort=name\n{}", RECENT.map(|path| format!("recent={path}\n")).concat())).unwrap();
}

/// Every screen once, by the touches that lead to it.
fn screens(width: i32, height: i32) {
    let (root, env) = made_up();
    lived_in(&root);
    let mut tablet = Tablet::start(root, env, width, height);
    tablet.settle();
    tablet.shot("recent");
    // What was opened, the last first, whatever folder it is in; and no folder.
    assert_eq!(tablet.home.entries.iter().map(|entry| tablet.home.below(&entry.path).unwrap()).collect::<Vec<_>>(), RECENT);
    // A swipe to the left turns the page, one to the right turns it back; a tap on the pager too.
    let middle = (width / 2, height / 2);
    tablet.swipe(middle, (middle.0 - 400, middle.1 + 30));
    assert_eq!(tablet.home.page, 1);
    tablet.shot("recent-2");
    tablet.swipe(middle, (middle.0 - 400, middle.1));
    tablet.swipe(middle, (middle.0 + 400, middle.1));
    tablet.swipe(middle, (middle.0, middle.1 + 400));
    assert_eq!(tablet.home.page, 0);
    tablet.hit(Hit::Page(true));
    tablet.hit(Hit::Page(false));
    assert_eq!(tablet.home.page, 0);
    tablet.hit(Hit::Select);
    tablet.tile("Nomad manual");
    tablet.shot("recent-select");
    // While tiles are being chosen there is no way out of the page but the cross.
    assert!(!tablet.home.hits.iter().any(|(_, hit)| matches!(hit, Hit::Go(_) | Hit::NewNotebook)));
    tablet.hit(Hit::Close);

    // The button leads to the files.
    tablet.hit(Hit::Go(View::Folder));
    tablet.settle();
    tablet.shot("top");
    assert_eq!(names(&tablet.home.entries)[..4], ["Document", "EXPORT", "Note", "Work"]);
    tablet.tile("Note");
    tablet.settle();
    tablet.shot("folder");
    assert_eq!(tablet.home.entries.len(), 12);
    tablet.hit(Hit::Page(true));
    tablet.shot("folder-2");
    tablet.hit(Hit::Page(false));

    tablet.hit(Hit::Select);
    tablet.shot("select-none");
    tablet.tile("Meeting notes");
    tablet.tile("Notebook 2");
    tablet.shot("select");
    tablet.hit(Hit::Delete);
    tablet.shot("delete");
    // Cancel: still selecting, both still ticked.
    tablet.hit(Hit::Close);
    assert!(matches!(&tablet.home.mode, Mode::Select(chosen) if chosen.len() == 2));
    tablet.hit(Hit::Move);
    tablet.shot("move");
    tablet.hit(Hit::Close);
    tablet.tile("Notebook 2");
    tablet.hit(Hit::Rename);
    tablet.shot("rename");
    tablet.hit(Hit::Close);
    assert_eq!(tablet.home.mode, Mode::Browse);

    tablet.hit(Hit::Plus);
    tablet.shot("menu");
    tablet.hit(Hit::Close);
    tablet.hit(Hit::Select);
    tablet.tile("Archive");
    tablet.tile("Garden");
    tablet.hit(Hit::Favour);
    tablet.shot("starred");
    tablet.hit(Hit::Select);
    tablet.tile("Garden");
    tablet.shot("select-starred");
    tablet.hit(Hit::Close);
    tablet.hit(Hit::Up);
    tablet.hit(Hit::Go(View::Notes));
    tablet.settle();
    tablet.shot("notes");
    assert!(tablet.home.entries.len() == 15 && tablet.home.entries.iter().all(|entry| entry.kind == Kind::Notebook));
    tablet.hit(Hit::Go(View::Books));
    tablet.settle();
    tablet.shot("books");
    assert_eq!(names(&tablet.home.entries), ["A room with a view", "trial"]);
    tablet.hit(Hit::Go(View::Favourites));
    tablet.settle();
    tablet.hit(Hit::Plus);
    tablet.shot("favourites-sort");
    tablet.hit(Hit::Sort(Order::Size));
    tablet.shot("favourites");
    tablet.home.kept.favourites.clear();
    tablet.home.away = true;
    tablet.tick();
    tablet.shot("no-favourites");
    tablet.hit(Hit::Plus);
    tablet.hit(Hit::Sort(Order::Name));
    tablet.hit(Hit::Go(View::Folder));
    tablet.tile("Note");
    tablet.settle();
    tablet.hit(Hit::Plus);
    tablet.hit(Hit::NewNotebook);
    assert_eq!(tablet.home.field.text(), "Notebook 3");
    tablet.shot("form");
    tablet.name("recipes");
    tablet.key(Key::Backspace);
    tablet.key(Key::Enter);
    assert_eq!(tablet.home.complaint, "");
    tablet.hit(Hit::Plus);
    tablet.hit(Hit::NewNotebook);
    tablet.name("Notebook 2");
    tablet.hit(Hit::Submit);
    tablet.shot("form-taken");
    assert_eq!(tablet.home.complaint, files::TAKEN);
    tablet.hit(Hit::Close);

    tablet.hit(Hit::Up);
    tablet.tile("Document");
    tablet.settle();
    tablet.shot("documents");
    tablet.hit(Hit::Up);
    tablet.tile("EXPORT");
    tablet.shot("empty");
    tablet.hit(Hit::Up);
    tablet.tile("readme.txt");
    tablet.shot("cannot-open");
    assert_eq!(tablet.home.said.as_deref(), Some("This kind of file cannot be opened here."));

    fs::write(tablet.root.join("hold"), "").unwrap();
    tablet.hit(Hit::Sync);
    assert!(tablet.home.said.is_none() && tablet.home.syncing && tablet.home.wait() <= Some(Duration::from_secs(1)));
    tablet.shot("syncing");
    fs::remove_file(tablet.root.join("hold")).unwrap();
    tablet.settle();
    tablet.shot("synced");
    assert_eq!(tablet.home.said.as_deref(), Some("3 notebooks fetched, 1 sent."));
}

/// The first day: the two folders the system makes, and nothing in them.
fn first_day(width: i32, height: i32) {
    let (root, env) = made_up();
    put(&root, "Note/", 0);
    put(&root, "Document/", 0);
    fs::write(root.join("cloud"), "logged_in=no\nstate=never\n").unwrap();
    let mut tablet = Tablet::start(root, env, width, height);
    tablet.settle();
    tablet.shot("first-day");
    // The way to the first notebook is there while nothing was opened (the plus leads there too), among all files and among the notes.
    let ways = |tablet: &Tablet| tablet.home.hits.iter().filter(|(_, hit)| *hit == Hit::NewNotebook).count();
    assert_eq!(ways(&tablet), 2);
    tablet.hit(Hit::Go(View::Folder));
    tablet.shot("first-day-files");
    assert_eq!(ways(&tablet), 1);
    tablet.hit(Hit::Go(View::Notes));
    tablet.shot("no-notes");
    // The button leads to the form; the notebook goes to Note and is opened.
    tablet.hit(Hit::NewNotebook);
    assert_eq!(tablet.home.field.text(), "Notebook 1");
    tablet.key(Key::Enter);
    assert_eq!(tablet.log("opened", 1), [format!("notes {}", tablet.root.join("files/Note/Notebook 1.notes").display())]);
    // With something in a folder the invitation is gone; on the first screen only the plus is left.
    put(&tablet.root.clone(), "Note/Notebook 1.notes", 0);
    tablet.tick();
    assert_eq!(ways(&tablet), 0);
    tablet.hit(Hit::Up);
    assert_eq!((names(&tablet.home.entries), ways(&tablet)), (vec!["Notebook 1"], 1));
    // It leads straight to the form, and back from that is the first screen.
    tablet.hit(Hit::NewNotebook);
    assert_eq!(tablet.home.field.text(), "Notebook 2");
    tablet.hit(Hit::Close);
    assert_eq!((&tablet.home.mode, tablet.home.view), (&Mode::Browse, View::Recent));
}

#[test]
fn every_screen_upright() {
    first_day(1404, 1872);
    screens(1404, 1872);
}

#[test]
fn every_screen_lying() {
    first_day(1872, 1404);
    screens(1872, 1404);
}

#[test]
fn a_day_with_the_files() {
    let (root, env) = made_up();
    for path in ["Note/Plan.notes", "Note/Lecture.note", "Note/Lecture.notes", "Note/Old/", "Document/Manual.pdf", "Document/table.xlsx", "EXPORT/"] {
        put(&root, path, HOUR);
    }
    let mut tablet = Tablet::start(root, env, 1404, 1872);
    tablet.settle();
    // On the first screen there is no way back; in the files there is, in a folder and out of the top one.
    let back = |tablet: &Tablet| tablet.home.hits.iter().any(|(_, hit)| *hit == Hit::Up);
    assert!(!back(&tablet));
    tablet.hit(Hit::Go(View::Folder));
    assert!(tablet.home.top() && back(&tablet));
    tablet.tile("Document");
    assert!(tablet.home.dir.ends_with("Document") && back(&tablet));

    // A new notebook from Document goes to Note, opens at once, and the person is told where it is.
    tablet.hit(Hit::Plus);
    tablet.hit(Hit::NewNotebook);
    assert_eq!(tablet.home.field.text(), "Notebook 1");
    tablet.name("ideas");
    tablet.key(Key::Enter);
    assert_eq!(tablet.log("opened", 1), [format!("notes {}", tablet.root.join("files/Note/ideas.notes").display())]);
    assert_eq!((tablet.home.said.as_deref(), &tablet.home.mode, tablet.home.kept.recent[0].as_str()), (Some("The notebook is in Note."), &Mode::Browse, "Note/ideas.notes"));
    // `notes` makes the file; the home screen sees it when it looks again.
    put(&tablet.root.clone(), "Note/ideas.notes", 0);
    tablet.tick();
    tablet.hit(Hit::Up);
    tablet.hit(Hit::Up);
    assert_eq!((tablet.home.view, names(&tablet.home.entries)), (View::Recent, vec!["ideas"]));

    // A new folder, by the panel; a taken name and one with a slash stay in the form.
    tablet.hit(Hit::Go(View::Folder));
    tablet.tile("Note");
    tablet.hit(Hit::Plus);
    tablet.hit(Hit::NewFolder);
    assert_eq!(tablet.home.field.text(), "Folder 1");
    tablet.name("old");
    tablet.key(Key::Enter);
    assert_eq!(tablet.home.mode, Mode::Browse);
    tablet.hit(Hit::Plus);
    tablet.hit(Hit::NewFolder);
    tablet.name("old");
    tablet.hit(Hit::Submit);
    assert_eq!((tablet.home.complaint.as_str(), &tablet.home.mode), (files::TAKEN, &Mode::Form(Form::Folder)));
    tablet.name("");
    tablet.hit(Hit::Submit);
    assert_eq!(tablet.home.complaint, "Type a name.");
    tablet.hit(Hit::Close);
    assert_eq!(tablet.files("Note"), ["Lecture.note", "Lecture.notes", "Old", "Plan.notes", "ideas.notes", "old"]);
    assert_eq!(names(&tablet.home.entries), ["Old", "old", "ideas", "Lecture", "Plan"]);

    // Rename is for one; the others for one or more, and for none nothing.
    tablet.hit(Hit::Select);
    tablet.shot("select-none");
    assert!(![Hit::Rename, Hit::Move, Hit::Duplicate, Hit::Send, Hit::Delete].iter().any(|hit| tablet.home.hits.iter().any(|(_, drawn)| drawn == hit)));
    tablet.tile("Lecture");
    tablet.tile("Plan");
    assert!(!tablet.home.hits.iter().any(|(_, hit)| *hit == Hit::Rename) && tablet.home.hits.iter().any(|(_, hit)| *hit == Hit::Move));
    // Files can be sent, a folder cannot.
    let sends = |tablet: &Tablet| tablet.home.hits.iter().any(|(_, hit)| *hit == Hit::Send);
    assert!(sends(&tablet));
    tablet.shot("select-send");
    tablet.tile("Old");
    assert!(!sends(&tablet));
    tablet.tile("Old");
    tablet.tile("Plan");
    tablet.hit(Hit::Rename);
    assert_eq!(tablet.home.field.text(), "Lecture");
    tablet.name("plan");
    tablet.key(Key::Enter);
    assert_eq!(tablet.home.mode, Mode::Browse, "{}", tablet.home.complaint);
    tablet.hit(Hit::Select);
    tablet.tile("plan");
    tablet.hit(Hit::Rename);
    tablet.name("ideas");
    tablet.key(Key::Enter);
    assert_eq!(tablet.home.complaint, files::TAKEN);
    tablet.name("physics");
    tablet.key(Key::Enter);
    assert_eq!(tablet.files("Note"), ["Old", "Plan.notes", "ideas.notes", "old", "physics.note", "physics.notes"]);

    // Move two into a folder; the one that was opened is still in "Recent".
    tablet.hit(Hit::Select);
    tablet.tile("ideas");
    tablet.tile("physics");
    tablet.hit(Hit::Move);
    let Mode::MoveTo(_, folders, _) = &tablet.home.mode else { panic!("no list of folders") };
    assert_eq!(folders.iter().map(|(folder, depth)| (folder.file_name().unwrap().to_str().unwrap(), *depth)).collect::<Vec<_>>(), [("Document", 1), ("EXPORT", 1), ("Note", 1), ("Old", 2), ("old", 2)]);
    // Where they are already cannot be chosen.
    assert!(!tablet.home.hits.contains(&(Rect::new(0, BAR + 3 * ROW, 1404, ROW), Hit::Target(3))));
    tablet.hit(Hit::Target(4));
    assert_eq!((tablet.files("Note"), tablet.files("Note/Old")), (vec!["Old".into(), "Plan.notes".into(), "old".into()], vec!["ideas.notes".to_string(), "physics.note".into(), "physics.notes".into()]));
    assert_eq!((tablet.home.kept.recent[0].as_str(), &tablet.home.mode, &tablet.home.said), ("Note/Old/ideas.notes", &Mode::Browse, &None));
    // A folder is not offered itself, nor what is in it; to the top it can go.
    tablet.hit(Hit::Select);
    tablet.tile("Old");
    tablet.hit(Hit::Move);
    let Mode::MoveTo(_, folders, _) = &tablet.home.mode else { panic!("no list of folders") };
    assert_eq!(folders.len(), 4);
    tablet.hit(Hit::Target(0));
    assert!(tablet.root.join("files/Old/physics.notes").exists() && tablet.home.kept.recent[0] == "Old/ideas.notes");

    // Duplicate, then delete the copy and a folder after the question; "Cancel" deletes nothing.
    tablet.hit(Hit::Select);
    tablet.tile("Plan");
    tablet.hit(Hit::Duplicate);
    assert_eq!(tablet.files("Note"), ["Plan copy.notes", "Plan.notes", "old"]);
    tablet.hit(Hit::Select);
    tablet.tile("Plan copy");
    tablet.tile("old");
    tablet.hit(Hit::Delete);
    tablet.hit(Hit::Close);
    assert_eq!(tablet.files("Note").len(), 3);
    tablet.hit(Hit::Delete);
    tablet.hit(Hit::Confirm);
    assert_eq!((tablet.files("Note"), &tablet.home.mode, &tablet.home.said), (vec!["Plan.notes".to_string()], &Mode::Browse, &None));

    // What fails is said, with what to do.
    tablet.hit(Hit::Up);
    tablet.tile("Document");
    fs::set_permissions(tablet.root.join("files/Document"), fs::Permissions::from_mode(0o555)).unwrap();
    tablet.hit(Hit::Select);
    tablet.tile("Manual");
    tablet.hit(Hit::Duplicate);
    assert_eq!(tablet.home.said.as_deref(), Some("Could not duplicate “Manual”. Restart the tablet and try again."));
    fs::set_permissions(tablet.root.join("files/Document"), fs::Permissions::from_mode(0o755)).unwrap();
    // The next touch takes the notice away, and does what it is for.
    tablet.tile("table.xlsx");
    assert_eq!(tablet.home.said.as_deref(), Some("This kind of file cannot be opened here."));
    tablet.tile("Manual");
    assert!(tablet.home.said.is_none());
    assert_eq!(tablet.log("opened", 2)[1], format!("reader {}", tablet.root.join("files/Document/Manual.pdf").display()));

    // The order is remembered.
    tablet.hit(Hit::Up);
    tablet.tile("Old");
    assert_eq!(names(&tablet.home.entries), ["ideas", "physics"]);
    put(&tablet.root.clone(), "Old/physics.notes", -60);
    tablet.hit(Hit::Plus);
    tablet.hit(Hit::Sort(Order::Changed));
    assert_eq!(names(&tablet.home.entries), ["physics", "ideas"]);
    assert!(fs::read_to_string(tablet.root.join("state/home.txt")).unwrap().starts_with("sort=changed\n"));
    assert_eq!(Home::new(tablet.home.env.clone()).kept.order, Order::Changed);
    // A touch beside the panel closes it and does nothing else.
    tablet.hit(Hit::Plus);
    tablet.tap((200, 1200));
    assert_eq!((&tablet.home.mode, tablet.log("opened", 2).len()), (&Mode::Browse, 2));

    // A sync that fails says what `settings sync` said last; a second touch meanwhile starts no second one.
    fs::write(tablet.root.join("offline"), "").unwrap();
    tablet.hit(Hit::Sync);
    tablet.hit(Hit::Sync);
    tablet.settle();
    assert_eq!(tablet.home.said.as_deref(), Some("No connection. Turn on Wi-Fi and try again."));
}

#[test]
fn the_screen_changes_only_when_something_did() {
    let (root, env) = made_up();
    put(&root, "Note/Plan.notes", HOUR);
    put(&root, "Shopping.notes", HOUR);
    let mut tablet = Tablet::browse(root, env, 1404, 1872);
    tablet.settle();
    assert!((0..3).all(|_| !tablet.tick()));
    // A hovering pen changes nothing and opens nothing; its lifting without a touch neither.
    let before = tablet.screen.pixels().to_vec();
    let mut canvas = tablet.screen.canvas();
    for event in [Pen::Move { x: 200.0, y: 400.0 }, Pen::Up, Pen::Device("/dev/input/event2".into()), Pen::Move { x: 210.0, y: 410.0 }] {
        tablet.home.pen(&mut canvas, event);
    }
    assert!(canvas.damage().is_none() && tablet.screen.pixels() == before && tablet.home.dir.ends_with("files"));
    // Its tip is a finger: down and up on the folder opens it.
    let mut canvas = tablet.screen.canvas();
    tablet.home.pen(&mut canvas, Pen::Down { x: 200.0, y: 400.0, eraser: false });
    assert!(canvas.damage().is_none());
    tablet.home.pen(&mut canvas, Pen::Up);
    assert!(canvas.damage().is_some() && tablet.home.dir.ends_with("Note"));

    // A file that appears is seen at the next look at the folder, which is not at every tick.
    tablet.settle();
    put(&tablet.root.clone(), "Note/New.notes", 0);
    assert!(!tablet.tick());
    tablet.home.read = Instant::now() - Duration::from_secs(5);
    tablet.tick();
    assert_eq!(names(&tablet.home.entries), ["New", "Plan"]);
    tablet.settle();
    tablet.home.read = Instant::now() - Duration::from_secs(5);
    assert!(!tablet.tick());
    // While another program has the screen, every tick looks.
    tablet.tile("Plan");
    assert!(tablet.home.away && tablet.home.wait() == Some(Duration::from_secs(1)));
    fs::remove_file(tablet.root.join("files/Note/New.notes")).unwrap();
    assert!(tablet.tick() && names(&tablet.home.entries) == ["Plan"]);
    // The folder shown went away (a sync took it): back to the top.
    fs::remove_dir_all(tablet.root.join("files/Note")).unwrap();
    tablet.tick();
    assert!(tablet.home.top() && names(&tablet.home.entries) == ["Shopping"]);
}

#[test]
fn marks_of_the_cloud() {
    assert_eq!(
        files::marks("synced\tNote/a b.notes\nwaiting\tNote/Old/c.note\nlocal\tx.txt\nnew\ty\nsynced no tab\n\nwaiting\t\n"),
        [("Note/a b.notes".to_string(), Mark::Synced), ("Note/Old/c.note".into(), Mark::Waiting), ("x.txt".into(), Mark::Local)]
    );
    assert!(files::marks("").is_empty() && files::marks("sncloud: not logged in\n").is_empty());

    // The tick box is at the top of a picture, the mark at its foot: on a page upright, a page
    // lying and a folder they keep apart; on a picture too low for both the mark gives way.
    for (picture, folder) in [(Rect::new(64, 172, 258, 344), false), (Rect::new(64, 322, 344, 194), false), (Rect::new(64, 208, 258, 308), true)] {
        let (tick, mark) = (tick_box(picture), mark_box(picture, folder, true).expect("room for both"));
        assert!(tick.y + tick.h < mark.y && mark.x > picture.x && mark.x + mark.w <= picture.x + picture.w && mark.y + mark.h <= picture.y + picture.h, "{picture:?}");
    }
    let low = Rect::new(0, 0, 344, 110);
    assert!(mark_box(low, false, true).is_none() && mark_box(low, false, false).is_some());

    let (root, env) = made_up();
    for path in ["Note/Plan.notes", "Note/Lecture.note", "Note/Lecture.notes", "Note/Old/deep/x.notes", "Note/Done/y.notes", "Document/trial.pdf", "Document/trial.epub", "Document/table.xlsx", "Document/Annual report of the garden club.pdf", "Shopping.notes"] {
        put(&root, path, HOUR);
    }
    let marks = "synced\tNote/Plan.notes\nsynced\tNote/Lecture.note\nlocal\tNote/Lecture.notes\nwaiting\tNote/Old/deep/x.notes\nsynced\tNote/Done/y.notes\nsynced\tDocument/trial.pdf\nwaiting\tDocument/trial.epub\nlocal\tDocument/table.xlsx\n";
    fs::write(root.join("marks"), marks).unwrap();
    fs::write(root.join("state/home.txt"), "recent=Note/Plan.notes\nrecent=Document/trial.epub\nrecent=Document/Annual report of the garden club.pdf\n").unwrap();
    fs::write(root.join("no-thumbs"), "").unwrap();
    let mut tablet = Tablet::start(root, env, 1404, 1872);
    let mark = |tablet: &Tablet, name: &str, kind: Kind| tablet.home.mark_of(tablet.home.entries.iter().find(|entry| entry.name == name && entry.kind == kind).unwrap_or_else(|| panic!("no {name}")));

    // Asked off the drawing thread: nothing is known at first; the answer is one change of the screen.
    assert!(tablet.home.marks.is_empty() && tablet.home.marking == 1 && tablet.home.wait() == Some(Duration::from_millis(200)));
    tablet.settle();
    assert_eq!(tablet.home.marks.len(), 8);
    assert_eq!(tablet.log("marked", 1)[0], tablet.root.join("files").to_str().unwrap());
    assert_eq!(tablet.home.entries.iter().map(|entry| tablet.home.mark_of(entry)).collect::<Vec<_>>(), [Some(Mark::Synced), Some(Mark::Waiting), None]);
    tablet.shot("marks-recent");
    tablet.hit(Hit::Go(View::Folder));
    tablet.settle();
    let without = tablet.screen.pixels().to_vec();
    // A folder waits if something in it does, however deep; a file the cloud was not told of has no mark.
    assert_eq!((mark(&tablet, "Note", Kind::Folder), mark(&tablet, "Document", Kind::Folder), mark(&tablet, "Shopping", Kind::Notebook)), (Some(Mark::Waiting), Some(Mark::Waiting), None));
    assert!(!tablet.tick());
    tablet.shot("marks-top");

    // In a folder the marks are there at once, from what is known; the cloud program is asked again,
    // always about the whole files folder, where it keeps its list.
    tablet.tile("Note");
    assert_eq!((mark(&tablet, "Plan", Kind::Notebook), mark(&tablet, "Old", Kind::Folder), mark(&tablet, "Done", Kind::Folder)), (Some(Mark::Synced), Some(Mark::Waiting), None));
    // A Supernote notebook has the mark of the file itself, not of what is kept beside it.
    assert_eq!(mark(&tablet, "Lecture", Kind::Notebook), Some(Mark::Synced));
    tablet.settle();
    assert_eq!(tablet.log("marked", 3), [tablet.root.join("files").to_str().unwrap(); 3]);
    // Selecting: tick boxes and marks on the same tiles.
    tablet.hit(Hit::Select);
    tablet.tile("Plan");
    tablet.shot("marks-select");
    tablet.hit(Hit::Close);

    // Two files of one name are told apart by the kind before the date; a notebook has only the date.
    tablet.hit(Hit::Up);
    tablet.tile("Document");
    tablet.settle();
    assert_eq!(names(&tablet.home.entries), ["Annual report of the garden club", "table.xlsx", "trial", "trial"]);
    let lines: Vec<(String, String)> = tablet.home.entries.iter().skip(1).map(|entry| tablet.home.line(entry)).collect();
    assert_eq!(lines, [("File".to_string(), "Today 13:32".to_string()), ("EPUB".into(), "Today 13:32".into()), ("PDF".into(), "Today 13:32".into())]);
    assert_eq!((mark(&tablet, "table.xlsx", Kind::Other), mark(&tablet, "trial", Kind::Epub), mark(&tablet, "trial", Kind::Pdf)), (Some(Mark::Local), Some(Mark::Waiting), Some(Mark::Synced)));
    tablet.shot("marks");

    // After a sync the cloud program is asked again: a changed answer is one change of the screen.
    fs::write(tablet.root.join("marks"), marks.replace("waiting\tDocument", "synced\tDocument")).unwrap();
    let asked = tablet.log("marked", 1).len();
    tablet.hit(Hit::Sync);
    tablet.settle();
    assert!(tablet.log("marked", asked + 1).len() > asked && !tablet.tick());
    assert_eq!(mark(&tablet, "trial", Kind::Epub), Some(Mark::Synced));
    assert_eq!(tablet.home.marks.get("Note/Old/deep/x.notes"), Some(&Mark::Waiting));
    tablet.hit(Hit::Up);
    tablet.settle();
    assert_eq!((mark(&tablet, "Note", Kind::Folder), mark(&tablet, "Document", Kind::Folder)), (Some(Mark::Waiting), None));
    assert_eq!(tablet.home.line(&tablet.home.entries[0]), (String::new(), "4 items".to_string()));
    assert_eq!(tablet.home.line(&tablet.home.entries[2]), (String::new(), "Today 13:32".to_string()));

    // The cloud program fails (nobody is logged in): no marks, and the screen as it was without them.
    fs::remove_file(tablet.root.join("marks")).unwrap();
    tablet.tile("Note");
    tablet.hit(Hit::Up);
    tablet.settle();
    assert!(tablet.home.marks.is_empty() && mark(&tablet, "Note", Kind::Folder).is_none());
    tablet.home.said = None;
    let mut canvas = tablet.screen.canvas();
    tablet.home.render(&mut canvas);
    assert!(tablet.screen.pixels() != without, "the marks are gone");
}

/// Everything under `folder`, links as links.
fn tree(folder: &Path) -> Vec<String> {
    let mut all = Vec::new();
    for inside in fs::read_dir(folder).unwrap() {
        let (path, about) = (inside.as_ref().unwrap().path(), inside.unwrap().file_type().unwrap());
        all.push(format!("{}{}", path.display(), if about.is_symlink() { " ->" } else { "" }));
        if about.is_dir() {
            all.extend(tree(&path));
        }
    }
    all.sort();
    all
}

#[test]
fn links_are_not_followed() {
    let (root, env) = made_up();
    let outside = root.join("outside");
    fs::create_dir_all(outside.join("deep")).unwrap();
    fs::write(outside.join("secret.notes"), "secret").unwrap();
    fs::write(outside.join("deep/paper.pdf"), "paper").unwrap();
    let untouched = tree(&outside);
    for path in ["Note/Plan.notes", "Work/a.notes", "Document/"] {
        put(&root, path, HOUR);
    }
    let link = |to: &Path, at: &str| std::os::unix::fs::symlink(to, env.files.join(at)).unwrap();
    let is_link = |at: &str| fs::symlink_metadata(env.files.join(at)).is_ok_and(|about| about.is_symlink());
    link(&outside, "Escape");
    link(&outside.join("secret.notes"), "secret.notes");
    link(&outside, "Work/out");
    link(&root.join("nowhere"), "broken.pdf");
    let entry = |path: &str| files::entry(&env.files.join(path)).unwrap_or_else(|| panic!("no {path}"));

    // A link is a file that cannot be opened, whatever it points to; nothing is counted or listed through it.
    let top = files::list(&env.files, Order::Name, false);
    assert_eq!(names(&top), ["Document", "Note", "Work", "broken.pdf", "Escape", "secret.notes"]);
    assert!(top[3..].iter().all(|entry| entry.kind == Kind::Other && entry.kind.program().is_none()));
    assert_eq!(top[2].about, "2 items");
    assert_eq!(files::folders(&env.files, 1).len(), 3);
    assert!(files::entry(&env.files.join("Escape/secret.notes")).is_some(), "the file system would follow it");
    assert!(files::plain(&env.files, &env.files.join("Escape")) && files::plain(&env.files, &env.files.join("Work/a.notes")));
    assert!(!files::plain(&env.files, &env.files.join("Escape/secret.notes")) && !files::plain(&env.files, &env.files.join("Work/out/deep")) && !files::plain(&env.files, &outside));

    // On the screen: a touch opens nothing, no picture is asked for, and what was "opened" through one is not shown as recent.
    fs::write(env.state.join("home.txt"), "recent=Escape/secret.notes\nrecent=Work/out/deep/paper.pdf\nrecent=secret.notes\nrecent=Note/Plan.notes\n").unwrap();
    let mut tablet = Tablet::start(root.clone(), env.clone(), 1404, 1872);
    tablet.settle();
    assert_eq!(names(&tablet.home.entries), ["Plan"]);
    tablet.hit(Hit::Go(View::Folder));
    for name in ["Escape", "secret.notes", "broken.pdf"] {
        tablet.tile(name);
        assert_eq!((tablet.home.said.as_deref(), tablet.home.top(), tablet.home.away), (Some("This kind of file cannot be opened here."), true, false));
    }
    tablet.shot("link");
    assert_eq!(tablet.home.line(&tablet.home.entries[4]).0, "File");
    assert_eq!(tablet.log("thumbed", 1), [format!("notes {} 344 344", env.files.join("Note/Plan.notes").display())]);
    assert!(!root.join("opened").exists());
    // It is not offered as a place to move to, and nothing is moved into it.
    tablet.hit(Hit::Select);
    tablet.tile("Note");
    tablet.hit(Hit::Move);
    let Mode::MoveTo(_, folders, _) = &tablet.home.mode else { panic!("no list of folders") };
    assert_eq!(folders.iter().map(|(folder, _)| folder.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["Document", "Work"]);
    tablet.hit(Hit::Close);
    tablet.hit(Hit::Close);
    assert_eq!(files::move_to(&entry("Note/Plan.notes"), &env.files.join("Escape")), Err("That folder is no longer there.".into()));
    assert_eq!(files::move_to(&entry("Note/Plan.notes"), &env.files.join("Work/out")), Err("That folder is no longer there.".into()));

    // Duplicate: the link itself, also inside a folder; nothing it points to is read or written.
    assert_eq!(files::duplicate(&entry("Escape")), Ok(env.files.join("Escape copy")));
    assert_eq!(files::duplicate(&entry("Work")), Ok(env.files.join("Work copy")));
    assert_eq!(files::duplicate(&entry("broken.pdf")), Ok(env.files.join("broken.pdf copy")));
    assert!(is_link("Escape copy") && is_link("Work copy/out") && is_link("broken.pdf copy") && fs::read_link(env.files.join("Work copy/out")).unwrap() == outside);
    assert_eq!(fs::read_to_string(env.files.join("Work copy/a.notes")).unwrap(), "Work/a.notes");
    // Move and rename: the link goes, what it points to stays.
    assert_eq!(files::move_to(&entry("secret.notes"), &env.files.join("Document")), Ok(env.files.join("Document/secret.notes")));
    assert_eq!(files::rename(&entry("Escape copy"), "Way out"), Ok(env.files.join("Way out")));
    assert!(is_link("Document/secret.notes") && is_link("Way out") && !is_link("secret.notes"));
    // Delete: the link, by the screen; and a folder with one in it.
    tablet.tick();
    tablet.home.read = Instant::now() - Duration::from_secs(5);
    tablet.tick();
    tablet.hit(Hit::Select);
    for name in ["Escape", "Way out", "Work copy", "broken.pdf"] {
        tablet.tile(name);
    }
    tablet.hit(Hit::Delete);
    tablet.hit(Hit::Confirm);
    assert_eq!((tablet.home.said.as_deref(), tablet.files("")), (None, vec![".thumbs".to_string(), "Document".into(), "Note".into(), "Work".into(), "broken.pdf copy".into()]));

    // The folder shown is replaced by a link (a sync, a mistake): back to the top, and the link is a file.
    tablet.tile("Work");
    // Its picture is made before the folder of pictures becomes a link, below.
    tablet.settle();
    fs::remove_dir_all(env.files.join("Work")).unwrap();
    link(&outside, "Work");
    tablet.home.away = true;
    tablet.tick();
    assert!(tablet.home.top() && tablet.home.entries.iter().any(|entry| entry.name == "Work" && entry.kind == Kind::Other));
    // A new notebook does not go through a link called Note.
    fs::remove_dir_all(env.files.join("Note")).unwrap();
    link(&outside, "Note");
    assert_eq!(files::new_notebook(&env.files, &env.files, "Diary"), Err("“Note” is not a folder. Delete it and try again.".into()));
    tablet.home.away = true;
    tablet.tick();
    tablet.hit(Hit::Plus);
    tablet.hit(Hit::NewNotebook);
    tablet.key(Key::Enter);
    assert_eq!((tablet.home.said.as_deref(), &tablet.home.mode, root.join("opened").exists()), (Some("“Note” is not a folder. Delete it and try again."), &Mode::Browse, false));

    // A link in place of the folder of pictures: no picture is written or removed through it.
    fs::remove_dir_all(env.files.join(".thumbs")).unwrap();
    link(&outside, ".thumbs");
    put(&root, "Document/New.notes", 0);
    tablet.tile("Document");
    tablet.settle();
    assert_eq!(tablet.home.failed.len(), 1);
    thumbs::forget(&env.files.join(".thumbs"), "secret.notes", None);

    // Whatever was done: outside the files folder nothing changed.
    assert_eq!(tree(&outside), untouched);
}

#[test]
fn what_is_locked_shows_a_lock_and_nothing_of_itself() {
    let (root, env) = made_up();
    for path in ["Diary.note", "Diary.notes", "Plan.notes", "Letter.pdf", "Private/Inside.notes", "Shelf/Sealed.note", "Shelf/Free.notes", "Open/x.notes"] {
        put(&root, path, HOUR);
    }
    // Opened before, and a picture of its first page kept, from before it was locked.
    fs::write(env.state.join("home.txt"), "sort=name\nrecent=Diary.note\n").unwrap();
    picture(&root, "Diary.note", &sheet(258, 344, false));
    let (files, thumbs) = (env.files.clone(), env.files.join(".thumbs"));
    let diary = files.join("Diary.note");
    let mut tablet = Tablet::browse(root.clone(), env, 1404, 1872);
    tablet.settle();
    assert!(tablet.home.pictures.contains_key(&diary) && tablet.files(".thumbs").len() == 3 && tablet.log("thumbed", 2).len() == 2);
    let unlocked = tablet.screen.pixels().to_vec();

    // The Supernote software's locks, as `ui::lock` is told of them.
    fs::write(files.join(ui::lock::LIST), "Diary.note\n/storage/emulated/0/Letter.pdf\nPrivate\nShelf/Sealed.note\n").unwrap();
    tablet.home.away = true;
    tablet.tick();
    tablet.settle();
    let entry = |path: &str| files::entry(&files.join(path)).unwrap_or_else(|| panic!("no {path}"));
    assert_eq!(tablet.home.entries.iter().filter(|entry| entry.locked).map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["Private", "Diary", "Letter"]);
    // No picture of them: the kept ones are removed, none is shown, none is asked for, also
    // when the file changes; and a folder does not say how much it holds.
    assert_eq!(tablet.files(".thumbs"), [thumbs::name("Plan.notes", 10, NOW - HOUR)]);
    assert!(tablet.home.pictures.len() == 1 && tablet.home.pictures.contains_key(&files.join("Plan.notes")) && tablet.screen.pixels() != unlocked);
    assert_eq!((entry("Private").about, entry("Shelf").about, tablet.home.line(&entry("Private")).1), (String::new(), "2 notebooks".to_string(), "Locked".to_string()));
    assert_eq!((tablet.home.line(&entry("Diary.note")).0, tablet.home.line(&entry("Letter.pdf")).0, tablet.home.line(&entry("Plan.notes")).0), ("Locked".into(), "Locked".into(), String::new()));
    put(&root, "Diary.notes", 0);
    tablet.home.away = true;
    tablet.tick();
    tablet.settle();
    assert!(tablet.files(".thumbs").len() == 1 && tablet.log("thumbed", 2).len() == 2 && !thumbs.join(thumbs::name("Diary.note", 20, NOW)).exists());
    tablet.shot("locked");

    // A touch says where it opens, and starts nothing; a locked folder is not gone into.
    for name in ["Diary", "Letter", "Private"] {
        tablet.tile(name);
        assert_eq!((tablet.home.said.clone(), tablet.home.dir.clone()), (Some(ui::lock::shut(name)), files.clone()), "{name}");
    }
    tablet.shot("locked-said");
    tablet.hit(Hit::Up);
    assert!(tablet.home.entries.len() == 1 && tablet.home.entries[0].locked);
    tablet.tile("Diary");
    assert_eq!(tablet.home.said, Some(ui::lock::shut("Diary")));
    assert!(!root.join("opened").exists());
    tablet.hit(Hit::Go(View::Folder));
    // Nor is it a place to move things to.
    assert!(files::folders(&files, 1).iter().all(|(folder, _)| !folder.starts_with(files.join("Private"))));

    // It stays as it is and where it is, and so does a folder with something locked in it.
    let before = tree(&files);
    for path in ["Diary.note", "Letter.pdf", "Private", "Shelf", "Shelf/Sealed.note"] {
        let (entry, refused) = (entry(path), Err(ui::lock::kept(&entry(path).name)));
        assert_eq!(files::rename(&entry, "Other"), refused.clone().map(|()| PathBuf::new()), "{path}");
        assert_eq!(files::move_to(&entry, &files.join("Open")), refused.clone().map(|()| PathBuf::new()), "{path}");
        assert_eq!(files::duplicate(&entry), refused.clone().map(|()| PathBuf::new()), "{path}");
        assert_eq!(files::delete(&entry), refused, "{path}");
    }
    tablet.hit(Hit::Select);
    tablet.tile("Diary");
    tablet.hit(Hit::Duplicate);
    assert_eq!(tablet.home.said, Some(ui::lock::kept("Diary")));
    assert_eq!(tree(&files), before);
    // What is not locked goes on as ever, beside it.
    assert_eq!(files::rename(&entry("Shelf/Free.notes"), "Loose"), Ok(files.join("Shelf/Loose.notes")));

    // The tablet's next start does not open it again either, though it was the last one
    // opened: the first screen is shown.
    let env = tablet.home.env.clone();
    for last in ["Diary.notes", "Diary.note", "Letter.pdf", "Private/Inside.notes"] {
        ui::last::keep(&env.state, &files.join(last)).unwrap();
        assert_eq!(resume(&env, Duration::from_secs(60)), None, "{last}");
    }
    assert!(!root.join("opened").exists() && !env.state.join("opening").exists());

    // A folder that is locked while it is shown is left.
    tablet.tile("Open");
    assert_eq!(tablet.home.dir, files.join("Open"));
    fs::write(files.join(ui::lock::LIST), "Open\n").unwrap();
    tablet.home.away = true;
    tablet.tick();
    assert_eq!(tablet.home.dir, files);
}

#[test]
fn what_the_supernote_software_locked_is_locked_here() {
    // The files are Android's storage, and beside it is the Supernote software's own list of
    // what is locked (a made-up one, of `ui/fixtures/make.py`): only its log names the diary.
    let (root, mut env) = made_up();
    env.files = root.join("android/media/0");
    let lists = root.join("android/data/com.example.inbox/databases");
    fs::create_dir_all(env.files.join("Note")).unwrap();
    fs::create_dir_all(&lists).unwrap();
    let [diary, plans] = ["Diary.note", "Plans.note"].map(|name| env.files.join("Note").join(name));
    fs::write(&diary, "diary").unwrap();
    fs::write(&plans, "plans").unwrap();
    for (from, to) in [("wal.db", "file_manage.db"), ("wal.db-wal", "file_manage.db-wal")] {
        fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/fixtures").join(from), lists.join(to)).unwrap();
    }
    let mut tablet = Tablet::browse(root.clone(), env, 1404, 1872);
    tablet.tile("Note");
    tablet.settle();
    assert_eq!(tablet.home.entries.iter().map(|entry| (entry.name.as_str(), entry.locked)).collect::<Vec<_>>(), [("Diary", true), ("Plans", false)]);
    assert_eq!((tablet.home.line(&files::entry(&diary).unwrap()).0, tablet.home.line(&files::entry(&plans).unwrap()).0), ("Locked".into(), String::new()));
    // No picture of it was asked for, it does not open, and it stays where it is.
    assert_eq!(tablet.log("thumbed", 1).len(), 1);
    tablet.tile("Diary");
    assert_eq!(tablet.home.said, Some(ui::lock::shut("Diary")));
    assert_eq!(files::delete(&files::entry(&diary).unwrap()), Err(ui::lock::kept("Diary")));
    // The one beside it opens as ever.
    tablet.tile("Plans");
    assert_eq!(tablet.log("opened", 1), [format!("notes {}", plans.display())]);
    assert!(tablet.log("thumbed", 1).iter().all(|line| !line.contains("Diary")) && diary.exists());
    tablet.shot("locked-by-supernote");

    // With that software's password there to check, `notes` is started and asks for it; what
    // else a lock keeps from happening still does not, and no start of the tablet opens it.
    let settings = root.join("android/data/com.ratta.settings");
    for folder in ["databases", "files"] {
        fs::create_dir_all(settings.join(folder)).unwrap();
    }
    fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/fixtures/settings.db"), settings.join("databases/settings.db")).unwrap();
    fs::write(settings.join("files/secure_field.key"), (0..32).collect::<Vec<u8>>()).unwrap();
    tablet.tile("Diary");
    assert_eq!(tablet.log("opened", 2)[1], format!("notes {}", diary.display()));
    assert_eq!(files::delete(&files::entry(&diary).unwrap()), Err(ui::lock::kept("Diary")));
    let env = tablet.home.env.clone();
    ui::last::keep(&env.state, &diary).unwrap();
    assert_eq!(resume(&env, Duration::from_secs(60)), None);
}

/// The home screen as its window holds it: under the shutter (`ui::shutter`). Fingers come as
/// the window sends them: down, along a path, up.
struct Covered {
    root: PathBuf,
    stage: Stage<Home>,
    screen: Image,
}

impl Covered {
    fn start(root: PathBuf, env: Env, width: i32, height: i32) -> Self {
        fs::create_dir_all(root.join("tmp")).unwrap();
        fs::write(root.join("tmp/autorotate"), "").unwrap();
        let tablet = shutter::Tablet { root: root.clone(), state: env.state.clone(), path: env.path.clone(), sway: false, clock: env.clock };
        let mut home = Home::new(env);
        home.pace = Duration::ZERO;
        let mut covered = Self { root, stage: Stage::new(Box::new(home), Shutter::new(tablet, "home")), screen: Image::new(width, height) };
        covered.stage.with(&mut covered.screen.canvas(), |home, canvas| home.draw(canvas));
        covered
    }

    fn finger(&mut self, path: &[(i32, i32)]) {
        let mut canvas = self.screen.canvas();
        self.stage.down(&mut canvas, 1, path[0]);
        path[1..].iter().for_each(|at| self.stage.motion(&mut canvas, 1, *at));
        self.stage.up(&mut canvas, 1);
    }

    /// A finger pulls the shutter down from the top edge.
    fn pull(&mut self) {
        let middle = self.screen.size().0 / 2;
        self.finger(&[(middle, 14), (middle + 8, 130), (middle + 8, 320)]);
        assert!(self.stage.shutter.open());
    }

    /// The middle of what the home screen drew for `hit`.
    fn place(&self, hit: Hit) -> (i32, i32) {
        let place = self.stage.app.hits.iter().rev().find(|(_, drawn)| *drawn == hit).unwrap_or_else(|| panic!("no {hit:?} on the screen")).0;
        (place.x + place.w / 2, place.y + place.h / 2)
    }

    fn tap(&mut self, hit: Hit) {
        self.finger(&[self.place(hit)]);
    }

    /// Waits until the home screen's helpers and the shutter's have nothing more to say.
    fn settle(&mut self) {
        for _ in 0..1000 {
            self.stage.with(&mut self.screen.canvas(), |home, canvas| home.tick(canvas));
            let home = &self.stage.app;
            if !(home.syncing || home.fresh || !home.wanted.is_empty() || home.synced.is_none() || home.marking > 0) {
                self.stage.shutter.settle();
                return self.stage.tick(&mut self.screen.canvas());
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the helpers did not come to an end");
    }

    /// What the made-up programs were started with, once that is `lines` lines.
    fn opened(&self, lines: usize) -> Vec<String> {
        for _ in 0..1000 {
            let text = fs::read_to_string(self.root.join("opened")).unwrap_or_default();
            if text.lines().count() >= lines {
                return text.lines().map(String::from).collect();
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("nothing was started {lines} times");
    }
}

impl Drop for Covered {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_shutter_over_the_files() {
    for (width, height) in [(1404, 1872), (1872, 1404)] {
        let (root, env) = made_up();
        lived_in(&root);
        let mut covered = Covered::start(root, env, width, height);
        covered.settle();
        let page = covered.screen.pixels().to_vec();
        // Pulled down: the top of the screen is the shutter's, the tiles under it are as they were.
        covered.pull();
        covered.settle();
        let below = (shutter::HEIGHT * width) as usize;
        assert!(covered.screen.pixels()[below..] == page[below..] && covered.screen.pixels()[..below] != page[..below]);
        assert!(covered.screen.pixels().iter().all(|pixel| [0, 0x0055_5555, 0x00aa_aaaa, WHITE].contains(pixel)));
        if let Some(folder) = std::env::var_os("HOME_SHOTS") {
            fs::write(Path::new(&folder).join(format!("shutter-{}.ppm", if width > height { "lying" } else { "upright" })), covered.screen.canvas().ppm()).unwrap();
        }
        // The files do not answer under it: a swipe turns no page, and a tap on a tile beside
        // the shutter puts the shutter away and opens nothing.
        covered.finger(&[(width - 300, height - 500), (300, height - 480)]);
        assert!(covered.stage.app.page == 0 && covered.stage.shutter.open());
        let tile = covered.place(Hit::Open(4));
        assert!(tile.1 > shutter::HEIGHT);
        covered.finger(&[tile]);
        assert!(!covered.stage.shutter.open() && covered.screen.pixels() == page && !covered.stage.app.away);
        // Put away, the same tap opens the file.
        covered.finger(&[tile]);
        assert_eq!(covered.opened(1), [format!("reader {}", covered.root.join("files").join(RECENT[4]).display())]);
    }
}

#[test]
fn the_shutter_leaves_the_home_screen_its_own_touches() {
    let (root, env) = made_up();
    lived_in(&root);
    let mut covered = Covered::start(root, env, 1404, 1872);
    covered.settle();
    // A swipe to the left that begins at the very top turns the page, as one anywhere does;
    // one to the right turns it back.
    covered.finger(&[(1000, 20), (700, 30), (400, 44)]);
    assert!(covered.stage.app.page == 1 && !covered.stage.shutter.open());
    covered.finger(&[(400, 20), (1000, 40)]);
    assert_eq!(covered.stage.app.page, 0);
    // A tap on the bar where fingers were measured to land (27 pixels from the edge) is a tap.
    let gear = covered.place(Hit::Settings);
    covered.finger(&[(gear.0, 27)]);
    assert_eq!(covered.opened(1), ["settings "]);
    // The pull is not the home screen's: no page turned, nothing opened, no touch remembered.
    covered.pull();
    assert!(covered.stage.app.page == 0 && covered.stage.app.mode == Mode::Browse && covered.opened(1).len() == 1);
    covered.finger(&[(700, 1500)]);

    // Typing answers when the finger comes down, as before: the keys are far from the top edge.
    covered.tap(Hit::NewNotebook);
    let keys = covered.stage.app.hits.iter().find_map(|(_, hit)| if let Hit::Keys(place) = hit { Some(*place) } else { None }).unwrap();
    let mut places = (keys.y..keys.y + keys.h).step_by(16).flat_map(|y| (keys.x..keys.x + keys.w).step_by(16).map(move |x| (x, y)));
    let key = places.find(|at| covered.stage.app.keyboard.clone().touch(keys, *at) == Some(Key::Char('a'))).unwrap();
    let mut canvas = covered.screen.canvas();
    covered.stage.down(&mut canvas, 1, key);
    assert_eq!(covered.stage.app.field.text(), "Notebook 3a");
    covered.stage.up(&mut canvas, 1);
    // The shutter comes down over the form and its keys: nothing is typed while it is open,
    // and the form is there again to the pixel when it has gone.
    let form = covered.screen.pixels().to_vec();
    covered.pull();
    covered.finger(&[key]);
    assert!(!covered.stage.shutter.open() && covered.stage.app.field.text() == "Notebook 3a" && covered.screen.pixels() == form);
    // The form's cross is at the top edge: it answers when the finger leaves, since a finger
    // that comes down there may be pulling the shutter.
    let cross = covered.place(Hit::Close);
    let mut canvas = covered.screen.canvas();
    covered.stage.down(&mut canvas, 1, (cross.0, 30));
    assert!(matches!(covered.stage.app.mode, Mode::Form(_)));
    covered.stage.up(&mut canvas, 1);
    assert_eq!(covered.stage.app.mode, Mode::Browse);

    // A question stands under the shutter: a tap where its "Delete" is puts the shutter away
    // and deletes nothing; the question is there as it was, and still answers.
    covered.tap(Hit::Select);
    covered.tap(Hit::Toggle(4));
    covered.tap(Hit::Delete);
    assert!(matches!(covered.stage.app.mode, Mode::Delete(_)));
    let (asking, count) = (covered.screen.pixels().to_vec(), covered.stage.app.entries.len());
    covered.pull();
    let confirm = covered.place(Hit::Confirm);
    assert!(confirm.1 > shutter::HEIGHT);
    covered.finger(&[confirm]);
    assert!(matches!(covered.stage.app.mode, Mode::Delete(_)) && covered.screen.pixels() == asking);
    covered.tap(Hit::Confirm);
    assert!(covered.stage.app.mode == Mode::Browse && covered.stage.app.entries.len() == count - 1);
}

#[test]
fn koreader_opens_what_the_reader_cannot_and_documents_if_chosen() {
    let (root, env) = made_up();
    let (comic, novel, plan) = (put(&root, "Document/Comic.CBZ", 0), put(&root, "Document/Novel.epub", 0), put(&root, "Note/Plan.notes", 0));
    let openers = |env: &Env| [&comic, &novel, &plan].map(|file| env.opener(files::entry(file).unwrap().kind));
    // Its package is not on the tablet: as if there were no such program, whatever was chosen.
    fs::write(env.state.join("settings.txt"), "documents=koreader\n").unwrap();
    assert_eq!(openers(&env), [None, Some("reader"), Some("notes")]);
    fs::write(root.join("koreader.sqfs"), "").unwrap();
    assert_eq!(openers(&env), [Some("koreader"), Some("koreader"), Some("notes")]);
    fs::write(env.state.join("settings.txt"), "documents=reader\n").unwrap();
    assert_eq!(openers(&env), [Some("koreader"), Some("reader"), Some("notes")]);
    // What it had open last comes back with it at the tablet's start.
    ui::last::keep(&env.state, &comic).unwrap();
    assert_eq!(resume(&env, Duration::from_secs(60)), Some(()));
    assert_eq!(opened(&root), [format!("koreader {}", comic.display())]);
}

#[test]
fn koreaders_place_in_a_book_goes_with_the_book_and_is_not_shown() {
    let (root, env) = made_up();
    for path in ["Document/Novel.epub", "Document/Novel.sdr/metadata.epub.lua", "Document/Two.epub", "Document/Two.pdf", "Document/Two.sdr/metadata.pdf.lua", "Document/Shelf/"] {
        put(&root, path, 0);
    }
    let document = env.files.join("Document");
    let entry = |path: &str| files::entry(&document.join(path)).unwrap();
    assert_eq!(names(&files::list(&document, Order::Name, false)), ["Shelf", "Novel", "Two", "Two"]);
    assert_eq!(files::rename(&entry("Novel.epub"), "Story"), Ok(document.join("Story.epub")));
    assert_eq!(files::move_to(&entry("Story.epub"), &document.join("Shelf")), Ok(document.join("Shelf/Story.epub")));
    assert!(document.join("Shelf/Story.sdr/metadata.epub.lua").exists() && !document.join("Novel.sdr").exists() && !document.join("Story.sdr").exists());
    // Two forms of one book share the folder: it stays with the one that stays.
    files::rename(&entry("Two.epub"), "Three").unwrap();
    assert!(document.join("Two.sdr/metadata.pdf.lua").exists() && !document.join("Three.sdr").exists());
    assert!(files::check("Novel.sdr").is_err());
}

/// How long gathering the books takes: `cargo test --release gathering -- --ignored --nocapture`.
#[test]
#[ignore]
fn gathering_the_books_of_a_full_storage() {
    let (root, env) = made_up();
    for number in 0..5000 {
        put(&root, &format!("Folder {}/Part {}/{number}.{}", number % 40, number % 7, if number % 10 == 0 { "epub" } else { "jpg" }), 0);
    }
    let start = Instant::now();
    let books = files::books(&env.files).len();
    println!("{books} books among 5000 files: {:?}", start.elapsed());
    assert_eq!(books, 500);
    fs::remove_dir_all(root).unwrap();
}
