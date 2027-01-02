// SPDX-License-Identifier: Apache-2.0
//! The planner's screens. Each page is a list of parts (`Part`) that come in sheets where they
//! do not all fit; the month and the choosing of a day or a time are drawn by themselves. What
//! is touched is changed in its file at once: no page has anything to save.

use crate::{
    cal::{self, Form, Repeat, REPEATS},
    feed,
    pad::{self, Pad, LINE, NIB},
    picture::{self, Grey},
    store::{self, Digest, Event, Source, Store, Todo, GENERAL},
};
use chrono::{DateTime, Datelike, Days, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike, Utc};
use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, Sender, TryRecvError},
    time::{Duration, Instant, SystemTime},
};
use ui::kit::{self, Look, Row, Tail, BAR, EDGE, HEADING, ICON, MARGIN, RADIUS, ROW, RULE};
use ui::{strips::Does, Align, App, Canvas, Field, Image, Key, Keyboard, Pen, Rect, Swipe, Type, BLACK, BODY, HEAD, SMALL, STRONG, WHITE};

/// The foot of a page of several sheets.
const FOOT: i32 = 118;
/// The keyboard, as high as its five rows want it.
const KEYS: i32 = 5 * 124;
/// How high the picture of some writing is in a list, at most.
const WRITING: i32 = 200;
/// How old a subscribed calendar may be before it is fetched again when the calendar is opened,
/// and how long to leave it after that failed.
const OLD: Duration = Duration::from_secs(3600);
const REST: Duration = Duration::from_secs(600);
/// For so long after the pen was at the screen a touch is the hand that holds it, as in `notes`.
const HAND: Duration = Duration::from_millis(500);
/// So long after the pen's last stroke a new to-do or event is kept by itself.
const PAUSE: Duration = Duration::from_millis(2500);
/// So long after the pen's last stroke on a to-do a tick or a line through it counts.
const MARK: Duration = Duration::from_millis(700);
/// The least height of an hour of a day, and where its hours begin at the left.
const HOUR: i32 = 110;
const GUTTER: i32 = MARGIN + 110;

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Todos,
    Calendar,
    Digests,
    Done,
    Lists,
    List(String),
    Todo(PathBuf),
    /// The list that a to-do is on.
    Put(PathBuf),
    Day(NaiveDate),
    /// An event of a subscription: only read.
    Event(Box<Event>),
    /// One of our own.
    Form(PathBuf),
    Repeats(PathBuf),
    Calendars,
    Feed(String),
    Import,
    Digest(PathBuf),
    Write(Text),
    /// The same with the pen, for a to-do (`Text::Todo`, `Text::TodoText`).
    Ink(Text),
    Date(Date, NaiveDate),
    /// The time at which an event begins (`true`) or ends.
    Time(PathBuf, bool),
}

/// What is typed or written.
#[derive(Clone, Debug, PartialEq)]
pub enum Text {
    /// A new to-do, and which of `DUES` it is due.
    Todo(usize),
    TodoText(PathBuf),
    List(Option<String>),
    /// A new event on that day.
    Event(NaiveDate),
    /// The same, drawn into the hours of the day: only with the pen.
    Slot(NaiveDate),
    EventTitle(PathBuf),
    EventPlace(PathBuf),
    Address,
    FeedName(String),
    Note(PathBuf),
}

const DUES: [&str; 4] = ["No date", "Today", "Tomorrow", "Other day"];
/// How the calendar can be looked at, and how many days beside each other that is: 0 is a month.
const VIEWS: [(&str, i64); 4] = [("Day", 1), ("3 days", 3), ("Week", 7), ("Month", 0)];
/// How high that choice is, with the room over it.
const VIEW: i32 = 20 + 110;

/// Which day is chosen.
#[derive(Clone, Debug, PartialEq)]
pub enum Date {
    Due(PathBuf),
    Starts(PathBuf),
    Ends(PathBuf),
    Until(PathBuf),
}

/// What is asked before it is done.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Todo(PathBuf),
    Done,
    List(String),
    Event(PathBuf, Option<DateTime<Utc>>),
    Digest(PathBuf),
    Feed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Back,
    Tab(Page),
    Open(Page),
    /// An event of our own, on the day the rule put it at.
    Event(PathBuf, Option<DateTime<Utc>>),
    Sheet(usize),
    Month(NaiveDate),
    Tick(PathBuf, bool),
    /// Looks at the calendar so many days at a time from now on (`VIEWS`).
    Span(i64),
    View(Option<String>),
    Put(PathBuf, String),
    Due(usize),
    Day(Option<NaiveDate>),
    Hour(u32),
    Minute(u32),
    Whole(bool),
    Repeat(Repeat),
    Ask(Ask),
    /// The button of that number, of the question that is asked.
    Answer(usize),
    Save,
    /// From the pen to the keyboard, or back.
    Swap,
    Eraser,
    Undo,
    Source(Source),
    Import(PathBuf),
    Update,
    Export,
}

/// One part of a page, from its left side to its right.
pub enum Part {
    Head(String),
    Text(String, Type),
    Picture(Grey),
    Row(Item),
}

/// A row, which may be higher than `kit::row`'s and have writing or several lines in it.
#[derive(Default)]
pub struct Item {
    icon: &'static str,
    pub label: String,
    value: String,
    tail: Tail<'static>,
    chosen: bool,
    off: bool,
    act: Option<Act>,
    /// The icon answers for itself; or what stands at the right end does.
    icon_act: Option<Act>,
    tail_act: Option<Act>,
    /// A picture of writing in place of the label, or more lines than one; and a small line below.
    pub picture: Option<Vec<u8>>,
    pub lines: Vec<String>,
    under: String,
}

fn item(label: impl Into<String>, value: impl Into<String>, act: Act) -> Part {
    Part::Row(Item { label: label.into(), value: value.into(), tail: Tail::Go, act: Some(act), ..Item::default() })
}

impl Part {
    fn height(&self, wide: i32) -> i32 {
        match self {
            Part::Head(_) => HEADING,
            Part::Text(_, kind) => kind.line(),
            Part::Picture(grey) => picture::fit((grey.w, grey.h), (wide, 640)).1 + 56,
            Part::Row(item) => {
                let body = match &item.picture {
                    Some(png) => picture::size(png).map_or(0, |size| picture::fit(size, (item.room(wide), WRITING)).1) + 48,
                    None if item.lines.len() < 2 && item.under.is_empty() => 0,
                    None => item.lines.len() as i32 * BODY.line() + 48,
                };
                (body + if item.under.is_empty() { 0 } else { SMALL.line() }).max(ROW)
            }
        }
    }
}

impl Item {
    /// How much of `wide` is left for a picture beside the icon and the value.
    fn room(&self, wide: i32) -> i32 {
        wide - if self.icon.is_empty() { 0 } else { ICON + 32 } - if self.value.is_empty() { 0 } else { SMALL.width(&self.value) + 32 }
    }
}

pub struct Planner {
    pub store: Store,
    /// The page that is shown last, under it those it was opened from, each with its sheet.
    pages: Vec<(Page, usize)>,
    /// The list whose to-dos are shown; all if none.
    view: Option<String>,
    /// The first day of the month that is shown.
    month: NaiveDate,
    /// How many days the calendar shows beside each other; 0 is a month (`VIEWS`).
    pub span: i64,
    field: Field,
    keyboard: Keyboard,
    pad: Pad,
    /// The free paper under the list of to-dos: what the pen writes there is a new to-do.
    pub paper: Option<Rect>,
    /// The hours of the day on the screen: where, how high an hour is, and the first one.
    grid: Option<(Rect, i32, u32)>,
    /// Where the choice of the day is, beside a to-do that is being written under the list.
    dues: Option<Rect>,
    /// Where the to-dos of the list begin on the screen.
    rows: i32,
    /// The pen drew on to-dos: what that does to each, and when it last did.
    mark: Option<(Vec<Act>, Instant)>,
    /// When the person last did something, and how long after it what they wrote is kept.
    stirred: Instant,
    pub pause: Duration,
    ask: Option<Ask>,
    /// The day of the series that an event was opened from.
    nth: Option<DateTime<Utc>>,
    pub said: String,
    pub hits: Vec<(Rect, Act)>,
    /// How many sheets the page has.
    sheets: usize,
    /// A key was typed when the finger came down: its leaving is nothing.
    typing: bool,
    pen: Option<((i32, i32), (i32, i32))>,
    /// When the pen was last at the screen.
    penned: Option<Instant>,
    image: Image,
    /// The day it was when the page was drawn.
    today: NaiveDate,
    /// The subscriptions that are being fetched: how each went. And whether the person asked.
    fetching: Option<(Receiver<(String, Result<(), String>)>, bool)>,
    fetched: Option<Instant>,
    /// Reads handwriting (`x:y x:y/x:y`, see `Pad::ink`); nothing if it cannot.
    pub reads: fn(&str) -> Option<String>,
    /// What was read in the handwriting of a to-do, from the threads that had it read.
    read: (Sender<(PathBuf, String)>, Receiver<(PathBuf, String)>),
    /// The to-dos that were handed to the reader in this run.
    asked: std::collections::HashSet<PathBuf>,
    /// Starts another program with a file and a place in it.
    pub start: Box<dyn Fn(&str, &[&str]) -> io::Result<()>>,
    running: bool,
}

/// "Today", "Thu 24 Dec", "24 Dec 2025".
pub fn short(day: NaiveDate, today: NaiveDate) -> String {
    match (day - today).num_days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        _ if day.year() == today.year() => day.format("%a %-d %b").to_string(),
        _ => day.format("%-d %b %Y").to_string(),
    }
}

/// "Thursday 24 December", with the year if that is another one.
fn long(day: NaiveDate, today: NaiveDate) -> String {
    day.format(if day.year() == today.year() { "%A %-d %B" } else { "%a %-d %B %Y" }).to_string()
}

/// "Today 14:32", "Thu 24 Dec".
fn stamp(at: NaiveDateTime, today: NaiveDate) -> String {
    if at.date() == today { format!("Today {}", cal::hour(at)) } else { short(at.date(), today) }
}

