// SPDX-License-Identifier: Apache-2.0
//! What the planner keeps, as files that other programs can read: a folder for each list or
//! calendar and in it a small iCalendar file for each thing (the "vdir" way of calendar
//! programs, so that a sync can be put beside it later). Everything in `$NOMAD_STATE/planner`:
//!
//!     todos/LIST/displayname         the list's name; the list `general` is there from the start
//!     todos/LIST/UID.ics             a to-do (VTODO): SUMMARY, DUE (a day), STATUS, COMPLETED
//!     typed                          there if the last new to-do was begun on the keyboard, not with the pen
//!     calendar/UID.ics               an event of our own (VEVENT), with its changed days
//!     digests/UID.ics                an excerpt (VJOURNAL): DESCRIPTION, and COMMENT for the note on it
//!     subscriptions/ID/address       where a calendar is fetched from. A secret: mode 600, and
//!                                    nothing prints it or shows more of it than the computer's name
//!     subscriptions/ID/displayname, calendar.ics       what it is called, and what was fetched last
//!
//! A to-do that was written by hand, here or on a page, has a picture of the writing in it
//! (ATTACH, a PNG in four greys), and so may an excerpt. What came from a page says so in
//! properties of our own:
//!
//!     X-NOMAD-FILE     the notebook or document, from the files' folder down if it is in there
//!     X-NOMAD-PLACE    where in it, in the words of the program that opens it (`notes`, `reader`)
//!     X-NOMAD-SOURCE   the same for a person: "Garden plan, page 3"
//!
//! And of a to-do that was written here:
//!
//!     X-NOMAD-INK      the pen's ways in the picture (`Pad::ink`), for the reader of handwriting
//!     X-NOMAD-READ     there while SUMMARY is what the reader read and the person has not put right
//!
//! Every file is written whole under another name and then given its own, so that a tablet
//! that goes off in the middle keeps the old one; and is read again just before it is changed,
//! as `notes` and `reader` put things here (`planner add`) while the planner is open.

use crate::cal::{self, Form, Shown};
use calcard::{
    common::timezone::Tz,
    icalendar::{ICalendar, ICalendarComponent, ICalendarComponentType as Kind, ICalendarEntry, ICalendarParameter, ICalendarProperty as Prop, ICalendarStatus as Status, ICalendarValue as Value},
};
use chrono::{DateTime, NaiveDate, NaiveDateTime, NaiveTime, Utc, Weekday};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    str::FromStr,
    time::SystemTime,
};

/// The list that what comes from a page goes to.
pub const GENERAL: &str = "general";
/// The most that is read of one file.
pub const MOST: u64 = 16 << 20;

/// The day that a change of `file` is dated with, or was fetched on.
pub fn changed(file: &Path) -> Option<SystemTime> {
    fs::metadata(file).and_then(|about| about.modified()).ok()
}

/// Where something came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// The file, if it is still there. A notebook may have become a Supernote one since.
    pub file: Option<PathBuf>,
    pub place: String,
    pub words: String,
    /// It is locked with a password in the Supernote software, or can no longer be asked for:
    /// what was taken from it is not shown either.
    pub locked: bool,
}

#[derive(Clone, Debug)]
pub struct Todo {
    pub file: PathBuf,
    pub list: String,
    pub text: String,
    pub due: Option<NaiveDate>,
    pub done: Option<NaiveDateTime>,
    pub made: Option<NaiveDateTime>,
    pub picture: Option<Vec<u8>>,
    /// The pen's ways in the picture, if it was written here (`Pad::ink`).
    pub ink: Option<String>,
    /// The text is what the tablet read in the handwriting, and nobody has looked at it yet.
    pub read: bool,
    pub source: Option<Source>,
}

#[derive(Clone, Debug)]
pub struct Digest {
    pub file: PathBuf,
    pub text: String,
    pub note: String,
    pub made: Option<NaiveDateTime>,
    pub picture: Option<Vec<u8>>,
    pub source: Option<Source>,
}

