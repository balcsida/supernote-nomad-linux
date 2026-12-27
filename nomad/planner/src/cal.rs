// SPDX-License-Identifier: Apache-2.0
//! What a calendar file means: which events are on which days here, summer time, repetitions and
//! their exceptions included; and how one of our own events is read, changed and written.
//!
//! `calcard` reads and writes the files and counts out the rules. What it does with a whole
//! calendar at once is not used: it tells events apart by their version and not by their name,
//! and stops after a number of days counted from the first, not at the month that is looked at.
//!
//! shortcut: a change "to this and all that follow" (RANGE=THISANDFUTURE, which the large
//! calendars no longer write) counts for its one day.

use calcard::{
    common::{timezone::Tz, DateTimeResult, PartialDateTime},
    icalendar::{
        ICalendar, ICalendarComponent, ICalendarComponentType as Kind, ICalendarEntry, ICalendarFrequency as Often, ICalendarParameter, ICalendarPeriod, ICalendarProperty as Prop, ICalendarRecurrenceRule as Rule, ICalendarStatus as Status,
        ICalendarValue as Value, ICalendarValueType,
    },
    Entry, Parser,
};
use chrono::{DateTime, Datelike, Days, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, Offset, TimeDelta, TimeZone, Timelike, Utc};
use std::collections::HashMap;

/// The most days that are counted out of one rule.
const MOST: usize = 20_000;

/// The moment at which clocks in `zone` show `local`. Where they show it twice (summer time
/// ends) that is the first time. Where they never show it (summer time begins) it is counted
/// as if they had not been changed, so 02:30 becomes 03:30. The standard would have a repeating
/// event left out on such a day; a person would rather see it.
pub fn moment(zone: Tz, local: NaiveDateTime) -> DateTime<Utc> {
    match zone.from_local_datetime(&local) {
        LocalResult::Single(at) | LocalResult::Ambiguous(at, _) => at.to_utc(),
        LocalResult::None => {
            let before = (1..=25).find_map(|hours| zone.from_local_datetime(&(local - TimeDelta::hours(hours))).earliest());
            (local - TimeDelta::seconds(before.map_or(0, |at| at.offset().fix().local_minus_utc()) as i64)).and_utc()
        }
    }
}

/// What clocks in `zone` show at that moment.
pub fn clock(zone: Tz, at: DateTime<Utc>) -> NaiveDateTime {
    at.with_timezone(&zone).naive_local()
}

/// Every calendar in a file's text; none if there is nothing of the kind in it.
// shortcut: a file that is not UTF-8 is read with question marks for its accents.
pub fn read(file: &[u8]) -> Vec<ICalendar> {
    let text = String::from_utf8_lossy(file);
    let (mut parser, mut all) = (Parser::new(&text), Vec::new());
    loop {
        match parser.entry() {
            Entry::ICalendar(calendar) if calendar.components.first().is_some_and(|top| top.component_type == Kind::VCalendar) => all.push(calendar),
            Entry::Eof => break,
            _ => {}
        }
    }
    // One that breaks off in the middle is taken for damaged as a whole: the parser would not say.
    all.truncate(text.lines().filter(|line| line.trim().eq_ignore_ascii_case("END:VCALENDAR")).count());
    all
}

/// The text of a property, if it is there.
pub fn text(part: &ICalendarComponent, what: &Prop) -> Option<String> {
    let text = part.property(what)?.values.iter().filter_map(|value| value.as_text()).collect::<Vec<_>>().join(", ");
    Some(text).filter(|text| !text.trim().is_empty())
}

/// Puts `with` in place of every property of that name, or takes them away.
pub fn set(part: &mut ICalendarComponent, what: Prop, with: Option<ICalendarEntry>) {
    let at = part.entries.iter().position(|entry| entry.name == what).unwrap_or(part.entries.len());
    part.entries.retain(|entry| entry.name != what);
    part.entries.splice(at..at, with);
}

pub fn set_text(part: &mut ICalendarComponent, what: Prop, text: &str) {
    let with = Some(text.trim()).filter(|text| !text.is_empty()).map(|text| ICalendarEntry::new(what.clone()).with_value(text));
    set(part, what, with);
}