fn some(count: usize, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

/// When an event is on `day`, as short as it can be said.
fn hours(event: &Event, day: NaiveDate) -> String {
    let (start, end) = (event.shown.start, event.shown.end);
    let (morning, night) = (day.and_time(NaiveTime::MIN), (day + Days::new(1)).and_time(NaiveTime::MIN));
    match (start < morning, end > night) {
        _ if event.shown.day => "All day".into(),
        (true, true) => "All day".into(),
        (true, false) => format!("until {}", cal::hour(end)),
        (false, true) => format!("from {}", cal::hour(start)),
        _ if start == end => cal::hour(start),
        _ => format!("{} – {}", cal::hour(start), cal::hour(end)),
    }
}

impl Planner {
    pub fn new(store: Store, first: Page) -> Self {
        let today = store.now().date();
        let mut planner = Self {
            store,
            pages: vec![(first, 0)],
            view: None,
            month: today.with_day(1).unwrap_or(today),
            span: 1,
            field: Field::new(),
            keyboard: Keyboard::new(),
            pad: Pad::new(1, Rect::new(0, 0, 1, 1), None, None),
            paper: None,
            grid: None,
            dues: None,
            rows: 0,
            mark: None,
            stirred: Instant::now(),
            pause: PAUSE,
            ask: None,
            nth: None,
            said: String::new(),
            hits: Vec::new(),
            sheets: 1,
            typing: false,
            pen: None,
            penned: None,
            image: Image::new(1, 1),
            today,
            fetching: None,
            fetched: None,
            reads: crate::read,
            read: channel(),
            asked: Default::default(),
            start: Box::new(crate::start),
            running: true,
        };
        planner.span = planner.store.span();
        if planner.page() == &Page::Calendar {
            planner.pages = planner.calendar(today);
        }
        planner.look();
        planner
    }

    pub fn page(&self) -> &Page {
        &self.pages.last().expect("there is always a page").0
    }

    /// Reads what the page shows, if it changed. `true` if something may have.
    fn look(&mut self) -> bool {
        let today = std::mem::replace(&mut self.today, self.store.now().date());
        let mut new = self.store.read_todos() | self.store.read_digests() | (today != self.today);
        // Handwriting that came without words, as from a notebook, is read once.
        let unread: Vec<_> = self.store.todos.iter().filter(|todo| todo.text.is_empty() && todo.ink.is_some() && !self.asked.contains(&todo.file)).map(|todo| (todo.file.clone(), todo.ink.clone())).collect();
        for (file, ink) in unread {
            self.read(&file, ink);
        }
        // A large calendar is read only by who looks at it.
        if self.pages.iter().any(|(page, _)| matches!(page, Page::Calendar)) {
            new |= self.store.read_events();
            if self.fetching.is_none() && self.fetched.is_none_or(|at| at.elapsed() > REST) {
                self.fetch(feed::due(&self.store, OLD), false);
            }
        }
        // The page's own thing may be gone: another program changed it.
        while self.pages.len() > 1 && matches!(self.page(), Page::Todo(file) | Page::Digest(file) | Page::Form(file) if !file.exists()) {
            self.pages.pop();
            new = true;
        }
        new
    }

    /// Fetches these subscriptions beside the drawing.
    fn fetch(&mut self, ids: Vec<String>, asked: bool) {
        if ids.is_empty() || self.fetching.is_some() {
            return;
        }
        let (done, hear) = channel();
        let folder = self.store.root.join("subscriptions");
        std::thread::spawn(move || {
            for id in ids {
                let went = feed::update(&folder.join(&id), true);
                if done.send((id, went)).is_err() {
                    return;
                }
            }
        });
        (self.fetching, self.fetched) = (Some((hear, asked)), Some(Instant::now()));
    }

    /// What of the fetching is done. `true` if that changes a page.
    fn hear(&mut self) -> bool {
        let Some((hear, asked)) = &self.fetching else { return false };
        match hear.try_recv() {
            Ok((id, went)) => {
                if let (Err(problem), true) = (&went, asked) {
                    let name = self.store.feeds.iter().find(|feed| feed.id == id).map_or("", |feed| &feed.name);
                    self.said = format!("{name}: {problem}");
                }
                self.store.forget();
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.fetching = None;
                true
            }
        }
    }

    /// Has the handwriting of a to-do read beside the drawing, which takes a second or two.
    fn read(&mut self, file: &Path, ink: Option<String>) {
        let (Some(ink), reads, done, file) = (ink, self.reads, self.read.0.clone(), file.to_path_buf()) else { return };
        self.asked.insert(file.clone());
        std::thread::spawn(move || reads(&ink).map(|text| done.send((file, text))));
    }

    /// Keeps what was read in handwriting since the last look.
    fn heard(&mut self) -> bool {
        let read: Vec<_> = self.read.1.try_iter().collect();
        for (file, text) in &read {
            // An event that was written by hand has no title until now.
            if self.store.event(file).is_some() {
                self.change(file, |form| if form.title.is_empty() { form.title = text.clone() });
            // The to-do may be gone by now, or on another list: then there is nothing to say.
            } else if self.store.todo_read(file, text).is_ok() {
                self.store.forget();
            }
        }
        !read.is_empty()
    }

    /// The days that stand beside each other on the page of a day.
    fn days(&self) -> i64 {
        self.span.max(1)
    }

    /// The first of the days that are shown with this one: a week begins where weeks do.
    fn first(&self, day: NaiveDate) -> NaiveDate {
        if self.span == 7 { day - Days::new(day.weekday().days_since(self.store.week) as u64) } else { day }
    }

    /// The days are the calendar itself, as the person chose to look at it, and not a day that
    /// was opened from the month.
    fn rooted(&self) -> bool {
        self.span > 0 && matches!(&self.pages[..], [(Page::Calendar, _), (Page::Day(_), _)] | [(Page::Calendar, _), (Page::Day(_), _), (Page::Ink(Text::Slot(_)), _)])
    }

    /// The calendar as the person looks at it, around this day: the month, and its days over it.
    fn calendar(&self, day: NaiveDate) -> Vec<(Page, usize)> {
        let mut pages = vec![(Page::Calendar, 0)];
        if self.span > 0 {
            pages.push((Page::Day(self.first(day)), 0));
        }
        pages
    }

    /// What a change of a file gave; if it could not be made, that is said.
    fn kept<T>(&mut self, went: io::Result<T>) -> Option<T> {
        self.store.forget();
        went.map_err(|problem| self.said = store::full(problem)).ok()
    }

    /// What writing on the free paper under this page's list begins: a to-do, an event of the day.
    fn begins(&self) -> Option<Page> {
        match self.page() {
            Page::Todos => Some(Page::Ink(Text::Todo(0))),
            Page::Day(day) => Some(Page::Ink(Text::Slot(*day))),
            _ => None,
        }
    }

    /// Something new is being written that is kept by itself once the pen rests.
    fn keeps(&self) -> bool {
        matches!(self.page(), Page::Ink(Text::Todo(_) | Text::Slot(_))) && self.pad.written()
    }

    /// Where the choice of the day goes on this paper: on the line under the writing, at the
    /// right, so that writing which goes on there begins beside it and sends it further down.
    fn beside(&self, paper: Rect) -> Option<Rect> {
        let ways = self.pad.ways()?;
        let (left, top, right, bottom) = ways.iter().flatten().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |(l, t, r, b), &(x, y)| (l.min(x), t.min(y), r.max(x), b.max(y)));
        if left > right {
            return None;
        }
        let wide = (paper.w - 2 * MARGIN).min(800);
        let x = paper.w - MARGIN - wide;
        let line = ((top + bottom) as i32 / 2 / LINE).max((bottom as i32 - LINE / 3) / LINE) + 1;
        Some(Rect::new(paper.x + x, paper.y + line.min(paper.h / LINE - 1).max(0) * LINE + 10, wide, 116))
    }

    /// The to-do of the list that is at this place: whether the place is in its box, and what
    /// ticking it does.
    fn row(&self, at: (i32, i32)) -> Option<(bool, Act)> {
        let listed = matches!(self.page(), Page::Todos | Page::Done | Page::Ink(Text::Todo(_)));
        self.hits.iter().find(|(place, act)| listed && matches!(act, Act::Tick(..)) && (place.y..place.y + place.h).contains(&at.1)).map(|(place, act)| (place.contains(at), act.clone()))
    }

    /// The paper of the page that is written on.
    fn sheet(&self, size: (i32, i32)) -> Rect {
        match (self.page(), self.grid) {
            (Page::Ink(Text::Slot(_)), Some((grid, ..))) => grid,
            (page, _) => self.paper.filter(|_| matches!(page, Page::Ink(Text::Todo(_)))).unwrap_or(sheet(page, size)),
        }
    }

    fn open(&mut self, page: Page) {
        if let Page::Write(what) | Page::Ink(what) = &page {
            (self.field, self.keyboard) = (Field::new(), Keyboard::new());
            self.field.limit = 1000;
            let form = |file| self.store.event(file);
            let now = match what {
                Text::TodoText(file) => self.store.todo(file.clone()).map(|todo| todo.text),
                Text::List(Some(id)) => self.store.lists.iter().find(|list| list.id == *id).map(|list| list.name.clone()),
                Text::EventTitle(file) => form(file).map(|form| form.title),
                Text::EventPlace(file) => form(file).map(|form| form.place),
                Text::FeedName(id) => self.store.feeds.iter().find(|feed| feed.id == *id).map(|feed| feed.name.clone()),
                Text::Note(file) => self.store.digests.iter().find(|digest| digest.file == *file).map(|digest| digest.note.clone()),
                Text::Todo(_) | Text::List(None) | Text::Event(_) | Text::Slot(_) | Text::Address => None,
            };
            // One line to type into: a text of several becomes one.
            self.field.set(&now.unwrap_or_default().replace(['\n', '\r'], " "));
            let before = match what {
                Text::TodoText(file) => self.store.todo(file.clone()).and_then(|todo| Some((picture::unpacked(&todo.picture?)?, todo.ink))),
                _ => None,
            };
            let (before, ink) = before.unzip();
            let size = self.image.size();
            self.pad = Pad::new(size.0.max(size.1), sheet(&page, size), before, ink.flatten().as_deref());
            // A new to-do is written where the list ends.
            if let (Text::Todo(_), Page::Ink(_), Some(paper)) = (what, &page, self.paper) {
                self.pad = Pad::new(size.0.max(size.1), paper, None, None);
            }
            if let (Text::Slot(_), Some((grid, hour, _))) = (what, self.grid) {
                self.pad = Pad::new(size.0.max(size.1), grid, None, None);
                self.pad.hours = Some((hour, self.days() as i32));
            }
        }
        // The hours of a day stay the same ones under the pen.
        let sheet = if let Page::Ink(Text::Slot(_) | Text::Todo(_)) = page { self.pages.last().map_or(0, |(_, sheet)| *sheet) } else { 0 };
        self.pages.push((page, sheet));
    }

    fn back(&mut self) {
        match self.pages.len() {
            1 => self.running = false,
            2 if self.rooted() => self.running = false,
            _ => drop(self.pages.pop()),
        }
    }

    /// Changes an event of our own.
    fn change(&mut self, file: &Path, how: impl FnOnce(&mut Form)) {
        let Some(mut form) = self.store.event(file) else { return };
        how(&mut form);
        form.end = form.end.max(form.start);
        let went = self.store.change_event(file, &form);
        self.kept(went);
    }

    fn save(&mut self) {
        let page = self.page().clone();
        let (Page::Write(what) | Page::Ink(what)) = page.clone() else { return };
        let text = self.field.text().trim().to_string();
        let ink = self.pad.ink();
        let written = if matches!(what, Text::Todo(_) | Text::TodoText(_)) { self.pad.packed().map(|png| (png, ink.clone())) } else { None };
        // Only what may be without words goes on without them.
        let titled = matches!((&page, &what), (Page::Ink(_), Text::Event(_))) && ink.is_some() || matches!(what, Text::Slot(_));
        if text.is_empty() && written.is_none() && !titled && !matches!(what, Text::EventPlace(_) | Text::Note(_) | Text::FeedName(_)) {
            return self.back();
        }
        if let Text::Address = what {
            match feed::address(&text) {
                Err(problem) => return self.said = problem,
                Ok(address) => {
                    let went = self.store.subscribe("", &address);
                    self.field.clear();
                    self.back();
                    if let Some(id) = self.kept(went) {
                        self.store.read_events();
                        self.fetch(vec![id], true);
                    }
                }
            }
            return;
        }
        self.back();
        match what {
            Text::Todo(due) => {
                let day = [None, Some(self.today), Some(self.today + Days::new(1)), None][due];
                let went = self.store.add_todo(self.view.as_deref().unwrap_or(GENERAL), &text, written, day);
                match self.kept(went) {
                    Some(file) => {
                        if text.is_empty() {
                            self.read(&file, ink);
                        }
                        if due == 3 {
                            self.open(Page::Date(Date::Due(file), self.today));
                        }
                    }
                    // What was written is still there, to try again.
                    None => {
                        let sheet = self.pages.last().map_or(0, |(_, sheet)| *sheet);
                        self.pages.push((page, sheet));
                        self.stirred = Instant::now();
                    }
                }
            }
            Text::TodoText(file) => {
                let inked = matches!(page, Page::Ink(_));
                // Text that the person typed or put right stays as it is.
                let reads = inked && self.store.todo(file.clone()).is_some_and(|todo| todo.text.is_empty() || todo.read);
                let went = if inked { self.store.todo_written(&file, written) } else { self.store.todo_text(&file, &text) };
                match self.kept(went) {
                    Some(()) if reads => self.read(&file, ink),
                    Some(()) => {}
                    None => self.pages.push((page, 0)),
                }
            }
            Text::List(id) => {
                let went = self.store.name_list(id.as_deref(), &text);
                self.kept(went);
            }
            Text::Event(day) => {
                // The next full hour, for an hour.
                let hour = self.store.now().hour().min(21) + 1;
                let start = day.and_time(NaiveTime::from_hms_opt(hour, 0, 0).unwrap_or_default());
                let went = self.store.add_event(&Form { title: text, place: String::new(), day: false, start, end: start + TimeDelta::hours(1), repeat: Repeat::Never, until: None, count: None });
                if let Some(file) = self.kept(went) {
                    self.nth = None;
                    // What was written by hand becomes the title in a moment (`heard`).
                    if titled {
                        self.read(&file, ink);
                    }
                    self.open(Page::Form(file));
                }
            }
            Text::Slot(day) => {
                let (Some(ways), Some((_, hour, first))) = (self.pad.ways(), self.grid) else { return };
                let Some((start, end, title)) = slot(&ways, hour, first) else { return };
                // The day is the one whose column the first stroke is in.
                let (left, right) = ways[0].iter().fold((f32::MAX, f32::MIN), |(left, right), point| (left.min(point.0), right.max(point.0)));
                let wide = self.grid.map_or(1, |(grid, ..)| grid.w) as f32 / self.days() as f32;
                let day = day + TimeDelta::days((((left + right) / 2.0 / wide) as i64).clamp(0, self.days() - 1));
                let at = |minutes: i64| day.and_time(NaiveTime::MIN) + TimeDelta::minutes(minutes);
                let went = self.store.add_event(&Form { title: String::new(), place: String::new(), day: false, start: at(start), end: at(end), repeat: Repeat::Never, until: None, count: None });
                // What was written in it becomes its title in a moment (`heard`).
                if let Some(file) = self.kept(went) {
                    self.read(&file, title);
                }
            }
            Text::EventTitle(file) => self.change(&file, |form| form.title = text),
            Text::EventPlace(file) => self.change(&file, |form| form.place = text),
            Text::FeedName(id) => {
                let went = self.store.name_feed(&id, &text);
                self.kept(went);
            }
            Text::Note(file) => {
                let went = self.store.note_on(&file, &text);
                self.kept(went);
            }
            Text::Address => {}
        }
    }

    /// Does what the last button of a question says (`last`), or the one before it.
    fn answer(&mut self, ask: Ask, last: bool) {
        let went = match &ask {
            Ask::Todo(file) | Ask::Digest(file) => std::fs::remove_file(file),
            Ask::Event(file, Some(nth)) if !last => self.store.skip_day(file, *nth),
            Ask::Event(file, _) => std::fs::remove_file(file),
            Ask::Done => self.listed().filter(|todo| todo.done.is_some()).try_for_each(|todo| std::fs::remove_file(&todo.file)),
            Ask::List(id) => {
                self.view = None;
                std::fs::remove_dir_all(self.store.root.join("todos").join(id))
            }
            Ask::Feed(id) => self.store.drop_feed(id),
        };
        self.kept(went);
        self.back();
    }

    pub fn act(&mut self, act: Act) {
        self.stirred = Instant::now();
        // A to-do that is being written under the list is kept before anything else is done.
        if matches!(self.page(), Page::Ink(Text::Todo(_))) && !matches!(act, Act::Due(_) | Act::Save) {
            self.save();
            // What could not be kept stays, and is not left.
            if matches!(self.page(), Page::Ink(Text::Todo(_))) {
                return;
            }
        }
        match act {
            Act::Back => self.back(),
            Act::Tab(Page::Calendar) => self.pages = self.calendar(self.today),
            Act::Tab(page) => self.pages = vec![(page, 0)],
            Act::Open(page) => self.open(page),
            Act::Event(file, nth) => {
                self.nth = nth;
                self.open(Page::Form(file));
            }
            Act::Sheet(sheet) => self.pages.last_mut().expect("there is always a page").1 = sheet,
            Act::Month(to) => match &mut self.pages.last_mut().expect("there is always a page").0 {
                Page::Date(_, month) => *month = to,
                Page::Day(day) => *day = to,
                _ => self.month = to.with_day(1).unwrap_or(to),
            },
            Act::Span(span) => {
                // Around the day that is looked at, or today if that is among them.
                let day = match self.page() {
                    Page::Day(day) if !(*day..*day + TimeDelta::days(self.days())).contains(&self.today) => *day,
                    Page::Calendar if !(self.month..self.month + Months::new(1)).contains(&self.today) => self.month,
                    _ => self.today,
                };
                self.span = span;
                let went = self.store.keep_span(span);
                self.kept(went);
                self.month = day.with_day(1).unwrap_or(day);
                self.pages = self.calendar(day);
            }
            Act::Tick(file, done) => {
                let went = self.store.todo_done(&file, done);
                self.kept(went);
            }
            Act::View(list) => {
                self.view = list;
                self.back();
            }
            Act::Put(file, list) => {
                let went = self.store.todo_list(&file, &list);
                if let Some(to) = self.kept(went) {
                    self.back();
                    // The page under this one is about the same to-do, in its new place.
                    self.pages.last_mut().expect("there is always a page").0 = Page::Todo(to);
                }
            }
            Act::Due(due) => {
                if let Page::Write(Text::Todo(now)) | Page::Ink(Text::Todo(now)) = &mut self.pages.last_mut().expect("there is always a page").0 {
                    *now = due;
                }
            }
            Act::Day(day) => {
                let Page::Date(what, _) = self.page().clone() else { return };
                self.back();
                match (what, day) {
                    (Date::Due(file), day) => {
                        let went = self.store.todo_due(&file, day);
                        self.kept(went);
                    }
                    (Date::Until(file), day) => self.change(&file, |form| (form.until, form.count) = (day.map(|day| day.max(form.start.date())), None)),
                    // An event that begins on another day lasts as long as before.
                    (Date::Starts(file), Some(day)) => self.change(&file, |form| {
                        let by = day - form.start.date();
                        (form.start, form.end) = (form.start + by, form.end + by);
                    }),
                    (Date::Ends(file), Some(day)) => self.change(&file, |form| form.end = day.and_time(form.end.time())),
                    (_, None) => {}
                }
            }
            Act::Hour(_) | Act::Minute(_) => {
                let Page::Time(file, begins) = self.page().clone() else { return };
                self.change(&file, |form| {
                    let old = if begins { form.start } else { form.end };
                    let new = match act {
                        Act::Hour(hour) => old.with_hour(hour),
                        Act::Minute(minute) => old.with_minute(minute),
                        _ => None,
                    };
                    let by = new.unwrap_or(old) - old;
                    if begins {
                        form.start += by;
                    }
                    form.end += by;
                });
            }
            Act::Whole(whole) => {
                let Page::Form(file) = self.page().clone() else { return };
                self.change(&file, |form| {
                    let at = |time: NaiveDateTime, hour| time.date().and_time(NaiveTime::from_hms_opt(hour, 0, 0).unwrap_or_default());
                    (form.day, form.start, form.end) = if whole { (true, at(form.start, 0), at(form.end, 0)) } else { (false, at(form.start, 9), at(form.end, 10)) };
                });
            }
            Act::Repeat(repeat) => {
                let Page::Repeats(file) = self.page().clone() else { return };
                self.back();
                self.change(&file, |form| {
                    form.repeat = repeat;
                    if repeat == Repeat::Never {
                        (form.until, form.count) = (None, None);
                    }
                });
            }
            Act::Ask(ask) => self.ask = Some(ask),
            Act::Answer(button) => {
                let Some(ask) = self.ask.take() else { return };
                let last = self.question(&ask).2.len() - 1;
                if button > 0 {
                    self.answer(ask, button == last);
                }
            }
            Act::Save => self.save(),
            Act::Swap => {
                let page = &mut self.pages.last_mut().expect("there is always a page").0;
                match page.clone() {
                    Page::Ink(what) => *page = Page::Write(what),
                    Page::Write(what) => *page = Page::Ink(what),
                    _ => {}
                }
            }
            Act::Eraser => self.pad.rubs = !self.pad.rubs,
            Act::Undo => self.pad.undo(),
            Act::Source(source) => {
                let Some(file) = &source.file else { return };
                // Asked again: it may have been locked since the page was drawn.
                if ui::lock::locked(file) {
                    return self.said = ui::lock::shut(&file.file_stem().unwrap_or_default().to_string_lossy());
                }
                let program = match file.extension().and_then(|ending| ending.to_str()) {
                    Some("note" | "notes") => "notes",
                    _ => "reader",
                };
                let file = file.to_string_lossy();
                let went = (self.start)(program, &[&[file.as_ref()], &source.place.split(' ').collect::<Vec<_>>()[..]].concat());
                if let Err(problem) = went {
                    eprintln!("planner: {program} was not started: {problem}");
                    self.said = "It could not be opened.".into();
                }
            }
            Act::Import(file) => {
                let went = store::bytes(&file).and_then(|bytes| self.store.import(&bytes));
                match went {
                    Ok((0, 0)) => self.said = "There is no event in this file.".into(),
                    went => {
                        if let Some((events, todos)) = self.kept(went) {
                            let todos = if todos > 0 { format!(" and {}", some(todos, "to-do")) } else { String::new() };
                            self.said = format!("{}{todos} added.", some(events, "event"));
                            self.back();
                        }
                    }
                }
            }
            Act::Update => {
                let all = self.store.feeds.iter().map(|feed| feed.id.clone()).collect();
                self.fetch(all, true);
            }
            Act::Export => {
                let went = self.store.export();
                if let Some(count) = self.kept(went) {
                    self.said = format!("{} written to the folder EXPORT.", some(count, "digest"));
                }
            }
        }
    }

    /// The row of a source: opens it at its place, if it is there and not locked.
    fn from(&self, source: &Source) -> Part {
        let icon = match source.file.as_deref().and_then(Path::extension).and_then(|ending| ending.to_str()) {
            _ if source.locked => "lock",
            Some("note" | "notes") => "notebook",
            _ => "file-text",
        };
        let off = source.locked || source.file.is_none();
        let value = if source.locked { "Locked" } else if off { "Not found" } else { "" };
        Part::Row(Item { icon, label: source.words.clone(), value: value.into(), tail: if off { Tail::None } else { Tail::Go }, off, act: (!off).then(|| Act::Source(source.clone())), ..Item::default() })
    }

    fn todo(&self, todo: &Todo, group: &str) -> Part {
        let locked = todo.source.as_ref().is_some_and(|source| source.locked);
        // Which list, where several are shown; which day, where the heading does not say it.
        let list = self.store.lists.iter().find(|list| list.id == todo.list && list.id != GENERAL && self.view.is_none()).map(|list| list.name.clone());
        let day = match todo.done {
            Some(done) => Some(short(done.date(), self.today)),
            None => todo.due.filter(|_| ["Overdue", "Later"].contains(&group)).map(|due| short(due, self.today)),
        };
        let written = todo.picture.clone().filter(|_| todo.text.is_empty() && !locked);
        let label = if locked { "Locked".into() } else if todo.text.is_empty() { "Writing".into() } else { todo.text.replace('\n', " ") };
        Part::Row(Item {
            icon: if todo.done.is_some() { "check-square" } else { "square" },
            label,
            value: [list, day].into_iter().flatten().map(|word| SMALL.fit(&word, 400)).collect::<Vec<_>>().join(" · "),
            act: Some(Act::Open(Page::Todo(todo.file.clone()))),
            icon_act: Some(Act::Tick(todo.file.clone(), todo.done.is_none())),
            picture: written,
            ..Item::default()
        })
    }

    fn excerpt(&self, digest: &Digest, wide: i32) -> Part {
        let locked = digest.source.as_ref().is_some_and(|source| source.locked);
        let mut lines = if locked { vec!["Locked".to_string()] } else { BODY.wrap(&digest.text, wide) };
        if lines.len() > 3 {
            lines.truncate(3);
            lines[2] = BODY.fit(&format!("{} …", lines[2]), wide);
        }
        let words = digest.source.as_ref().map_or(String::new(), |source| source.words.clone());
        let made = digest.made.map(|made| short(made.date(), self.today));
        Part::Row(Item {
            act: Some(Act::Open(Page::Digest(digest.file.clone()))),
            picture: digest.picture.clone().filter(|_| !locked),
            lines,
            under: [Some(words).filter(|words| !words.is_empty()), made].into_iter().flatten().collect::<Vec<_>>().join(" · "),
            ..Item::default()
        })
    }

    /// The parts of the page that is shown, for a page this `wide` between its margins; or the
    /// icon and words for one that has none.
    pub fn parts(&self, wide: i32) -> Result<Vec<Part>, (&'static str, &'static str)> {
        let mut parts = Vec::new();
        let text = |parts: &mut Vec<Part>, text: &str, kind: Type| parts.extend(kind.wrap(text, wide).into_iter().map(|line| Part::Text(kind.fit(&line, wide), kind)));
        match self.page() {
            Page::Todos => {
                let open: Vec<&Todo> = self.listed().collect();
                let group = |todo: &Todo| match todo.due {
                    Some(due) if due < self.today => "Overdue",
                    Some(due) if due == self.today => "Today",
                    Some(_) => "Later",
                    None => "No date",
                };
                for name in ["Overdue", "Today", "Later", "No date"] {
                    let of: Vec<Part> = open.iter().filter(|todo| todo.done.is_none() && group(todo) == name).map(|todo| self.todo(todo, name)).collect();
                    if !of.is_empty() {
                        parts.push(Part::Head(name.into()));
                        parts.extend(of);
                    }
                }
                let done = open.iter().filter(|todo| todo.done.is_some()).count();
                if done > 0 {
                    parts.push(Part::Head("Done".into()));
                    parts.push(item(some(done, "to-do"), "", Act::Open(Page::Done)));
                }
                if parts.is_empty() {
                    return Err(("check-square", "No to-dos yet"));
                }
            }
            Page::Done => {
                parts.extend(self.listed().filter(|todo| todo.done.is_some()).map(|todo| self.todo(todo, "")));
                if parts.is_empty() {
                    return Err(("check-square", "Nothing done yet"));
                }
            }
            Page::Lists => {
                let count = |id: Option<&str>| self.store.todos.iter().filter(|todo| todo.done.is_none() && id.is_none_or(|id| todo.list == id)).count();
                let row = |label: &str, id: Option<&str>| {
                    Part::Row(Item {
                        label: label.into(),
                        value: count(id).to_string(),
                        chosen: self.view.as_deref() == id,
                        act: Some(Act::View(id.map(String::from))),
                        tail: id.map_or(Tail::None, |_| Tail::Icon("pencil-simple")),
                        tail_act: id.map(|id| Act::Open(Page::List(id.into()))),
                        ..Item::default()
                    })
                };
                parts.push(row("All lists", None));
                parts.extend(self.store.lists.iter().map(|list| row(&list.name, Some(&list.id))));
            }
            Page::List(id) => parts.push(item("Name", self.list(id), Act::Open(Page::Write(Text::List(Some(id.clone())))))),
            Page::Put(file) => {
                let now = file.parent().and_then(Path::file_name).unwrap_or_default();
                parts.extend(self.store.lists.iter().map(|list| Part::Row(Item { label: list.name.clone(), tail: Tail::Tick(now == list.id.as_str()), act: Some(Act::Put(file.clone(), list.id.clone())), ..Item::default() })));
            }
            Page::Todo(file) => {
                let Some(todo) = self.store.todos.iter().find(|todo| todo.file == *file) else { return Err(("check-square", "This to-do is gone")) };
                let locked = todo.source.as_ref().is_some_and(|source| source.locked);
                if locked {
                    text(&mut parts, "Locked", STRONG);
                } else {
                    parts.extend(todo.picture.as_deref().and_then(picture::unpacked).map(Part::Picture));
                    if !todo.text.is_empty() {
                        text(&mut parts, &todo.text, STRONG);
                    }
                    parts.push(Part::Text(String::new(), SMALL));
                    parts.push(item("Text", if todo.text.is_empty() { "None" } else { "" }, Act::Open(Page::Write(Text::TodoText(file.clone())))));
                    parts.push(item("Handwriting", if todo.picture.is_none() { "None" } else { "" }, Act::Open(Page::Ink(Text::TodoText(file.clone())))));
                }
                parts.push(item("Due", todo.due.map_or("No date".into(), |due| short(due, self.today)), Act::Open(Page::Date(Date::Due(file.clone()), todo.due.unwrap_or(self.today)))));
                parts.push(item("List", self.list(&todo.list), Act::Open(Page::Put(file.clone()))));
                parts.push(Part::Row(Item { label: "Done".into(), tail: Tail::Switch(todo.done.is_some()), act: Some(Act::Tick(file.clone(), todo.done.is_none())), ..Item::default() }));
                if let Some(source) = &todo.source {
                    parts.push(Part::Head("From".into()));
                    parts.push(self.from(source));
                }
            }
            // What has no hour on that day; the rest is among its hours (`paint_day`).
            Page::Day(day) => {
                let night = (*day + Days::new(1)).and_time(NaiveTime::MIN);
                for event in self.store.events(*day, *day + Days::new(1)).into_iter().filter(|event| event.shown.on(*day) && (event.shown.day || (event.shown.start < day.and_time(NaiveTime::MIN) && event.shown.end > night))) {
                    parts.push(Part::Row(Item { label: titled(&event.shown.title), value: hours(&event, *day), act: Some(opens(&event)), ..Item::default() }));
                }
                // The to-dos that are due then are one line here: the room is for the hours.
                let due = self.store.todos.iter().filter(|todo| todo.due == Some(*day) && todo.done.is_none()).count();
                if due > 0 {
                    parts.push(item(&format!("{} due", some(due, "to-do")), "", Act::Tab(Page::Todos)));
                }
            }
            Page::Event(event) => {
                let shown = &event.shown;
                text(&mut parts, &titled(&shown.title), STRONG);
                parts.push(Part::Text(String::new(), SMALL));
                let last = if shown.day { shown.end.date() - Days::new(1) } else { shown.end.date() };
                let row = |label: &str, value: String| Part::Row(Item { label: label.into(), value, ..Item::default() });
                let time = |at: NaiveDateTime| if shown.day { String::new() } else { format!(" {}", cal::hour(at)) };
                parts.push(row("Starts", format!("{}{}", long(shown.start.date(), self.today), time(shown.start))));
                parts.push(row("Ends", format!("{}{}", long(last, self.today), time(shown.end))));
                if !event.place.is_empty() {
                    parts.push(row("Place", event.place.replace('\n', ", ")));
                }
                parts.push(row("Calendar", event.feed.clone().unwrap_or_default()));
                if !event.about.trim().is_empty() {
                    parts.push(Part::Head("Notes".into()));
                    parts.push(Part::Text(String::new(), SMALL));
                    text(&mut parts, event.about.trim(), BODY);
                }
            }
            Page::Form(file) => {
                let Some(form) = self.store.event(file) else { return Err(("calendar-blank", "This event is gone")) };
                let time = |at: NaiveDateTime| cal::hour(at);
                parts.push(item("Title", form.title.replace('\n', " "), Act::Open(Page::Write(Text::EventTitle(file.clone())))));
                parts.push(item("Place", form.place.replace('\n', ", "), Act::Open(Page::Write(Text::EventPlace(file.clone())))));
                parts.push(Part::Row(Item { label: "All day".into(), tail: Tail::Switch(form.day), act: Some(Act::Whole(!form.day)), ..Item::default() }));
                parts.push(item("Starts", long(form.start.date(), self.today), Act::Open(Page::Date(Date::Starts(file.clone()), form.start.date()))));
                if !form.day {
                    parts.push(item("Start time", time(form.start), Act::Open(Page::Time(file.clone(), true))));
                }
                parts.push(item("Ends", long(form.end.date(), self.today), Act::Open(Page::Date(Date::Ends(file.clone()), form.end.date()))));
                if !form.day {
                    parts.push(item("End time", time(form.end), Act::Open(Page::Time(file.clone(), false))));
                }
                parts.push(item("Repeats", form.repeat.word(), Act::Open(Page::Repeats(file.clone()))));
                if form.repeat != Repeat::Never {
                    let until = match (form.until, form.count) {
                        (Some(day), _) => long(day, self.today),
                        (_, Some(count)) => format!("After {}", some(count as usize, "time")),
                        _ => "No end".into(),
                    };
                    parts.push(item("Until", until, Act::Open(Page::Date(Date::Until(file.clone()), form.until.unwrap_or(form.start.date())))));
                }
            }
            Page::Repeats(file) => {
                let now = self.store.event(file).map(|form| form.repeat);
                parts.extend(REPEATS.map(|(repeat, word)| Part::Row(Item { label: word.into(), tail: Tail::Tick(now == Some(repeat)), act: Some(Act::Repeat(repeat)), ..Item::default() })));
            }
            Page::Calendars => {
                parts.push(Part::Head("From an address".into()));
                for feed in &self.store.feeds {
                    let at = feed.fetched.map_or("Not fetched yet".into(), |at: SystemTime| stamp(store::dated(self.store.zone, at), self.today));
                    parts.push(item(&feed.name, at, Act::Open(Page::Feed(feed.id.clone()))));
                }
                parts.push(Part::Row(Item { icon: "plus", label: "Add an address".into(), act: Some(Act::Open(Page::Write(Text::Address))), ..Item::default() }));
                if !self.store.feeds.is_empty() {
                    let busy = self.fetching.is_some();
                    parts.push(Part::Row(Item { icon: "arrows-clockwise", label: if busy { "Updating…" } else { "Update now" }.into(), off: busy, act: Some(Act::Update), ..Item::default() }));
                }
                parts.push(Part::Head("From a file".into()));
                parts.push(item("Add the events of a calendar file", "", Act::Open(Page::Import)));
            }
            Page::Feed(id) => {
                let Some(feed) = self.store.feeds.iter().find(|feed| feed.id == *id) else { return Err(("calendar-blank", "This calendar is gone")) };
                parts.push(item("Name", &feed.name, Act::Open(Page::Write(Text::FeedName(id.clone())))));
                parts.push(Part::Row(Item { label: "Address".into(), value: feed.host.clone(), ..Item::default() }));
                parts.push(Part::Row(Item { label: "Updated".into(), value: feed.fetched.map_or("Not yet".into(), |at| stamp(store::dated(self.store.zone, at), self.today)), ..Item::default() }));
            }
            Page::Import => {
                let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                parts.extend(self.store.importable().into_iter().map(|file| item(name(&file.with_extension("")), file.parent().filter(|folder| *folder != self.store.files).map(name).unwrap_or_default(), Act::Import(file.clone()))));
                if parts.is_empty() {
                    return Err(("calendar-blank", "No calendar files among your files"));
                }
            }
            Page::Digests => {
                parts.extend(self.store.digests.iter().map(|digest| self.excerpt(digest, wide)));
                if parts.is_empty() {
                    return Err(("quotes", "No digests yet"));
                }
            }
            Page::Digest(file) => {
                let Some(digest) = self.store.digests.iter().find(|digest| digest.file == *file) else { return Err(("quotes", "This digest is gone")) };
                if digest.source.as_ref().is_some_and(|source| source.locked) {
                    text(&mut parts, "Locked", STRONG);
                } else {
                    parts.extend(digest.picture.as_deref().and_then(picture::unpacked).map(Part::Picture));
                    if !digest.text.is_empty() {
                        text(&mut parts, &digest.text, BODY);
                    }
                    parts.push(Part::Head("Note".into()));
                    if !digest.note.is_empty() {
                        parts.push(Part::Text(String::new(), SMALL));
                        text(&mut parts, &digest.note, BODY);
                    }
                    parts.push(item(if digest.note.is_empty() { "Write a note" } else { "Change the note" }, "", Act::Open(Page::Write(Text::Note(file.clone())))));
                }
                parts.push(Part::Head("From".into()));
                parts.extend(digest.source.as_ref().map(|source| self.from(source)));
                parts.push(Part::Row(Item { label: "Added".into(), value: digest.made.map_or(String::new(), |made| stamp(made, self.today)), ..Item::default() }));
            }
            Page::Calendar | Page::Write(_) | Page::Ink(_) | Page::Date(..) | Page::Time(..) => {}
        }
        Ok(parts)
    }

    /// The to-dos of the list that is shown, or of all.
    fn listed(&self) -> impl Iterator<Item = &Todo> {
        self.store.todos.iter().filter(|todo| self.view.as_ref().is_none_or(|list| *list == todo.list))
    }

    fn list(&self, id: &str) -> &str {
        self.store.lists.iter().find(|list| list.id == id).map_or("General", |list| &list.name)
    }

    /// The bar's title, and at its right what can be done here.
    fn bar(&self) -> (String, Vec<(&'static str, Act)>) {
        let write = |what| Act::Open(Page::Write(what));
        // A new event is for the day that is looked at, or for today.
        let (title, right) = match self.page() {
            Page::Todos => (self.view.as_ref().map_or("Planner", |list| self.list(list)), vec![("list-bullets", Act::Open(Page::Lists)), ("plus", write(Text::Todo(0)))]),
            Page::Calendar => ("Planner", vec![("list-bullets", Act::Open(Page::Calendars)), ("plus", write(Text::Event(if self.month <= self.today && self.today < self.month + Months::new(1) { self.today } else { self.month })))]),
            Page::Digests => ("Planner", if self.store.digests.is_empty() { vec![] } else { vec![("export", Act::Export)] }),
            Page::Done => ("Done", vec![("trash", Act::Ask(Ask::Done))]),
            Page::Lists => ("Lists", vec![("plus", write(Text::List(None)))]),
            Page::List(id) => ("List", if id == GENERAL { vec![] } else { vec![("trash", Act::Ask(Ask::List(id.clone())))] }),
            Page::Todo(file) => ("To-do", vec![("trash", Act::Ask(Ask::Todo(file.clone())))]),
            Page::Put(_) => ("List", vec![]),
            Page::Day(day) if self.rooted() => ("Planner", vec![("list-bullets", Act::Open(Page::Calendars)), ("plus", write(Text::Event(if (*day..*day + TimeDelta::days(self.days())).contains(&self.today) { self.today } else { *day })))]),
            Page::Day(day) => ("Calendar", vec![("plus", write(Text::Event(*day)))]),
            Page::Event(_) => ("Event", vec![]),
            Page::Form(file) => ("Event", vec![("trash", Act::Ask(Ask::Event(file.clone(), self.nth)))]),
            Page::Repeats(_) => ("Repeats", vec![]),
            Page::Calendars => ("Calendars", vec![]),
            Page::Feed(id) => ("Calendar", vec![("trash", Act::Ask(Ask::Feed(id.clone())))]),
            Page::Import => ("Calendar files", vec![]),
            Page::Digest(file) => ("Digest", vec![("trash", Act::Ask(Ask::Digest(file.clone())))]),
            Page::Write(what) | Page::Ink(what) => (
                match what {
                    Text::Todo(_) => "New to-do",
                    Text::TodoText(_) => "To-do",
                    Text::List(None) => "New list",
                    Text::Event(_) | Text::Slot(_) => "New event",
                    Text::EventTitle(_) => "Title",
                    Text::EventPlace(_) => "Place",
                    Text::Address => "Address of the calendar",
                    Text::List(_) | Text::FeedName(_) => "Name",
                    Text::Note(_) => "Note",
                },
                match (self.page(), what) {
                    (Page::Ink(_), what) => {
                        let mut right = vec![(if self.pad.rubs { "!eraser" } else { "eraser" }, Act::Eraser), ("arrow-u-up-left", Act::Undo), ("check", Act::Save)];
                        if let Text::Event(_) = what {
                            right.insert(2, ("keyboard", Act::Swap));
                        }
                        right
                    }
                    (_, Text::Event(_)) => vec![("pen-nib", Act::Swap), ("check", Act::Save)],
                    _ => vec![("check", Act::Save)],
                },
            ),
            Page::Date(what, _) => (
                match what {
                    Date::Due(_) => "Due",
                    Date::Starts(_) => "Starts",
                    Date::Ends(_) => "Ends",
                    Date::Until(_) => "Until",
                },
                vec![],
            ),
            Page::Time(_, true) => ("Start time", vec![]),
            Page::Time(_, false) => ("End time", vec![]),
        };
        (title.to_string(), right)
    }

    fn paint(&mut self, c: &mut Canvas) {
        let (w, h) = (c.width(), c.height());
        c.fill(Rect::new(0, 0, w, h), WHITE);
        self.hits.clear();
        self.sheets = 1;
        // A new to-do is written on the list itself: all of it is drawn as it is without one.
        let written = if let Page::Ink(Text::Todo(due)) = self.page() { Some(*due) } else { None };
        let held = written.map(|_| {
            let sheet = self.pages.last().map_or(0, |(_, sheet)| *sheet);
            std::mem::replace(&mut self.pages, vec![(Page::Todos, sheet)])
        });
        let (title, right) = self.bar();
        let close = matches!(self.page(), Page::Write(_) | Page::Ink(_));
        let places = kit::bar(c, &title, if close { "x" } else { "caret-left" }, &right.iter().map(|(icon, _)| *icon).collect::<Vec<_>>());
        self.hits.push((places.left, Act::Back));
        self.hits.extend(places.right.into_iter().zip(right).map(|(place, (_, act))| (place, act)));
        let mut top = BAR;
        if let Some(tab) = [Page::Todos, Page::Calendar, Page::Digests].iter().position(|page| page == self.page()).or(self.rooted().then_some(1)) {
            let boxes = kit::choice(c, Rect::new(MARGIN, BAR + 28, w - 2 * MARGIN, 118), &["To-dos", "Calendar", "Digests"], tab, BODY);
            self.hits.extend(boxes.into_iter().zip([Page::Todos, Page::Calendar, Page::Digests]).map(|(place, page)| (place, Act::Tab(page))));
            top += 28 + 118;
        }
        if matches!(self.page(), Page::Calendar | Page::Day(_) | Page::Ink(Text::Slot(_))) {
            let chosen = VIEWS.iter().position(|(_, span)| *span == if self.page() == &Page::Calendar { 0 } else { self.days() }).unwrap_or(0);
            let boxes = kit::choice(c, Rect::new(MARGIN, top + 20, w - 2 * MARGIN, VIEW - 20), &VIEWS.map(|(name, _)| name), chosen, SMALL);
            self.hits.extend(boxes.into_iter().zip(VIEWS).map(|(place, (_, span))| (place, Act::Span(span))));
            top += VIEW;
        }
        // While the pen writes in a day, only the bar answers.
        if let Page::Ink(Text::Slot(_)) = self.page() {
            self.hits.truncate(1 + self.bar().1.len());
        }
        match self.page().clone() {
            Page::Calendar => self.paint_month(c, top + 14),
            Page::Date(what, month) => self.paint_days(c, what, month),
            Page::Time(file, begins) => self.paint_time(c, &file, begins),
            Page::Write(what) => self.paint_typing(c, &what),
            Page::Day(day) | Page::Ink(Text::Slot(day)) => self.paint_day(c, top, day),
            page @ Page::Ink(_) => {
                let sheet = sheet(&page, (w, h));
                self.pad.show(c, sheet, Rect::new(0, 0, sheet.w, sheet.h));
            }
            _ => self.paint_parts(c, top),
        }
        if let (Some(pages), Some(due)) = (held, written) {
            self.pages = pages;
            self.dues = None;
            if let Some(paper) = self.paper {
                self.pad.show(c, paper, Rect::new(0, 0, paper.w, paper.h));
                self.dues = self.beside(paper);
            }
            if let Some(place) = self.dues {
                let boxes = kit::choice(c, place, &DUES, due, SMALL);
                self.hits.extend(boxes.into_iter().enumerate().map(|(n, place)| (place, Act::Due(n))));
            }
        }
        if let Some(ask) = &self.ask {
            let (title, text, buttons) = self.question(ask);
            let boxes = kit::ask(c, &title, &text, buttons);
            // Nothing else answers while a question stands.
            self.hits = boxes.into_iter().enumerate().map(|(n, place)| (place, Act::Answer(n))).collect();
        }
        if !self.said.is_empty() {
            kit::notice(c, &self.said);
        }
    }

    fn paint_parts(&mut self, c: &mut Canvas, top: i32) {
        let (w, h) = (c.width(), c.height());
        let wide = w - 2 * MARGIN;
        let writes = matches!(self.page(), Page::Todos);
        self.paper = None;
        let parts = match self.parts(wide) {
            Ok(parts) => parts,
            // An empty list of to-dos is paper to write the first one on.
            Err(_) if writes => {
                let paper = Rect::new(0, top, w, h - top);
                pad::rules(c, paper, paper, None);
                return self.paper = Some(paper);
            }
            Err((icon, words)) => return kit::empty(c, Rect::new(0, top, w, h - top), icon, words),
        };
        // A list that begins without a heading stands a little below what is over it.
        let top = top + match (parts.first(), self.page()) {
            (Some(Part::Text(..) | Part::Picture(_)), _) => 40,
            (_, Page::Digests) => 20,
            _ => 0,
        };
        self.rows = top;
        let heights: Vec<i32> = parts.iter().map(|part| part.height(wide)).collect();
        // Under the to-dos two lines stay free on every sheet, to write the next one on.
        let kept = if writes { 24 + 280 } else { 0 };
        let mut sheets = sheets(&parts, &heights, h - top - kept);
        if sheets.len() > 1 {
            sheets = self::sheets(&parts, &heights, h - top - kept - FOOT);
        }
        self.sheets = sheets.len();
        let at = &mut self.pages.last_mut().expect("there is always a page").1;
        *at = (*at).min(sheets.len() - 1);
        let sheet = *at;
        let mut y = top;
        for &n in &sheets[sheet] {
            self.paint_part(c, &parts[n], Rect::new(0, y, w, heights[n]));
            y += heights[n];
        }
        // Where the list ends the paper begins, if there is room for a line of writing: ruled
        // like the sheet that the first stroke opens, so that nothing moves under the pen.
        let free = Rect::new(0, y + 24, w, h - if sheets.len() > 1 { FOOT } else { 0 } - y - 24);
        if writes && free.h >= 200 {
            pad::rules(c, free, free, None);
            self.paper = Some(free);
        }
        if sheets.len() > 1 {
            let (back, on) = kit::pager(c, Rect::new(MARGIN, h - FOOT, wide, FOOT), sheet + 1, sheets.len());
            self.hits.extend([(back, Act::Sheet(sheet.saturating_sub(1))), (on, Act::Sheet((sheet + 1).min(sheets.len() - 1)))]);
        }
    }

    /// A day: what has no hour, then its hours with the events in them. The pen books an hour
    /// by drawing a box there and writing in it (`slot`).
    fn paint_day(&mut self, c: &mut Canvas, top: i32, day: NaiveDate) {
        let (w, h) = (c.width(), c.height());
        let (wide, inked, kept) = (w - 2 * MARGIN, matches!(self.page(), Page::Ink(_)), self.hits.len());
        let days = self.days();
        let last = day + TimeDelta::days(days - 1);
        let title = match days {
            1 => long(day, self.today),
            _ if day.month() == last.month() => format!("{} - {}", day.day(), last.format("%-d %B %Y")),
            _ => format!("{} - {}", day.format("%-d %b"), last.format("%-d %b %Y")),
        };
        let here = (day..=last).contains(&self.today);
        let mut y = self.stepper(c, top, &title, day - TimeDelta::days(days), day + TimeDelta::days(days), (!here).then_some(self.first(self.today)));
        let side = (w - GUTTER - MARGIN) / days as i32;
        let column = |n: i64| GUTTER + n as i32 * side;
        let events = self.store.events(day, last + Days::new(1));
        if days == 1 {
            let pages = std::mem::replace(&mut self.pages, vec![(Page::Day(day), 0)]);
            let rows = self.parts(wide).unwrap_or_default();
            self.pages = pages;
            // The hours keep room for two of them, whatever else the day has.
            for part in &rows {
                let high = part.height(wide);
                if y + high > h - FOOT - 2 * HOUR - 24 {
                    break;
                }
                self.paint_part(c, part, Rect::new(0, y, w, high));
                y += high;
            }
        } else {
            // Over each day its name, and what it has with no hour: the first, and how many more.
            let line = SMALL.line();
            for n in 0..days {
                let of = day + TimeDelta::days(n);
                let name = Rect::new(column(n) + 4, y, side - 8, 52);
                if of == self.today {
                    c.round(name, 10, BLACK);
                }
                c.label(name, &of.format(if side < 300 { "%a %-d" } else { "%A %-d" }).to_string(), SMALL, if of == self.today { WHITE } else { BLACK }, Align::Centre);
                let whole: Vec<&Event> = events.iter().filter(|event| event.shown.day && event.shown.on(of)).collect();
                if let Some(event) = whole.first() {
                    let more = if whole.len() > 1 { format!(" +{}", whole.len() - 1) } else { String::new() };
                    let mut text = titled(&event.shown.title);
                    // Cut at the edge, without dots: there is room for a few letters only.
                    while SMALL.width(&text) + SMALL.width(&more) > side - 16 && text.pop().is_some() {}
                    c.text(&format!("{}{more}", text.trim_end()), column(n) + 8, y + 58, SMALL, BLACK);
                    self.hits.push((Rect::new(column(n), y + 52, side, line), opens(event)));
                }
            }
            y += 52 + line;
        }
        y += 24;
        let room = h - FOOT - y;
        let per = [8, 6, 4, 3, 2].into_iter().find(|per| room / per >= HOUR).unwrap_or(2);
        let (hour, sheets) = (room / per, 24 / per as usize);
        // The sheet that a day is opened on has eight o'clock; the number counts from there.
        let turned = self.pages.last().map_or(0, |(_, sheet)| *sheet);
        let sheet = turned.wrapping_add(8 / per as usize).min(sheets - 1);
        let first = sheet as i32 * per;
        let grid = Rect::new(GUTTER, y, side * days as i32, hour * per);
        if inked {
            self.pad.show(c, grid, Rect::new(0, 0, grid.w, grid.h));
        } else {
            pad::rules(c, grid, grid, Some((hour, days as i32)));
        }
        for n in 0..per {
            c.text(&format!("{:02}:00", first + n), MARGIN, grid.y + n * hour + 12, SMALL, BLACK);
        }
        let down = |minutes: i64| (grid.y + ((minutes - first as i64 * 60) * hour as i64 / 60) as i32).clamp(grid.y, grid.y + grid.h);
        for n in 0..days {
            let of = day + TimeDelta::days(n);
            let morning = of.and_time(NaiveTime::MIN);
            // Events at the same time stand beside each other.
            let mut events: Vec<(i64, i64, &Event)> = events.iter().filter(|event| event.shown.on(of) && !event.shown.day).filter_map(|event| {
                let (from, to) = ((event.shown.start - morning).num_minutes().max(0), (event.shown.end - morning).num_minutes().min(24 * 60));
                (from < 24 * 60 && to - from < 24 * 60).then(|| (from, to.max(from + 30), event))
            }).collect();
            events.sort_by_key(|(from, ..)| *from);
            let mut columns: Vec<i64> = Vec::new();
            let placed: Vec<usize> = events.iter().map(|(from, to, _)| {
                let column = columns.iter().position(|end| end <= from).unwrap_or(columns.len());
                columns.resize(columns.len().max(column + 1), 0);
                columns[column] = *to;
                column
            }).collect();
            for ((from, to, event), beside) in events.iter().zip(placed) {
                let part = side / columns.len() as i32;
                let place = Rect::new(column(n) + beside as i32 * part + if days > 1 { 4 } else { 0 }, down(*from), part - 8, down(*to) - down(*from));
                if place.h < 8 {
                    continue;
                }
                c.fill(place, WHITE);
                c.frame(place, 3, BLACK);
                let kind = if place.h >= 2 * BODY.cap() + 20 && days == 1 { BODY } else { SMALL };
                let edge = if days > 1 { 8 } else { 16 };
                if place.h >= kind.cap() + 12 {
                    let mut text = titled(&event.shown.title);
                    if days == 1 {
                        text = kind.fit(&text, place.w - 2 * edge);
                    }
                    while kind.width(&text) > place.w - 2 * edge && text.pop().is_some() {}
                    c.text(text.trim_end(), place.x + edge, place.y + ((place.h - kind.cap()) / 2).min(20), kind, BLACK);
                }
                // A short one is still large enough for a finger.
                let more = (110 - place.h).max(0) / 2;
                self.hits.push((Rect::new(place.x, place.y - more, place.w, place.h + 2 * more), opens(event)));
            }
        }
        if sheets > 1 {
            let (back, on) = kit::pager(c, Rect::new(MARGIN, h - FOOT, wide, FOOT), sheet + 1, sheets);
            self.hits.extend([(back, Act::Sheet(if sheet > 0 { turned.wrapping_sub(1) } else { turned })), (on, Act::Sheet(if sheet + 1 < sheets { turned.wrapping_add(1) } else { turned }))]);
        }
        (self.grid, self.paper) = (Some((grid, hour, first as u32)), Some(grid));
        // While the pen writes, only the bar answers.
        if inked {
            self.hits.truncate(kept);
        }
    }

    fn paint_part(&mut self, c: &mut Canvas, part: &Part, rect: Rect) {
        let inner = Rect::new(rect.x + MARGIN, rect.y, rect.w - 2 * MARGIN, rect.h);
        match part {
            Part::Head(text) => drop(kit::heading(c, rect.y, text)),
            Part::Text(text, kind) => drop(c.text(text, inner.x, rect.y + (rect.h - kind.cap()) / 2, *kind, BLACK)),
            Part::Picture(grey) => grey.draw(c, Rect::new(inner.x, rect.y + 28, inner.w, rect.h - 56)),
            Part::Row(item) => {
                if item.picture.is_none() && item.lines.is_empty() && item.under.is_empty() {
                    kit::row(c, rect, &Row { icon: item.icon, label: &item.label, value: &item.value, tail: item.tail, chosen: item.chosen, off: item.off });
                } else {
                    // The icon and the value as in every row, and the rest beside them.
                    kit::row(c, rect, &Row { icon: item.icon, value: &item.value, ..Row::default() });
                    let (x, mut y) = (inner.x + inner.w - item.room(inner.w) - if item.value.is_empty() { 0 } else { SMALL.width(&item.value) + 32 }, rect.y + 24);
                    match item.picture.as_deref().and_then(picture::unpacked) {
                        Some(grey) => {
                            let room = Rect::new(x, y, item.room(inner.w), WRITING);
                            let high = picture::fit((grey.w, grey.h), (room.w, room.h)).1;
                            // Low writing stands in the middle of its row.
                            let down = if item.under.is_empty() { (rect.h - high) / 2 - 24 } else { 0 };
                            grey.draw(c, Rect::new(x, y + down, room.w, room.h));
                        }
                        None => {
                            for line in &item.lines {
                                c.text(&BODY.fit(line, inner.w), x, y + (BODY.line() - BODY.cap()) / 2, BODY, BLACK);
                                y += BODY.line();
                            }
                        }
                    }
                    if !item.under.is_empty() {
                        c.text(&SMALL.fit(&item.under, inner.w), x, rect.y + rect.h - 24 - SMALL.cap(), SMALL, BLACK);
                    }
                }
                let side = MARGIN + ICON + 32;
                // What lies over the row answers before it.
                self.hits.extend(item.icon_act.clone().map(|act| (Rect::new(rect.x, rect.y, side, rect.h), act)));
                self.hits.extend(item.tail_act.clone().map(|act| (Rect::new(rect.x + rect.w - side, rect.y, side, rect.h), act)));
                self.hits.extend(item.act.clone().filter(|_| !item.off).map(|act| (rect, act)));
            }
        }
    }

    /// "‹ › December 2026", and a way to today. Returns the y below it.
    fn stepper(&mut self, c: &mut Canvas, y: i32, title: &str, back: NaiveDate, on: NaiveDate, today: Option<NaiveDate>) -> i32 {
        let w = c.width();
        let boxes = [Rect::new(MARGIN / 2, y, 118, ROW), Rect::new(MARGIN / 2 + 118, y, 118, ROW)];
        for (place, icon) in boxes.iter().zip(["caret-left", "caret-right"]) {
            c.icon(*place, icon, 44, BLACK);
        }
        let button = Rect::new(w - MARGIN - 240, y + 9, 240, 110);
        let x = boxes[1].x + boxes[1].w + 16;
        c.label(Rect::new(x, y, button.x - x - 16, ROW), title, STRONG, BLACK, Align::Left);
        if let Some(today) = today {
            kit::button(c, button, "Today", Look::Plain);
            self.hits.push((button, Act::Month(today)));
        }
        self.hits.extend([(boxes[0], Act::Month(back)), (boxes[1], Act::Month(on))]);
        y + ROW
    }

    /// A month from `y` down to `bottom`, its stepper over it: the days' boxes. `chosen` is
    /// white on black.
    fn grid(&mut self, c: &mut Canvas, y: i32, bottom: i32, month: NaiveDate, chosen: Option<NaiveDate>) -> Vec<(NaiveDate, Rect)> {
        let first = month.with_day(1).unwrap_or(month);
        let next = first + Months::new(1);
        let here = first <= self.today && self.today < next;
        // Where a day is chosen, "Today" is a day to choose.
        let choosing = matches!(self.page(), Page::Date(..));
        let mut y = self.stepper(c, y, &first.format("%B %Y").to_string(), first - Months::new(1), next, (!here && !choosing).then_some(self.today));
        let (left, wide) = (MARGIN / 2, c.width() - MARGIN);
        let column = |n: i32| left + wide * n / 7;
        // The day of the week that the month begins with, counted from the week's first.
        let skip = first.weekday().days_since(self.store.week) as i32;
        let start = first - Days::new(skip as u64);
        for n in 0..7 {
            let name = (start + Days::new(n as u64)).format("%a").to_string();
            c.label(Rect::new(column(n) + 14, y, wide / 7 - 14, 52), &name, SMALL, BLACK, Align::Left);
        }
        y += 58;
        let days = (next - first).num_days() as i32;
        let weeks = (skip + days + 6) / 7;
        let row = |n: i32| y + (bottom - y) * n / weeks;
        let mut boxes = Vec::new();
        for n in 0..=weeks {
            c.fill(Rect::new(left, row(n) - if n == 0 { EDGE } else { RULE }, wide, if n == 0 { EDGE } else { RULE }), BLACK);
        }
        for n in 0..days {
            let (day, at) = (first + Days::new(n as u64), skip + n);
            let cell = Rect::new(column(at % 7), row(at / 7), column(at % 7 + 1) - column(at % 7), row(at / 7 + 1) - row(at / 7) - RULE);
            let number = (n + 1).to_string();
            let mark = Rect::new(cell.x + 4, cell.y + 6, HEAD.width(&number).max(40) + 20, 50);
            if chosen == Some(day) {
                c.round(mark, 10, BLACK);
            } else if day == self.today && chosen.is_some() {
                c.ring(mark, 10, RULE + 1, BLACK);
            }
            c.label(mark, &number, HEAD, if chosen == Some(day) { WHITE } else { BLACK }, Align::Centre);
            boxes.push((day, cell));
        }
        boxes
    }

    fn paint_month(&mut self, c: &mut Canvas, top: i32) {
        let bottom = c.height() - MARGIN / 2;
        let events = self.store.events(self.month, self.month + Months::new(1));
        let todos: Vec<(NaiveDate, String)> = self.store.todos.iter().filter(|todo| todo.done.is_none()).filter_map(|todo| {
            let hidden = todo.text.is_empty() || todo.source.as_ref().is_some_and(|source| source.locked);
            Some((todo.due?, if hidden { "To-do".into() } else { todo.text.replace('\n', " ") }))
        }).collect();
        for (day, cell) in self.grid(c, top, bottom, self.month, Some(self.today)) {
            let of: Vec<(bool, String)> = events.iter().filter(|event| event.shown.on(day)).map(|event| (false, titled(&event.shown.title))).chain(todos.iter().filter(|(due, _)| *due == day).map(|(_, text)| (true, text.clone()))).collect();
            let line = SMALL.line();
            let room = ((cell.h - 62) / line).max(0) as usize;
            // The last line says how many more there are, if not all have one.
            let shown = if of.len() > room { room.saturating_sub(1) } else { of.len() };
            let mut y = cell.y + 62;
            for (todo, text) in &of[..shown] {
                let mut x = cell.x + 10;
                if *todo {
                    c.frame(Rect::new(x, y + (SMALL.cap() - 20) / 2 + 4, 20, 20), RULE + 1, BLACK);
                    x += 28;
                }
                // Cut at the edge, without dots: there is room for a few letters only.
                let mut text = text.clone();
                while SMALL.width(&text) > cell.x + cell.w - 6 - x && text.pop().is_some() {}
                c.text(text.trim_end(), x, y + 4, SMALL, BLACK);
                y += line;
            }
            if shown < of.len() {
                let more = format!("+{}", of.len() - shown);
                // Without a line for it, it stands beside the number.
                let at = if room > 0 { (cell.x + 10, y + 4) } else { (cell.x + cell.w - 12 - SMALL.width(&more), cell.y + 18) };
                c.text(&more, at.0, at.1, SMALL, BLACK);
            }
            self.hits.push((cell, Act::Open(Page::Day(self.first(day)))));
        }
    }

    fn paint_days(&mut self, c: &mut Canvas, what: Date, month: NaiveDate) {
        let (w, h) = (c.width(), c.height());
        let (none, now) = match &what {
            Date::Due(file) => ("No date", self.store.todo(file.clone()).and_then(|todo| todo.due)),
            Date::Starts(file) => ("", self.store.event(file).map(|form| form.start.date())),
            Date::Ends(file) => ("", self.store.event(file).map(|form| form.end.date())),
            Date::Until(file) => ("No end", self.store.event(file).and_then(|form| form.until)),
        };
        let foot = h - MARGIN - 118;
        // Nothing is chosen on a day that no month has.
        for (day, cell) in self.grid(c, BAR, (foot - 28).min(BAR + ROW + 58 + 6 * 190), month, Some(now.unwrap_or(NaiveDate::MIN))) {
            self.hits.push((cell, Act::Day(Some(day))));
        }
        let mut buttons = vec![];
        if let Date::Due(_) = what {
            buttons.extend([("Today", Some(self.today)), ("Tomorrow", Some(self.today + Days::new(1)))]);
        }
        if !none.is_empty() {
            buttons.push((none, None));
        }
        for (n, (label, day)) in buttons.into_iter().enumerate() {
            let place = Rect::new(MARGIN + n as i32 * (380 + 28), foot, 380.min(w - 2 * MARGIN), 118);
            kit::button(c, place, label, Look::Plain);
            self.hits.push((place, Act::Day(day)));
        }
    }

    fn paint_time(&mut self, c: &mut Canvas, file: &Path, begins: bool) {
        let Some(form) = self.store.event(file) else { return };
        let now = if begins { form.start } else { form.end };
        let mut y = BAR;
        let columns = if c.width() > c.height() { 12 } else { 6 };
        let wide = c.width() - 2 * MARGIN;
        for (title, count, step, chosen) in [("Hour", 24, 1, now.hour()), ("Minute", 60, 5, now.minute())] {
            y = kit::heading(c, y, title) + 14;
            for (n, value) in (0..count).step_by(step).enumerate() {
                let (row, column) = (n as i32 / columns, n as i32 % columns);
                let place = Rect::new(MARGIN + wide * column / columns, y + row * 124, wide / columns, 124);
                let on = value == chosen;
                c.round(place.inset(5), RADIUS, if on { BLACK } else { WHITE });
                c.ring(place.inset(5), RADIUS, RULE + 1, BLACK);
                c.label(place, &format!("{value:02}"), BODY, if on { WHITE } else { BLACK }, Align::Centre);
                self.hits.push((place, if count == 24 { Act::Hour(value) } else { Act::Minute(value) }));
            }
            y += ((count as i32 / step as i32) + columns - 1) / columns * 124;
        }
    }

    fn field_box(c: &Canvas) -> Rect {
        Rect::new(MARGIN, BAR + 48, c.width() - 2 * MARGIN, 118)
    }

    pub fn keys_box(c: &Canvas) -> Rect {
        Rect::new(8, c.height() - KEYS - 8, c.width() - 16, KEYS)
    }

    fn paint_dues(&mut self, c: &mut Canvas, y: i32, due: usize) {
        let boxes = kit::choice(c, Rect::new(MARGIN, y, c.width() - 2 * MARGIN, 118), &DUES, due, BODY);
        self.hits.extend(boxes.into_iter().enumerate().map(|(n, place)| (place, Act::Due(n))));
    }

    fn paint_typing(&mut self, c: &mut Canvas, what: &Text) {
        let place = Self::field_box(c);
        self.field.draw(c, place, true);
        let below = place.y + place.h;
        if let Text::Todo(due) = what {
            self.paint_dues(c, below + 36, *due);
        }
        if let Text::Address = what {
            kit::note(c, below, "It begins with https. Whoever knows it can read the calendar, so it is not shown again.");
        }
        self.keyboard.draw(c, Self::keys_box(c));
    }

    /// Draws the page beside the screen, and what differs onto it.
    pub fn render(&mut self, canvas: &mut Canvas) {
        self.look();
        let size = (canvas.width(), canvas.height());
        if self.image.size() != size {
            self.image = Image::new(size.0, size.1);
        }
        let mut image = std::mem::replace(&mut self.image, Image::new(1, 1));
        self.paint(&mut image.canvas());
        canvas.update(image.pixels());
        self.image = image;
    }

    /// The title and text of a question, and its buttons.
    fn question(&self, ask: &Ask) -> (String, String, &'static [&'static str]) {
        let yes: &[&str] = &["Cancel", "Delete"];
        match ask {
            Ask::Todo(_) => ("Delete this to-do?".into(), "It cannot be brought back.".into(), yes),
            Ask::Done => ("Delete all done to-dos?".into(), format!("{}.", some(self.listed().filter(|todo| todo.done.is_some()).count(), "to-do")), yes),
            Ask::List(id) => (
                "Delete this list?".into(),
                match self.store.todos.iter().filter(|todo| todo.list == *id).count() {
                    0 => "It is empty.".into(),
                    count => format!("{} on it, done or not, will be deleted too.", some(count, "to-do")),
                },
                yes,
            ),
            Ask::Event(_, Some(_)) => ("Delete this event?".into(), "It repeats: only this day can be deleted, or all of them.".into(), &["Cancel", "This day", "All days"]),
            Ask::Event(..) => ("Delete this event?".into(), "It cannot be brought back.".into(), yes),
            Ask::Digest(_) => ("Delete this digest?".into(), "The page it came from stays as it is.".into(), yes),
            Ask::Feed(_) => ("Remove this calendar?".into(), "Its events are no longer shown here. The calendar itself stays as it is.".into(), &["Cancel", "Remove"]),
        }
    }

    fn turn(&mut self, on: bool) {
        let sheet = self.pages.last().map_or(0, |(_, sheet)| *sheet);
        let days = if on { 1 } else { -1 };
        match self.page().clone() {
            Page::Calendar => self.act(Act::Month(months(self.month, days))),
            Page::Date(_, month) => self.act(Act::Month(months(month.with_day(1).unwrap_or(month), days))),
            // The hours of the day stay the ones that are shown.
            Page::Day(day) => self.act(Act::Month(day + TimeDelta::days(days as i64 * self.days()))),
            _ => self.act(Act::Sheet(if on { (sheet + 1).min(self.sheets - 1) } else { sheet.saturating_sub(1) })),
        }
    }
}