#[derive(Clone, Debug)]
pub struct List {
    pub id: String,
    pub name: String,
}

/// A calendar that is fetched, never changed here.
#[derive(Clone, Debug)]
pub struct Feed {
    pub id: String,
    pub name: String,
    /// The name of the computer it comes from: all that is shown of the address.
    pub host: String,
    pub fetched: Option<SystemTime>,
}

/// A calendar file that was read: one of our own events, or all of a subscription.
struct Held {
    file: PathBuf,
    /// The subscription's name.
    feed: Option<String>,
    calendar: ICalendar,
}

/// An event on a certain day, and what is known of where it is kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub shown: Shown,
    pub file: PathBuf,
    /// The calendar it is from, if it is not our own.
    pub feed: Option<String>,
    pub place: String,
    pub about: String,
}

pub struct Store {
    pub root: PathBuf,
    pub files: PathBuf,
    pub zone: Tz,
    pub week: Weekday,
    pub lists: Vec<List>,
    pub todos: Vec<Todo>,
    pub feeds: Vec<Feed>,
    pub digests: Vec<Digest>,
    held: Vec<Held>,
    /// What the folders were like when they were read last.
    seen: [Vec<Option<SystemTime>>; 3],
}

/// Writes a file whole or not at all; `mode` is who may read it.
pub fn write(file: &Path, what: &[u8], mode: u32) -> io::Result<()> {
    let folder = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let part = folder.join(format!(".{}.part", file.file_name().unwrap_or_default().to_string_lossy()));
    let _ = fs::remove_file(&part);
    let written = fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&part).and_then(|mut to| to.write_all(what).and_then(|()| to.sync_all()));
    written.and_then(|()| fs::rename(&part, file)).inspect_err(|_| drop(fs::remove_file(&part)))
}

/// Reads no more than `MOST` of a file.
pub fn bytes(file: &Path) -> io::Result<Vec<u8>> {
    let mut all = Vec::new();
    fs::File::open(file)?.take(MOST + 1).read_to_end(&mut all)?;
    if all.len() as u64 > MOST { Err(io::Error::other("it is too large")) } else { Ok(all) }
}

/// The folders or files in `folder` that are not out of sight, by name.
fn inside(folder: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    all.retain(|path| !path.file_name().is_some_and(|name| name.as_encoded_bytes().starts_with(b".")));
    all.sort();
    all
}

fn items(folder: &Path) -> Vec<PathBuf> {
    inside(folder).into_iter().filter(|path| path.extension().is_some_and(|ending| ending == "ics")).collect()
}

/// The calendar in one of our small files. A damaged one is left where it is and out of what is shown.
fn one(file: &Path) -> Option<ICalendar> {
    let read = bytes(file).map(|bytes| cal::read(&bytes));
    match read {
        Ok(all) if !all.is_empty() => all.into_iter().next(),
        _ => {
            eprintln!("planner: {}: not a calendar file", file.display());
            None
        }
    }
}

fn part(calendar: &ICalendar, kind: Kind) -> Option<&ICalendarComponent> {
    calendar.components.iter().find(|part| part.component_type == kind)
}

/// A name for something new: 32 letters of chance.
fn chance() -> io::Result<String> {
    let mut some = [0; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut some)?;
    Ok(some.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The file name for something that is called `uid`, by whoever made it: that itself if it is
/// one, else a number made from it.
fn named(uid: &str) -> String {
    let plain = !uid.is_empty() && uid.len() <= 100 && !uid.starts_with('.') && uid.chars().all(|letter| letter.is_ascii_alphanumeric() || "-_.@".contains(letter));
    let number = uid.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3));
    if plain { format!("{uid}.ics") } else { format!("x{number:016x}.ics") }
}

fn own(name: &str) -> Prop {
    Prop::Other(format!("X-NOMAD-{name}"))
}