/// Says that something was changed just now, as programs that keep two copies alike want it.
pub fn touched(part: &mut ICalendarComponent, now: DateTime<Utc>) {
    let count = part.property(&Prop::Sequence).and_then(|entry| entry.values.first()?.as_integer()).unwrap_or(-1);
    let now = PartialDateTime::from_utc_timestamp(now.timestamp());
    set(part, Prop::Dtstamp, Some(ICalendarEntry::new(Prop::Dtstamp).with_value(now.clone())));
    set(part, Prop::LastModified, Some(ICalendarEntry::new(Prop::LastModified).with_value(now)));
    set(part, Prop::Sequence, Some(ICalendarEntry::new(Prop::Sequence).with_value(count.saturating_add(1))));
}

/// A file with one thing in it, named `uid`.
pub fn fresh(kind: Kind, uid: &str, now: DateTime<Utc>) -> ICalendar {
    let (mut top, mut part) = (ICalendarComponent::new(Kind::VCalendar), ICalendarComponent::new(kind));
    set_text(&mut top, Prop::Version, "2.0");
    set_text(&mut top, Prop::Prodid, "-//Nomad planner//EN");
    part.add_uid(uid);
    part.add_property(Prop::Created, PartialDateTime::from_utc_timestamp(now.timestamp()));
    touched(&mut part, now);
    top.component_ids = vec![1];
    ICalendar { components: vec![top, part] }
}

fn date_value(name: Prop, days: impl IntoIterator<Item = NaiveDate>) -> ICalendarEntry {
    let values = days.into_iter().map(|day| PartialDateTime { year: Some(day.year().clamp(0, 9999) as u16), month: Some(day.month() as u8), day: Some(day.day() as u8), ..Default::default() }.into());
    ICalendarEntry::new(name).with_param(ICalendarParameter::value(ICalendarValueType::Date)).with_values(values.collect())
}

/// A day (`day`), or a time in `zone`: under the zone's name, so that it stays at that hour
/// when summer time comes.
pub fn at(name: Prop, zone: Tz, day: bool, times: impl IntoIterator<Item = NaiveDateTime>) -> ICalendarEntry {
    if day {
        return date_value(name, times.into_iter().map(|time| time.date()));
    }
    if zone.is_utc() {
        return ICalendarEntry::new(name).with_values(times.into_iter().map(|time| PartialDateTime::from_utc_timestamp(time.and_utc().timestamp()).into()).collect());
    }
    let entry = ICalendarEntry::new(name).with_param_opt(zone.name().map(|zone| ICalendarParameter::tzid(zone.into_owned())));
    entry.with_values(times.into_iter().map(|time| PartialDateTime::from_naive_timestamp(time.and_utc().timestamp()).into()).collect())
}

/// A time as a file gives it: what the clock shows, in which zone, and whether it is a day
/// without a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Time {
    pub local: NaiveDateTime,
    pub zone: Tz,
    pub day: bool,
}

impl Time {
    pub fn moment(&self) -> DateTime<Utc> {
        // A day is a day everywhere: it is not moved from one zone to another.
        if self.day { self.local.and_utc() } else { moment(self.zone, self.local) }
    }

    /// What the clock here shows then.
    pub fn here(&self, zone: Tz) -> NaiveDateTime {
        if self.day { self.local } else { clock(zone, self.moment()) }
    }
}

/// The zones that a file names, and the one here for what names none.
struct Zones<'a> {
    known: calcard::icalendar::timezone::TzResolver<&'a str>,
    here: Tz,
}

impl<'a> Zones<'a> {
    fn of(calendar: &'a ICalendar, here: Tz) -> Self {
        Self { known: calendar.build_tz_resolver(), here }
    }

    fn time(&self, value: &PartialDateTime, name: Option<&str>) -> Option<Time> {
        let DateTimeResult { date_time, offset } = value.to_date_time()?;
        // Years that no calendar means, and that would take the counting beyond what it can hold.
        if !(1..=9000).contains(&date_time.year()) {
            return None;
        }
        let zone = match offset {
            Some(offset) if offset.local_minus_utc() == 0 => Tz::UTC,
            Some(offset) => Tz::Fixed(offset),
            None => name.and_then(|name| self.known.resolve(name)).filter(|zone| !zone.is_floating()).unwrap_or(self.here),
        };
        Some(Time { local: date_time, zone, day: value.hour.is_none() })
    }

    fn times(&self, entry: &ICalendarEntry) -> Vec<Time> {
        let start = |value: &Value| match value {
            Value::PartialDateTime(time) => self.time(time, entry.tz_id()),
            Value::Period(ICalendarPeriod::Range { start, .. } | ICalendarPeriod::Duration { start, .. }) => self.time(start, entry.tz_id()),
            _ => None,
        };
        entry.values.iter().filter_map(start).collect()
    }