/// The paper of a page that is written on, on a screen of this size: all that is under the bar,
/// or under the choice of the day.
fn sheet(page: &Page, (w, h): (i32, i32)) -> Rect {
    let top = if let Page::Ink(Text::Todo(_)) = page { BAR + 28 + 118 + 28 } else { BAR };
    Rect::new(0, top, w, h - top)
}

/// What a touch of this event opens.
fn opens(event: &Event) -> Act {
    match &event.feed {
        Some(_) => Act::Open(Page::Event(Box::new(event.clone()))),
        None => Act::Event(event.file.clone(), event.shown.nth),
    }
}

/// What the pen booked among the hours of a day, each `hour` pixels high from the `first` one:
/// when it begins and ends, in minutes of the day, and the ways of what is written as its title.
/// A box that is drawn says both times, to the quarter of an hour, and the rest is the title.
/// Writing with no box around it is an hour from the half hour it stands in.
pub fn slot(ways: &[Vec<(f32, f32)>], hour: i32, first: u32) -> Option<(i64, i64, Option<String>)> {
    let ways: Vec<&Vec<(f32, f32)>> = ways.iter().filter(|way| !way.is_empty()).collect();
    let bounds = |ways: &[&Vec<(f32, f32)>]| ways.iter().flat_map(|way| way.iter()).fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |(l, t, r, b), &(x, y)| (l.min(x), t.min(y), r.max(x), b.max(y)));
    // A box: the pen went along most of all four sides of what it drew, in up to four ways.
    let boxed = |ways: &[&Vec<(f32, f32)>]| {
        let (l, t, r, b) = bounds(ways);
        let (wide, high) = (r - l, b - t);
        let near = (wide.min(high) * 0.15).max(12.0);
        let mut along = [[false; 10]; 4];
        for way in ways {
            for (n, &(x, y)) in way.iter().enumerate() {
                let (fx, fy) = way[n.saturating_sub(1)];
                let steps = ((x - fx).abs().max((y - fy).abs()) / 4.0).ceil().max(1.0) as usize;
                for step in 0..=steps {
                    let (x, y) = (fx + (x - fx) * step as f32 / steps as f32, fy + (y - fy) * step as f32 / steps as f32);
                    let (across, down) = ((((x - l) / wide * 10.0) as usize).min(9), (((y - t) / high * 10.0) as usize).min(9));
                    for (side, is, part) in [(0, y - t < near, across), (1, b - y < near, across), (2, x - l < near, down), (3, r - x < near, down)] {
                        along[side][part] |= is;
                    }
                }
            }
        }
        wide >= 120.0 && high >= 40.0 && along.iter().all(|side| side.iter().filter(|went| **went).count() >= 7)
    };
    let minute = |y: f32| first as f32 * 60.0 + y * 60.0 / hour as f32;
    let (start, end, title) = match (1..=ways.len().min(4)).find(|&n| boxed(&ways[..n])) {
        Some(n) => {
            let (_, top, _, bottom) = bounds(&ways[..n]);
            let start = (minute(top) / 15.0).round() as i64 * 15;
            (start, ((minute(bottom) / 15.0).round() as i64 * 15).max(start + 15), &ways[n..])
        }
        None => {
            let (_, top, _, bottom) = bounds(&ways);
            let start = (minute((top + bottom) / 2.0) / 30.0).floor() as i64 * 30;
            (start, start + 60, &ways[..])
        }
    };
    let start = start.clamp(0, 24 * 60 - 15);
    let (left, top, ..) = bounds(title);
    let spelt = |way: &&Vec<(f32, f32)>| way.iter().map(|(x, y)| format!("{:.0}:{:.0}", x - left, y - top)).collect::<Vec<_>>().join(" ");
    (!ways.is_empty()).then(|| (start, end.min(24 * 60), Some(title.iter().map(spelt).collect::<Vec<_>>().join("/")).filter(|ink| !ink.is_empty())))
}