fn when(calendar: &ICalendar, part: &ICalendarComponent, what: Prop, zone: Tz) -> Option<NaiveDateTime> {
    cal::time(calendar, part, what, zone).map(|time| time.here(zone))
}

fn picture(part: &ICalendarComponent) -> Option<Vec<u8>> {
    part.property(&Prop::Attach)?.values.iter().find_map(|value| value.as_binary()).map(<[u8]>::to_vec)
}

/// Puts what was written by hand into a to-do: the picture, and the pen's ways if they are known.
fn hand(part: &mut ICalendarComponent, written: Option<(Vec<u8>, Option<String>)>) {
    let (png, ink) = written.unzip();
    cal::set(part, Prop::Attach, png.map(attached));
    cal::set_text(part, own("INK"), &ink.flatten().unwrap_or_default());
}

fn attached(png: Vec<u8>) -> ICalendarEntry {
    ICalendarEntry::new(Prop::Attach).with_param(ICalendarParameter::fmttype("image/png".to_string())).with_value(Value::Binary(png))
}

/// What is said when something could not be written.
pub fn full(problem: io::Error) -> String {
    eprintln!("planner: {problem}");
    "It could not be saved. The storage may be full.".into()
}

impl Store {
    /// The planner in the state folder `state`, for a person whose files are in `files`.
    pub fn open(state: &Path, files: &Path) -> Self {
        let mut store = Self {
            root: state.join("planner"),
            files: files.to_path_buf(),
            zone: Tz::UTC,
            week: Weekday::Mon,
            lists: Vec::new(),
            todos: Vec::new(),
            feeds: Vec::new(),
            digests: Vec::new(),
            held: Vec::new(),
            seen: Default::default(),
        };
        store.settings();
        store
    }

    /// How many days the calendar shows beside each other, as the person last chose: 0 is a
    /// month, and a day where nothing was chosen.
    pub fn span(&self) -> i64 {
        fs::read_to_string(self.root.join("view.txt")).ok().and_then(|kept| kept.trim().parse().ok()).filter(|span| [0, 1, 3, 7].contains(span)).unwrap_or(1)
    }