    fn one(&self, part: &ICalendarComponent, what: Prop) -> Option<Time> {
        self.times(part.property(&what)?).first().copied()
    }
}

/// The first time that a property of `part` gives, as a clock in the zone `here` shows it.
pub fn time(calendar: &ICalendar, part: &ICalendarComponent, what: Prop, here: Tz) -> Option<Time> {
    Zones::of(calendar, here).one(part, what)
}

/// An event on a certain day.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// Which component of its file says what it is.
    pub part: usize,
    pub title: String,
    /// What the clock here shows when it begins and ends. An event of whole days (`day`) ends
    /// where the day after its last one begins.
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub day: bool,
    /// It is one of several, and the rule put it at this moment.
    pub nth: Option<DateTime<Utc>>,
}

impl Shown {
    /// Whether it is (also) on that day.
    pub fn on(&self, day: NaiveDate) -> bool {
        let (from, to) = (day.and_time(NaiveTime::MIN), (day + Days::new(1)).and_time(NaiveTime::MIN));
        self.start < to && (self.end > from || self.start >= from)
    }
}

/// The parts of `calendar` that are events, by the name they share: an event and the days on
/// which it is otherwise have the same.
fn events(calendar: &ICalendar) -> Vec<Vec<usize>> {
    let (mut all, mut known) = (Vec::<Vec<usize>>::new(), HashMap::new());
    for (n, part) in calendar.components.iter().enumerate().filter(|(_, part)| part.component_type == Kind::VEvent) {
        match part.uid() {
            Some(uid) => {
                let at = *known.entry(uid).or_insert(all.len());
                if at == all.len() {
                    all.push(Vec::new());
                }
                all[at].push(n);
            }
            None => all.push(vec![n]),
        }
    }
    all
}

/// How long an event lasts, and whether that is said in days.
fn length(zones: &Zones, part: &ICalendarComponent, start: Time) -> TimeDelta {
    let length = match (zones.one(part, Prop::Dtend), part.property(&Prop::Duration).and_then(|entry| entry.values.first())) {
        (Some(end), _) if end.day == start.day => end.moment() - start.moment(),
        (_, Some(Value::Duration(length))) => length.to_time_delta().unwrap_or_default(),
        _ => TimeDelta::zero(),
    };
    // A day lasts one, if nothing else is said.
    length.max(if start.day { TimeDelta::days(1) } else { TimeDelta::zero() }).min(TimeDelta::days(3660))
}

/// When a rule says that an event which first began at `start` begins, up to the day `to`.
/// What it gives before `from` may not be all, nor right.
fn repeated(rule: &Rule, mut start: Time, from: NaiveDateTime, to: NaiveDate) -> Vec<NaiveDateTime> {
    // One that does not count its days need not be counted from its first: it begins as many whole
    // steps later as there are before `from`.
    let step = match rule.freq {
        Often::Weekly => 7 * 86_400,
        Often::Daily => 86_400,
        Often::Hourly => 3600,
        Often::Minutely => 60,
        Often::Secondly => 1,
        _ => 0,
    } * rule.interval.unwrap_or(1).max(1) as i64;
    if step > 0 && rule.count.is_none() && start.local < from {
        start.local += TimeDelta::seconds((from - start.local).num_seconds() / step * step);
    }
    // Counted on the clock of the event's own zone, as if that never changed: an event at 9
    // stays at 9. The end of the rule is given as a moment, and is put on that clock too.
    let mut rule = rule.clone();
    let last = rule.until.as_ref().and_then(|until| Some((until.to_date_time()?, until.hour.is_some()))).map(|(until, time)| match until.offset {
        Some(offset) if !start.day => clock(start.zone, (until.date_time - TimeDelta::seconds(offset.local_minus_utc() as i64)).and_utc()),
        _ if time => until.date_time,
        _ => until.date_time + TimeDelta::seconds(86_399),
    });
    let stop = to.and_time(NaiveTime::MIN) + TimeDelta::days(1);
    rule.until = match (last, rule.count) {
        // A rule may not have both.
        (None, Some(_)) => None,
        (last, _) => Some(PartialDateTime::from_naive_timestamp(last.map_or(stop, |last| last.min(stop)).and_utc().timestamp())),
    };
    if rule.until.is_some() {
        rule.count = None;
    }
    let mut part = ICalendarComponent::new(Kind::VEvent);
    part.add_property(Prop::Dtstart, PartialDateTime::from_naive_timestamp(start.local.and_utc().timestamp()));
    part.add_property(Prop::Rrule, Value::RecurrenceRule(Box::new(rule)));
    let counted = ICalendar { components: vec![part] }.expand_dates(Tz::UTC, MOST);
    // A rule that says nothing that can be understood leaves the one day that is certain.
    if counted.events.is_empty() && !counted.errors.is_empty() {
        return vec![start.local];
    }
    counted.events.iter().map(|event| event.start.naive_utc()).collect()
}