fn months(from: NaiveDate, by: i32) -> NaiveDate {
    if by > 0 { from + Months::new(1) } else { from - Months::new(1) }
}

fn titled(title: &str) -> String {
    if title.is_empty() { "No title".into() } else { title.replace('\n', " ") }
}

/// Which parts go on which sheet of this `room`. A heading goes to the next sheet with what is
/// under it, and stands again over a group that goes on there.
fn sheets(parts: &[Part], heights: &[i32], room: i32) -> Vec<Vec<usize>> {
    let (mut all, mut left, mut head) = (vec![Vec::new()], room, None);
    for (n, part) in parts.iter().enumerate() {
        let is_head = matches!(part, Part::Head(_));
        let needs = heights[n] + if is_head { heights.get(n + 1).copied().unwrap_or(0) } else { 0 };
        if is_head {
            head = Some(n);
        }
        if needs > left && !all[all.len() - 1].is_empty() {
            all.push(Vec::new());
            left = room;
            if let (Some(head), false) = (head, is_head) {
                all.last_mut().expect("one was just added").push(head);
                left -= heights[head];
            }
        }
        all.last_mut().expect("there is always one").push(n);
        left -= heights[n];
    }
    all
}

impl App for Planner {
    fn draw(&mut self, canvas: &mut Canvas) {
        self.render(canvas);
    }