    pub fn keep_span(&self, span: i64) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        fs::write(self.root.join("view.txt"), span.to_string())
    }

    /// Reads what Settings keeps: `timezone=NAME`, and `week_start=monday|sunday|saturday`.
    // shortcut: Settings has no row for the week's first day yet; Monday until there is one.
    pub fn settings(&mut self) {
        let text = fs::read_to_string(self.root.with_file_name("settings.txt")).unwrap_or_default();
        let kept = |name: &str| text.lines().rev().filter_map(|line| line.split_once('=')).find(|(key, _)| key.trim() == name).map(|(_, value)| value.trim());
        self.zone = kept("timezone").and_then(|zone| Tz::from_str(zone).ok()).filter(|zone| !zone.is_floating()).unwrap_or(Tz::UTC);
        self.week = kept("week_start").and_then(|day| day.parse().ok()).unwrap_or(Weekday::Mon);
        // What was read was read for the zone before.
        self.forget();
    }

    /// Has everything read again: after a change made here, which may be too close to the last
    /// look for the folder's date to tell the two apart.
    pub fn forget(&mut self) {
        self.seen = Default::default();
    }

    pub fn now(&self) -> NaiveDateTime {
        cal::clock(self.zone, Utc::now())
    }

    /// Whether the folders in `of` changed since part `n` was read, and keeps what they are like now.
    fn news(&mut self, n: usize, of: impl IntoIterator<Item = PathBuf>) -> bool {
        // A folder that is not there yet counts as something, so that the first look reads.
        let now: Vec<_> = of.into_iter().map(|folder| changed(&folder)).chain([None]).collect();
        let news = now != self.seen[n];
        self.seen[n] = now;
        news
    }

    fn source(&self, part: &ICalendarComponent) -> Option<Source> {
        let kept = PathBuf::from(cal::text(part, &own("FILE"))?);
        let file = self.files.join(kept);
        let twin = |ending: &str| Some(file.with_extension(ending));
        let other = match file.extension().and_then(|ending| ending.to_str()) {
            Some("notes") => twin("note"),
            Some("note") => twin("notes"),
            _ => None,
        };
        let locked = ui::lock::locked(&file) || other.as_ref().is_some_and(|other| ui::lock::locked(other));
        let file = [Some(file), other].into_iter().flatten().find(|file| file.is_file());
        Some(Source { file, place: cal::text(part, &own("PLACE")).unwrap_or_default(), words: cal::text(part, &own("SOURCE")).unwrap_or_default(), locked })
    }

    /// Reads the to-dos again if any changed.
    pub fn read_todos(&mut self) -> bool {
        let folder = self.root.join("todos");
        let lists: Vec<PathBuf> = inside(&folder).into_iter().filter(|list| list.is_dir()).collect();
        if !self.news(0, [folder].into_iter().chain(lists.iter().cloned())) {
            return false;
        }
        self.lists = lists.iter().map(|list| {
            let id = list.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let name = fs::read_to_string(list.join("displayname")).ok().map(|name| name.trim().to_string()).filter(|name| !name.is_empty());
            List { name: name.unwrap_or(if id == GENERAL { "General".into() } else { id.clone() }), id }
        }).collect();
        if self.lists.is_empty() {
            self.lists.push(List { id: GENERAL.into(), name: "General".into() });
        }
        self.lists.sort_by_key(|list| (list.id != GENERAL, list.name.to_lowercase()));
        let read = |list: &PathBuf| items(list).into_iter().filter_map(|file| self.todo(file)).collect::<Vec<_>>();
        self.todos = lists.iter().flat_map(read).collect();
        // By day, those without one last; then as they were made. What was done last is first of what is done.
        self.todos.sort_by_cached_key(|todo| (todo.done.map(std::cmp::Reverse), todo.due.is_none(), todo.due, todo.made, todo.text.clone()));
        true
    }

    pub fn todo(&self, file: PathBuf) -> Option<Todo> {
        let calendar = one(&file)?;
        let part = part(&calendar, Kind::VTodo)?;
        let time = |what| when(&calendar, part, what, self.zone);
        let done = (part.status() == Some(&Status::Completed)).then(|| time(Prop::Completed).or(time(Prop::LastModified)).unwrap_or_default());
        Some(Todo {
            list: file.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned(),
            text: cal::text(part, &Prop::Summary).unwrap_or_default(),
            due: time(Prop::Due).map(|due| due.date()),
            done,
            made: time(Prop::Created),
            picture: picture(part),
            ink: cal::text(part, &own("INK")),
            read: cal::text(part, &own("READ")).is_some(),
            source: self.source(part),
            file,
        })
    }

    pub fn read_digests(&mut self) -> bool {
        let folder = self.root.join("digests");
        if !self.news(1, [folder.clone()]) {
            return false;
        }
        self.digests = items(&folder).into_iter().filter_map(|file| self.digest(file)).collect();
        self.digests.sort_by_key(|digest| std::cmp::Reverse(digest.made));
        true
    }

    fn digest(&self, file: PathBuf) -> Option<Digest> {
        let calendar = one(&file)?;
        let part = part(&calendar, Kind::VJournal)?;
        Some(Digest {
            text: cal::text(part, &Prop::Description).unwrap_or_default(),
            note: cal::text(part, &Prop::Comment).unwrap_or_default(),
            made: when(&calendar, part, Prop::Created, self.zone),
            picture: picture(part),
            source: self.source(part),
            file,
        })
    }

    /// Reads our own events and the subscriptions again if any changed. `true` if so.
    pub fn read_events(&mut self) -> bool {
        let (calendar, subscriptions) = (self.root.join("calendar"), self.root.join("subscriptions"));
        let folders: Vec<PathBuf> = inside(&subscriptions).into_iter().filter(|folder| folder.join("address").is_file()).collect();
        // The fetched file as well as its folder: one that came the same again is only given a new date.
        if !self.news(2, [calendar.clone(), subscriptions].into_iter().chain(folders.iter().flat_map(|folder| [folder.clone(), folder.join("calendar.ics")]))) {
            return false;
        }
        self.held = items(&calendar).into_iter().filter_map(|file| Some(Held { calendar: one(&file)?, file, feed: None })).collect();
        self.feeds.clear();
        for folder in folders {
            let host = fs::read_to_string(folder.join("address")).map(|address| crate::feed::host(&address).to_string()).unwrap_or_default();
            let name = fs::read_to_string(folder.join("displayname")).map(|name| name.trim().to_string()).ok().filter(|name| !name.is_empty()).unwrap_or(host.clone());
            let file = folder.join("calendar.ics");
            let fetched = changed(&file);
            let calendars = fetched.map(|_| bytes(&file).map(|bytes| cal::read(&bytes)).unwrap_or_default()).unwrap_or_default();
            self.held.extend(calendars.into_iter().map(|calendar| Held { calendar, file: file.clone(), feed: Some(name.clone()) }));
            self.feeds.push(Feed { id: folder.file_name().unwrap_or_default().to_string_lossy().into_owned(), name, host, fetched });
        }
        self.feeds.sort_by_key(|feed| feed.name.to_lowercase());
        true
    }

    /// The events on the days from `from` up to and without `to`: whole days first, then by the hour.
    pub fn events(&self, from: NaiveDate, to: NaiveDate) -> Vec<Event> {
        let of = |held: &Held| {
            let text = |shown: &Shown, what: &Prop| cal::text(&held.calendar.components[shown.part], what).unwrap_or_default();
            let whole = |shown: Shown| Event { place: text(&shown, &Prop::Location), about: text(&shown, &Prop::Description), shown, file: held.file.clone(), feed: held.feed.clone() };
            cal::between(&held.calendar, self.zone, from, to).into_iter().map(whole).collect::<Vec<_>>()
        };
        let mut all: Vec<Event> = self.held.iter().flat_map(of).collect();
        all.sort_by(|a, b| (!a.shown.day, a.shown.start, a.shown.end, &a.shown.title).cmp(&(!b.shown.day, b.shown.start, b.shown.end, &b.shown.title)));
        all
    }

    fn put(&self, file: &Path, calendar: &ICalendar) -> io::Result<()> {
        write(file, calendar.to_string().as_bytes(), 0o600)
    }

    /// Reads the file again, changes the thing of this kind in it, and writes it.
    fn change(&self, file: &Path, kind: Kind, how: impl FnOnce(&mut ICalendarComponent)) -> io::Result<()> {
        let mut calendar = one(file).ok_or(io::ErrorKind::InvalidData)?;
        let part = calendar.components.iter_mut().find(|part| part.component_type == kind).ok_or(io::ErrorKind::InvalidData)?;
        how(part);
        cal::touched(part, Utc::now());
        self.put(file, &calendar)
    }

    /// Makes a new thing in `folder`; `how` says what is in it.
    fn make(&self, folder: &str, kind: Kind, how: impl FnOnce(&mut ICalendarComponent)) -> io::Result<PathBuf> {
        let uid = chance()?;
        let mut calendar = cal::fresh(kind, &uid, Utc::now());
        how(&mut calendar.components[1]);
        let file = self.root.join(folder).join(named(&uid));
        self.put(&file, &calendar)?;
        Ok(file)
    }

    /// A new to-do: its text, what was written by hand (its picture and the pen's ways), or both.
    pub fn add_todo(&self, list: &str, text: &str, written: Option<(Vec<u8>, Option<String>)>, due: Option<NaiveDate>) -> io::Result<PathBuf> {
        self.make(&format!("todos/{list}"), Kind::VTodo, |part| {
            cal::set_text(part, Prop::Summary, text);
            hand(part, written);
            cal::set(part, Prop::Status, Some(ICalendarEntry::new(Prop::Status).with_value(Status::NeedsAction)));
            cal::set(part, Prop::Due, due.map(|day| cal::at(Prop::Due, self.zone, true, [day.and_time(NaiveTime::MIN)])));
        })
    }

    /// The text as the person wants it.
    pub fn todo_text(&self, file: &Path, text: &str) -> io::Result<()> {
        self.change(file, Kind::VTodo, |part| {
            cal::set_text(part, Prop::Summary, text);
            cal::set(part, own("READ"), None);
        })
    }

    /// The text that was read in the handwriting. The person's own text stays.
    pub fn todo_read(&self, file: &Path, text: &str) -> io::Result<()> {
        self.change(file, Kind::VTodo, |part| {
            if cal::text(part, &Prop::Summary).is_none() || cal::text(part, &own("READ")).is_some() {
                cal::set_text(part, Prop::Summary, text);
                cal::set_text(part, own("READ"), if text.trim().is_empty() { "" } else { "1" });
            }
        })
    }

    pub fn todo_written(&self, file: &Path, written: Option<(Vec<u8>, Option<String>)>) -> io::Result<()> {
        self.change(file, Kind::VTodo, |part| hand(part, written))
    }

    pub fn todo_due(&self, file: &Path, due: Option<NaiveDate>) -> io::Result<()> {
        self.change(file, Kind::VTodo, |part| {
            // Nothing may last from a start to an end that is no longer said.
            cal::set(part, Prop::Dtstart, None);
            cal::set(part, Prop::Duration, None);
            cal::set(part, Prop::Due, due.map(|day| cal::at(Prop::Due, self.zone, true, [day.and_time(NaiveTime::MIN)])));
        })
    }

    // shortcut: a to-do from elsewhere that repeats is done once and for all; count its next
    // day out (`cal`) when the planner lets one make such to-dos.
    pub fn todo_done(&self, file: &Path, done: bool) -> io::Result<()> {
        self.change(file, Kind::VTodo, |part| {
            cal::set(part, Prop::Status, Some(ICalendarEntry::new(Prop::Status).with_value(if done { Status::Completed } else { Status::NeedsAction })));
            cal::set(part, Prop::PercentComplete, None);
            let now = calcard::common::PartialDateTime::now();
            cal::set(part, Prop::Completed, done.then(|| ICalendarEntry::new(Prop::Completed).with_value(now)));
        })
    }

    /// Puts a to-do on another list; says where its file is now.
    pub fn todo_list(&self, file: &Path, list: &str) -> io::Result<PathBuf> {
        let folder = self.root.join("todos").join(list);
        fs::create_dir_all(&folder)?;
        let to = folder.join(file.file_name().ok_or(io::ErrorKind::InvalidInput)?);
        fs::rename(file, &to)?;
        Ok(to)
    }

    pub fn name_list(&self, id: Option<&str>, name: &str) -> io::Result<String> {
        let id = id.map_or_else(chance, |id| Ok(id.to_string()))?;
        write(&self.root.join("todos").join(&id).join("displayname"), name.trim().as_bytes(), 0o600)?;
        Ok(id)
    }

    pub fn note_on(&self, file: &Path, note: &str) -> io::Result<()> {
        self.change(file, Kind::VJournal, |part| cal::set_text(part, Prop::Comment, note))
    }

    pub fn event(&self, file: &Path) -> Option<Form> {
        Form::of(&one(file)?, self.zone)
    }

    pub fn add_event(&self, form: &Form) -> io::Result<PathBuf> {
        let uid = chance()?;
        let mut calendar = cal::fresh(Kind::VEvent, &uid, Utc::now());
        form.put(&mut calendar, self.zone, Utc::now());
        let file = self.root.join("calendar").join(named(&uid));
        self.put(&file, &calendar)?;
        Ok(file)
    }

    pub fn change_event(&self, file: &Path, form: &Form) -> io::Result<()> {
        let mut calendar = one(file).ok_or(io::ErrorKind::InvalidData)?;
        form.put(&mut calendar, self.zone, Utc::now());
        self.put(file, &calendar)
    }

    /// Takes one day out of a series.
    pub fn skip_day(&self, file: &Path, nth: DateTime<Utc>) -> io::Result<()> {
        let mut calendar = one(file).ok_or(io::ErrorKind::InvalidData)?;
        cal::without(&mut calendar, self.zone, nth, Utc::now());
        self.put(file, &calendar)
    }

    /// Takes what is in a calendar file into our own calendar, and its to-dos into the first
    /// list; what was taken in before under the same name is put in its place. Says how many
    /// events and to-dos that were.
    pub fn import(&self, file: &[u8]) -> io::Result<(usize, usize)> {
        let (mut events, mut todos) = (0, 0);
        for calendar in cal::read(file) {
            let mut named_so: Vec<(String, Kind, Vec<u32>)> = Vec::new();
            for (n, part) in calendar.components.iter().enumerate().filter(|(_, part)| matches!(part.component_type, Kind::VEvent | Kind::VTodo)) {
                // One without a name gets one from what it says, so that it is not there twice after a second time.
                let uid = part.uid().map_or_else(|| part.entries.iter().map(|entry| format!("{entry:?}")).collect(), String::from);
                match named_so.iter_mut().find(|(name, kind, _)| *name == uid && *kind == part.component_type) {
                    Some((.., parts)) => parts.push(n as u32),
                    None => named_so.push((uid, part.component_type.clone(), vec![n as u32])),
                }
            }
            for (uid, kind, parts) in named_so {
                let file = named(&uid);
                let mut alone = cal::fresh(kind.clone(), &uid, Utc::now());
                alone.components.truncate(1);
                alone.components[0].component_ids.clear();
                // The zones the file explains, then the thing itself with what hangs on it (its alarms).
                let zones = (0..calendar.components.len() as u32).filter(|&n| calendar.components[n as usize].component_type == Kind::VTimezone);
                for n in zones.chain(parts) {
                    let at = copy(&calendar, n, &mut alone);
                    alone.components[0].component_ids.push(at);
                    if alone.components[at as usize].component_type == kind && alone.components[at as usize].uid().is_none() {
                        alone.components[at as usize].add_uid(file.trim_end_matches(".ics"));
                    }
                }
                let folder = if kind == Kind::VEvent { self.root.join("calendar") } else { self.root.join("todos").join(GENERAL) };
                self.put(&folder.join(file), &alone)?;
                *(if kind == Kind::VEvent { &mut events } else { &mut todos }) += 1;
            }
        }
        Ok((events, todos))
    }

    /// Keeps the address of a calendar to fetch. Says under which name.
    pub fn subscribe(&self, name: &str, address: &str) -> io::Result<String> {
        let id = chance()?;
        let folder = self.root.join("subscriptions").join(&id);
        fs::create_dir_all(&folder)?;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
        if !name.trim().is_empty() {
            write(&folder.join("displayname"), name.trim().as_bytes(), 0o600)?;
        }
        write(&folder.join("address"), address.as_bytes(), 0o600)?;
        Ok(id)
    }

    pub fn name_feed(&self, id: &str, name: &str) -> io::Result<()> {
        write(&self.root.join("subscriptions").join(id).join("displayname"), name.trim().as_bytes(), 0o600)
    }

    pub fn drop_feed(&self, id: &str) -> io::Result<()> {
        fs::remove_dir_all(self.root.join("subscriptions").join(id))
    }

    /// Keeps something that was marked on a page: `planner add`.
    pub fn keep(&self, digest: bool, what: &What, file: &Path, place: &str, words: &str) -> io::Result<PathBuf> {
        let kept = file.strip_prefix(&self.files).unwrap_or(file).to_string_lossy().into_owned();
        let (folder, kind) = if digest { ("digests".to_string(), Kind::VJournal) } else { (format!("todos/{GENERAL}"), Kind::VTodo) };
        self.make(&folder, kind, |part| {
            if !digest {
                cal::set(part, Prop::Status, Some(ICalendarEntry::new(Prop::Status).with_value(Status::NeedsAction)));
            }
            match what {
                What::Text(text) => cal::set_text(part, if digest { Prop::Description } else { Prop::Summary }, text),
                What::Picture(png, ink) => hand(part, Some((png.clone(), ink.clone()))),
            }
            for (name, value) in [("FILE", kept.as_str()), ("PLACE", place), ("SOURCE", words)] {
                cal::set_text(part, own(name), value);
            }
        })
    }

    /// Writes the excerpts as one Markdown file into the folder for what is exported, their
    /// pictures beside it. What is locked now stays here. Says how many went.
    pub fn export(&mut self) -> io::Result<usize> {
        self.read_digests();
        let folder = self.files.join("EXPORT");
        let open: Vec<&Digest> = self.digests.iter().filter(|digest| !digest.source.as_ref().is_some_and(|source| source.locked)).collect();
        let mut text = String::from("# Digests\n");
        for digest in &open {
            let words = digest.source.as_ref().map_or("", |source| source.words.as_str());
            text += &format!("\n## {}\n\n", if words.is_empty() { "Digest" } else { words });
            if let Some(picture) = &digest.picture {
                let name = format!("{}.png", digest.file.file_stem().unwrap_or_default().to_string_lossy());
                write(&folder.join("Digests").join(&name), picture, 0o644)?;
                text += &format!("![](Digests/{name})\n\n");
            }
            if !digest.text.is_empty() {
                text += &format!("{}\n\n", digest.text.lines().map(|line| format!("> {line}")).collect::<Vec<_>>().join("\n"));
            }
            if !digest.note.is_empty() {
                text += &format!("{}\n\n", digest.note);
            }
            text += &digest.made.map_or(String::new(), |made| made.format("%-d %B %Y\n").to_string());
        }
        write(&folder.join("Digests.md"), text.as_bytes(), 0o644)?;
        Ok(open.len())
    }

    /// The calendar files among the person's files, to pick one to take in.
    pub fn importable(&self) -> Vec<PathBuf> {
        let (mut folders, mut found) = (vec![(self.files.clone(), 0)], Vec::new());
        while let Some((folder, depth)) = folders.pop() {
            for path in inside(&folder) {
                if path.is_dir() {
                    if depth < 5 {
                        folders.push((path, depth + 1));
                    }
                } else if path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("ics")) && !ui::lock::locked(&path) {
                    found.push(path);
                }
            }
        }
        found.sort();
        found
    }
}

/// Copies component `n` and what hangs on it (alarms, the two halves of a zone's year); says
/// where it is now. What hangs on those in turn is nothing the standard knows.
fn copy(from: &ICalendar, n: u32, to: &mut ICalendar) -> u32 {
    let at = to.components.len();
    let below = from.components[n as usize].component_ids.iter().map(|&n| ICalendarComponent { component_ids: Vec::new(), ..from.components[n as usize].clone() });
    let ids = (at as u32 + 1..).take(below.len()).collect();
    to.components.push(ICalendarComponent { component_ids: ids, ..from.components[n as usize].clone() });
    to.components.extend(below);
    at as u32
}

/// What was marked on a page: its words, or a picture of it.
pub enum What {
    Text(String),
    /// A PNG, and the pen's ways in it if it is handwriting that is to be read.
    Picture(Vec<u8>, Option<String>),
}

/// What a file's date says on the clock here.
pub fn dated(zone: Tz, at: SystemTime) -> NaiveDateTime {
    cal::clock(zone, at.into())
}