/// What of `calendar` is on the days from `from` up to and without `to`, for clocks in `here`,
/// in no order.
pub fn between(calendar: &ICalendar, here: Tz, from: NaiveDate, to: NaiveDate) -> Vec<Shown> {
    let zones = Zones::of(calendar, here);
    let (first, end) = (from.and_time(NaiveTime::MIN), to.and_time(NaiveTime::MIN));
    let mut all = Vec::new();
    for parts in events(calendar) {
        let gone = |part: &ICalendarComponent| part.status() == Some(&Status::Cancelled);
        // The days that are otherwise than the rule says, by the moment the rule put them at.
        let part = |n: usize| &calendar.components[n];
        let changed: Vec<(usize, Time)> = parts.iter().filter_map(|&n| Some((n, zones.one(part(n), Prop::RecurrenceId)?))).collect();
        let mut put = |n: usize, start: Time, length: TimeDelta, nth: Option<DateTime<Utc>>| {
            let begins = start.here(here);
            let ends = if start.day { begins + length } else { clock(here, start.moment() + length) }.max(begins);
            if begins < end && (ends > first || begins >= first) && !gone(part(n)) {
                all.push(Shown { part: n, title: text(part(n), &Prop::Summary).unwrap_or_default(), start: begins, end: ends, day: start.day, nth });
            }
        };
        for &(n, was) in &changed {
            let start = zones.one(part(n), Prop::Dtstart).unwrap_or(was);
            put(n, start, length(&zones, part(n), start), Some(was.moment()));
        }
        for &n in parts.iter().filter(|&&n| !changed.iter().any(|&(other, _)| other == n)) {
            let Some(start) = zones.one(part(n), Prop::Dtstart).filter(|start| start.local < end + TimeDelta::days(2)) else { continue };
            let length = length(&zones, part(n), start);
            let rule = part(n).property(&Prop::Rrule).and_then(|entry| match entry.values.first() {
                Some(Value::RecurrenceRule(rule)) => Some(rule),
                _ => None,
            });
            let more: Vec<Time> = part(n).properties(&Prop::Rdate).flat_map(|entry| zones.times(entry)).collect();
            if rule.is_none() && more.is_empty() {
                put(n, start, length, None);
                continue;
            }
            let without: Vec<Time> = part(n).properties(&Prop::Exdate).flat_map(|entry| zones.times(entry)).chain(changed.iter().map(|&(_, was)| was)).collect();
            let mut times: Vec<Time> = rule.map_or(vec![start.local], |rule| repeated(rule, start, first - length - TimeDelta::days(2), to)).into_iter().map(|local| Time { local, ..start }).chain(more).collect();
            times.sort_by_key(Time::moment);
            times.dedup_by_key(|time| time.moment());
            // A whole day that is left out leaves out what is at any time of it.
            for time in times.into_iter().filter(|time| !without.iter().any(|gone| if gone.day { gone.local.date() == time.local.date() } else { gone.moment() == time.moment() })) {
                put(n, time, length, Some(time.moment()));
            }
        }
    }
    all
}

/// How often an event of ours comes back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Repeat {
    Never,
    Daily,
    Weekly,
    Fortnight,
    Monthly,
    Yearly,
    /// By a rule that was made elsewhere and cannot be chosen here; it is kept.
    Other,
}

pub const REPEATS: [(Repeat, &str); 6] = [
    (Repeat::Never, "Never"),
    (Repeat::Daily, "Every day"),
    (Repeat::Weekly, "Every week"),
    (Repeat::Fortnight, "Every two weeks"),
    (Repeat::Monthly, "Every month"),
    (Repeat::Yearly, "Every year"),
];