    /// The keyboard types when a finger comes down; everything else waits for it to leave the
    /// glass, which tells a tap from a swipe.
    fn touch(&mut self, canvas: &mut Canvas, at: (i32, i32)) {
        let keys = Self::keys_box(canvas);
        self.typing = matches!(self.page(), Page::Write(_)) && keys.contains(at);
        if !self.typing {
            return;
        }
        self.said.clear();
        match self.keyboard.touch(keys, at) {
            Some(Key::Enter) => self.act(Act::Save),
            Some(Key::Layout) => {}
            Some(key) => drop(self.field.key(key)),
            None => return,
        }
        self.render(canvas);
    }

    /// A real keyboard types what is being written, and turns the pages where nothing is; Esc
    /// lets a question be, or goes back.
    fn typed(&mut self, canvas: &mut Canvas, key: Key) {
        self.said.clear();
        match (key, self.page()) {
            (Key::Escape, _) if self.ask.is_some() => self.act(Act::Answer(0)),
            _ if self.ask.is_some() => return,
            (Key::Escape, _) => self.act(Act::Back),
            (Key::Enter, Page::Write(_)) => self.act(Act::Save),
            (Key::Enter, Page::Ink(_)) => self.act(Act::Save),
            (key, Page::Write(_)) => drop(self.field.key(key)),
            // Who types wants the keyboard.
            (Key::Char(_), Page::Ink(Text::Todo(_))) => {
                self.act(Act::Swap);
                self.field.key(key);
            }
            (Key::PageDown | Key::Right | Key::Down, _) => self.turn(true),
            (Key::PageUp | Key::Left | Key::Up, _) => self.turn(false),
            _ => return,
        }
        self.render(canvas);
    }

    fn release(&mut self, canvas: &mut Canvas, from: (i32, i32), to: (i32, i32), _held: Duration) {
        if std::mem::take(&mut self.typing) {
            return;
        }
        if matches!(self.page(), Page::Ink(_)) && self.penned.is_some_and(|at| at.elapsed() < HAND) {
            return;
        }
        self.said.clear();
        match ui::swipe(from, to) {
            Some(swipe @ (Swipe::Left | Swipe::Right)) if self.ask.is_none() => self.turn(swipe == Swipe::Left),
            Some(_) => return self.render(canvas),
            None => {
                if matches!(self.page(), Page::Write(_)) && self.ask.is_none() {
                    self.field.touch(Self::field_box(canvas), from);
                }
                if let Some(act) = self.hits.iter().find(|(place, _)| place.contains(from)).map(|(_, act)| act.clone()) {
                    self.act(act);
                }
            }
        }
        self.render(canvas);
    }

    /// Nowhere either while the pen is on a button: it may slide onto the paper from there.
    fn ink(&self) -> Option<(Rect, i32)> {
        // On the list of to-dos the pen also ticks and strikes out, and that is seen as ink too.
        if matches!(self.page(), Page::Todos | Page::Ink(Text::Todo(_))) && self.ask.is_none() {
            let marks = self.pen.is_none_or(|(from, _)| self.row(from).is_some());
            return self.paper.filter(|_| marks).map(|paper| (Rect::new(paper.x, self.rows.min(paper.y), paper.w, paper.y + paper.h - self.rows.min(paper.y)), NIB));
        }
        if let (Some(_), None, None) = (self.begins(), &self.ask, self.pen) {
            return self.paper.map(|paper| (paper, NIB));
        }
        (matches!(self.page(), Page::Ink(_)) && !self.pad.rubs && self.pen.is_none()).then(|| (self.sheet(self.image.size()), NIB))
    }