impl Repeat {
    pub fn word(self) -> &'static str {
        REPEATS.iter().find(|(repeat, _)| *repeat == self).map_or("Set elsewhere", |(_, word)| word)
    }

    /// What `rule` is for an event that begins on `day`.
    fn of(rule: &Rule, day: NaiveDate) -> Self {
        let Rule { byday, bymonthday, bymonth, .. } = rule;
        // "Every week on Friday" is every week, if it begins on a Friday; so with days and months.
        let same_day = byday.is_empty() || matches!(&byday[..], [only] if only.ordwk.is_none() && chrono::Weekday::from(only.weekday) == day.weekday());
        let same_date = bymonthday.is_empty() || matches!(&bymonthday[..], [only] if *only as u32 == day.day());
        let same_month = bymonth.is_empty() || matches!(&bymonth[..], [only] if only.month() as u32 == day.month());
        let bare = rule.bysecond.is_empty() && rule.byminute.is_empty() && rule.byhour.is_empty() && rule.byyearday.is_empty() && rule.byweekno.is_empty() && rule.bysetpos.is_empty();
        match (rule.freq, rule.interval.unwrap_or(1)) {
            _ if !bare => Repeat::Other,
            (Often::Daily, 1) if byday.is_empty() && bymonthday.is_empty() && bymonth.is_empty() => Repeat::Daily,
            (Often::Weekly, 1) if same_day && bymonthday.is_empty() && bymonth.is_empty() => Repeat::Weekly,
            (Often::Weekly, 2) if same_day && bymonthday.is_empty() && bymonth.is_empty() => Repeat::Fortnight,
            (Often::Monthly, 1) if byday.is_empty() && same_date && bymonth.is_empty() => Repeat::Monthly,
            (Often::Yearly, 1) if byday.is_empty() && same_date && same_month => Repeat::Yearly,
            _ => Repeat::Other,
        }
    }
}

/// An event of our own as it is shown to be changed: the whole of a repeating one, from its
/// first day.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub title: String,
    pub place: String,
    pub day: bool,
    /// On the clock here. An event of whole days ends on this day, not before it.
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub repeat: Repeat,
    /// The last day it may come back on; and how many times, if a rule from elsewhere says that.
    pub until: Option<NaiveDate>,
    pub count: Option<u32>,
}

/// The component that is the event itself, not one of its changed days.
fn main(calendar: &ICalendar) -> Option<usize> {
    let mut parts = calendar.components.iter().enumerate().filter(|(_, part)| part.component_type == Kind::VEvent);
    parts.clone().find(|(_, part)| !part.has_property(&Prop::RecurrenceId)).or_else(|| parts.next()).map(|(n, _)| n)
}

fn rule(part: &ICalendarComponent) -> Option<&Rule> {
    match part.property(&Prop::Rrule)?.values.first()? {
        Value::RecurrenceRule(rule) => Some(rule),
        _ => None,
    }
}

impl Form {
    pub fn of(calendar: &ICalendar, here: Tz) -> Option<Self> {
        let (zones, part) = (Zones::of(calendar, here), &calendar.components[main(calendar)?]);
        let start = zones.one(part, Prop::Dtstart)?;
        let (begins, length) = (start.here(here), length(&zones, part, start));
        let end = if start.day { begins + length - TimeDelta::days(1) } else { clock(here, start.moment() + length) };
        let rule = rule(part);
        let until = rule.and_then(|rule| rule.until.as_ref()).and_then(|until| zones.time(until, None)).map(|until| until.here(here).date());
        Some(Self {
            title: text(part, &Prop::Summary).unwrap_or_default(),
            place: text(part, &Prop::Location).unwrap_or_default(),
            day: start.day,
            start: begins,
            end,
            repeat: rule.map_or(Repeat::Never, |rule| Repeat::of(rule, start.local.date())),
            until,
            count: rule.and_then(|rule| rule.count),
        })
    }

    /// Writes what differs from `calendar` into it. The days that were taken out of a series or
    /// changed go along when the series is moved, and are forgotten when it gets another rule.
    pub fn put(&self, calendar: &mut ICalendar, here: Tz, now: DateTime<Utc>) {
        let Some(n) = main(calendar) else { return };
        let old = Self::of(calendar, here);
        let part = &mut calendar.components[n];
        set_text(part, Prop::Summary, &self.title);
        set_text(part, Prop::Location, &self.place);
        touched(part, now);
        let when = |form: &Self| (form.day, form.start, form.end, form.repeat, form.until, form.count);
        if old.as_ref().is_some_and(|old| when(old) == when(self)) {
            return;
        }
        let (same, ends, shift) = old.map_or((false, false, TimeDelta::zero()), |old| (old.repeat == self.repeat, (old.until, old.count) == (self.until, self.count), self.start - old.start));
        if self.repeat != Repeat::Other || !ends {
            let (freq, interval) = match self.repeat {
                Repeat::Daily => (Often::Daily, None),
                Repeat::Weekly => (Often::Weekly, None),
                Repeat::Fortnight => (Often::Weekly, Some(2)),
                Repeat::Monthly => (Often::Monthly, None),
                _ => (Often::Yearly, None),
            };
            // The last moment of the last day here, as the standard wants it: in UTC, or a day.
            let until = self.until.map(|day| match self.day {
                true => PartialDateTime { year: Some(day.year() as u16), month: Some(day.month() as u8), day: Some(day.day() as u8), ..Default::default() },
                false => PartialDateTime::from_utc_timestamp(moment(here, day.and_time(NaiveTime::MIN) + TimeDelta::seconds(86_399)).timestamp()),
            });
            let mut new = match rule(part) {
                Some(rule) if self.repeat == Repeat::Other => rule.clone(),
                _ => Rule { freq, interval, ..Rule::default() },
            };
            (new.until, new.count) = (until, self.count.filter(|_| self.until.is_none()));
            set(part, Prop::Rrule, (self.repeat != Repeat::Never).then(|| ICalendarEntry::new(Prop::Rrule).with_value(Value::RecurrenceRule(Box::new(new)))));
        }
        let end = self.end + if self.day { TimeDelta::days(1) } else { TimeDelta::zero() };
        set(part, Prop::Dtstart, Some(at(Prop::Dtstart, here, self.day, [self.start])));
        set(part, Prop::Duration, None);
        set(part, Prop::Dtend, Some(at(Prop::Dtend, here, self.day, [end])));
        let moved: Vec<Vec<(Prop, NaiveDateTime)>> = {
            let zones = Zones::of(calendar, here);
            let of = |part: &ICalendarComponent| {
                let listed = part.entries.iter().filter(|entry| matches!(entry.name, Prop::Exdate | Prop::Rdate | Prop::RecurrenceId));
                listed.flat_map(|entry| zones.times(entry).into_iter().map(|time| (entry.name.clone(), time.here(here) + shift))).collect()
            };
            calendar.components.iter().map(of).collect()
        };
        let changed: Vec<u32> = (0..calendar.components.len() as u32).filter(|&n| calendar.components[n as usize].has_property(&Prop::RecurrenceId)).collect();
        for (part, moved) in calendar.components.iter_mut().zip(moved) {
            for name in [Prop::Exdate, Prop::Rdate, Prop::RecurrenceId] {
                let times: Vec<_> = moved.iter().filter(|(of, _)| *of == name).map(|(_, time)| *time).collect();
                if !times.is_empty() {
                    set(part, name.clone(), same.then(|| at(name, here, self.day, times)));
                }
            }
        }
        if !same {
            calendar.remove_component_ids(&changed);
        }
        calendar.add_missing_timezones();
    }
}

/// Takes the day that the rule put at `nth` out of a series.
pub fn without(calendar: &mut ICalendar, here: Tz, nth: DateTime<Utc>, now: DateTime<Utc>) {
    let Some(n) = main(calendar) else { return };
    let zones = Zones::of(calendar, here);
    let Some(start) = zones.one(&calendar.components[n], Prop::Dtstart) else { return };
    let changed: Vec<u32> = (0..calendar.components.len() as u32).filter(|&n| zones.one(&calendar.components[n as usize], Prop::RecurrenceId).is_some_and(|was| was.moment() == nth)).collect();
    drop(zones);
    let mut gone = at(Prop::Exdate, if start.day { Tz::UTC } else { start.zone }, start.day, [clock(if start.day { Tz::UTC } else { start.zone }, nth)]);
    let part = &mut calendar.components[n];
    // Under the name that the file itself has for the zone.
    if let Some(name) = part.property(&Prop::Dtstart).and_then(|entry| entry.tz_id()).map(String::from) {
        gone.params = vec![ICalendarParameter::tzid(name)];
    }
    part.entries.push(gone);
    touched(part, now);
    calendar.remove_component_ids(&changed);
}

/// "09:00", for a choice of times.
pub fn hour(time: NaiveDateTime) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}