    /// The pen's tip writes on the paper, if there is any, and is one more finger elsewhere. A
    /// pen that hovers is nothing at all.
    fn pen(&mut self, canvas: &mut Canvas, event: Pen) {
        // Writing on the free paper under the to-dos begins a new one, with no button before it.
        if let (&Pen::Down { x, y, eraser: false }, Some(paper), Some(page), None) = (&event, self.paper, self.begins(), &self.ask) {
            if paper.contains((x as i32, y as i32)) && !self.hits.iter().any(|(place, _)| place.contains((x as i32, y as i32))) {
                // The list stays as it is under the pen; a day gets the bar of what is written.
                let day = matches!(page, Page::Ink(Text::Slot(_)));
                self.open(page);
                if day {
                    self.render(canvas);
                }
            }
        }
        self.stirred = Instant::now();
        let up = matches!(event, Pen::Up);
        let paper = self.sheet((canvas.width(), canvas.height()));
        let on = |x: f64, y: f64| (x as i32 - paper.x, y as i32 - paper.y);
        let went = match event {
            // Also a tall letter that begins over the paper's edge, but not a button.
            Pen::Down { x, y, eraser } if matches!(self.page(), Page::Ink(_)) && !self.hits.iter().any(|(place, _)| place.contains((x as i32, y as i32))) => {
                if !self.said.is_empty() {
                    self.said.clear();
                    self.render(canvas);
                }
                self.pad.begin(eraser || self.pad.rubs);
                self.pad.go(on(x, y))
            }
            Pen::Move { x, y } => self.pad.go(on(x, y)),
            _ => None,
        };
        if let Some(part) = went {
            self.pad.show(canvas, paper, part);
        }
        // The pen's own tap is not the hand's.
        self.penned = None;
        match (event, self.pen) {
            (Pen::Up, _) if self.pad.down => self.pad.down = false,
            _ if self.pad.down => {}
            (Pen::Down { x, y, .. }, _) => {
                let at = (x as i32, y as i32);
                self.pen = Some((at, at));
                self.touch(canvas, at);
            }
            (Pen::Move { x, y }, Some((from, last))) => {
                let to = (x as i32, y as i32);
                // What the driver draws on a to-do is in our picture too, or it would stay on
                // the screen when the to-do has gone from there.
                if self.row(from).is_some() {
                    canvas.ink(last, to, NIB, BLACK);
                }
                self.pen = Some((from, to));
            }
            (Pen::Up, Some((from, to))) => {
                self.pen = None;
                // What the pen draws on a to-do: a tick or a cross in its box, or a line through
                // it. It counts once the pen rests, so that a cross can have its second stroke.
                let (across, down) = ((to.0 - from.0).abs(), (to.1 - from.1).abs());
                match self.row(from).filter(|_| across.max(down) > 16) {
                    Some((boxed, act)) => {
                        let struck = across >= 250 && down < 90 && matches!(act, Act::Tick(_, true));
                        // Several can be marked in one go: they all go once the pen rests.
                        let mut marks = self.mark.take().map_or(Vec::new(), |(marks, _)| marks);
                        if (boxed || struck) && !marks.contains(&act) {
                            marks.push(act);
                        }
                        self.mark = Some((marks, Instant::now()));
                    }
                    None => self.release(canvas, from, to, Duration::ZERO),
                }
            }
            _ => {}
        }
        self.penned = Some(Instant::now());
        // The choice of the day comes beside what is written, and makes way for it.
        if let (true, Page::Ink(Text::Todo(_)), Some(paper)) = (up, self.page(), self.paper) {
            if self.beside(paper) != self.dues {
                self.render(canvas);
            }
        }
    }

    fn strip(&mut self, canvas: &mut Canvas, does: Does) {
        if matches!(does, Does::Next | Does::Previous) && self.ask.is_none() {
            self.turn(does == Does::Next);
            self.render(canvas);
        }
    }

    fn kept_changed(&mut self) {
        self.store.settings();
    }

    /// `notes` and `reader` put things here while the planner is open under them, and the day
    /// becomes the next one.
    fn wait(&self) -> Option<Duration> {
        Some(if self.fetching.is_some() || self.keeps() || self.mark.is_some() { Duration::from_millis(300) } else { Duration::from_secs(4) })
    }

    fn tick(&mut self, canvas: &mut Canvas) {
        // The pen rests: what it wrote is a to-do or an event now, with nothing to press.
        let rests = self.keeps() && !self.pad.down && self.pen.is_none() && self.ask.is_none() && self.stirred.elapsed() >= self.pause;
        if rests {
            self.save();
        }
        let marked = self.pen.is_none() && self.mark.as_ref().is_some_and(|(_, at)| at.elapsed() >= MARK);
        for act in self.mark.take_if(|_| marked).map_or(Vec::new(), |(marks, _)| marks) {
            self.act(act);
        }
        if rests | marked | self.hear() | self.heard() | self.look() {
            self.render(canvas);
        }
    }

    fn running(&self) -> bool {
        self.running
    }
}
