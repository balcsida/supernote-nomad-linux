// SPDX-License-Identifier: Apache-2.0
//! The planner, proven on calendars, lists and excerpts made up here. Screens are touched
//! where they are drawn.
//!
//! For a look at the screens: `PLANNER_SHOTS=/some/folder cargo test --release screens`, then
//! `ffmpeg -i NAME.ppm NAME.png`.

use super::*;
use cal::{between, Form, Repeat};
use calcard::{common::timezone::Tz, icalendar::ICalendar};
use chrono::{Datelike, Months, NaiveDate, NaiveDateTime, TimeDelta, Utc};
use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    cell::RefCell,
    str::FromStr,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use ui::{App, Image, Key, Keyboard, Pen, Rect, BLACK, WHITE};
use store::{Store, What, GENERAL};

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn time(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
}

fn zone(name: &str) -> Tz {
    Tz::from_str(name).unwrap()
}

/// A calendar file with these lines in it.
fn file(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Made up//EN\r\n{}END:VCALENDAR\r\n", lines.trim().lines().map(|line| format!("{}\r\n", line.trim())).collect::<String>())
}

fn calendar(lines: &str) -> ICalendar {
    let all = cal::read(file(lines).as_bytes());
    assert_eq!(all.len(), 1, "{lines}");
    all.into_iter().next().unwrap()
}

/// What of an event is on those days: "TITLE BEGIN END", in order.
fn on(calendar: &ICalendar, here: &str, from: &str, to: &str) -> Vec<String> {
    let mut all = between(calendar, zone(here), day(from), day(to));
    all.sort_by_key(|event| event.start);
    all.iter().map(|event| format!("{} {} {}", event.title, event.start.format("%m-%d %H:%M"), event.end.format("%m-%d %H:%M"))).collect()
}

/// A folder for a test's planner, gone when the test is.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let folder = std::env::temp_dir().join(format!("planner-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("state")).unwrap();
        fs::create_dir_all(folder.join("files/Note")).unwrap();
        fs::write(folder.join("state/settings.txt"), "timezone=Europe/Budapest\n").unwrap();
        // The calendar by the month, as most of the tests look at it.
        fs::create_dir_all(folder.join("state/planner")).unwrap();
        fs::write(folder.join("state/planner/view.txt"), "0").unwrap();
        Self(folder)
    }

    fn store(&self) -> Store {
        Store::open(&self.0.join("state"), &self.0.join("files"))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_repeating_event_keeps_its_hour_when_summer_time_comes_and_goes() {
    let weekly = calendar("BEGIN:VEVENT\nUID:a\nSUMMARY:Choir\nDTSTART;TZID=Europe/Budapest:20260316T180000\nDTEND;TZID=Europe/Budapest:20260316T193000\nRRULE:FREQ=WEEKLY\nEND:VEVENT");
    // Summer time began on 29 March 2026 and ended on 25 October.
    assert_eq!(on(&weekly, "Europe/Budapest", "2026-03-20", "2026-04-07"), ["Choir 03-23 18:00 03-23 19:30", "Choir 03-30 18:00 03-30 19:30", "Choir 04-06 18:00 04-06 19:30"]);
    assert_eq!(on(&weekly, "Europe/Budapest", "2026-10-19", "2026-10-27"), ["Choir 10-19 18:00 10-19 19:30", "Choir 10-26 18:00 10-26 19:30"]);
    // Seen from New York, whose summer time began three weeks earlier, it moves by an hour and back.
    assert_eq!(on(&weekly, "America/New_York", "2026-03-16", "2026-04-01"), ["Choir 03-16 13:00 03-16 14:30", "Choir 03-23 13:00 03-23 14:30", "Choir 03-30 12:00 03-30 13:30"]);
    // One that is given in UTC stays there and moves on the clock here.
    let utc = calendar("BEGIN:VEVENT\nUID:b\nSUMMARY:Call\nDTSTART:20260323T080000Z\nDURATION:PT45M\nRRULE:FREQ=WEEKLY;COUNT=2\nEND:VEVENT");
    assert_eq!(on(&utc, "Europe/Budapest", "2026-01-01", "2027-01-01"), ["Call 03-23 09:00 03-23 09:45", "Call 03-30 10:00 03-30 10:45"]);
    // Without a zone it is at that hour wherever one is.
    let floating = calendar("BEGIN:VEVENT\nUID:c\nSUMMARY:Pills\nDTSTART:20260328T080000\nRRULE:FREQ=DAILY;COUNT=3\nEND:VEVENT");
    for here in ["Europe/Budapest", "America/New_York", "Asia/Tokyo"] {
        assert_eq!(on(&floating, here, "2026-03-28", "2026-03-31"), ["Pills 03-28 08:00 03-28 08:00", "Pills 03-29 08:00 03-29 08:00", "Pills 03-30 08:00 03-30 08:00"]);
    }
}

#[test]
fn hours_that_are_there_twice_or_never() {
    let night = calendar("BEGIN:VEVENT\nUID:a\nSUMMARY:Watch\nDTSTART;TZID=Europe/Budapest:20260327T023000\nDTEND;TZID=Europe/Budapest:20260327T024500\nRRULE:FREQ=DAILY\nEND:VEVENT");
    // On 29 March there is no 02:30: it is shown an hour later, and not left out.
    assert_eq!(on(&night, "Europe/Budapest", "2026-03-28", "2026-03-31"), ["Watch 03-28 02:30 03-28 02:45", "Watch 03-29 03:30 03-29 03:45", "Watch 03-30 02:30 03-30 02:45"]);
    // On 25 October there are two: once, at the first.
    assert_eq!(on(&night, "UTC", "2026-10-24", "2026-10-27"), ["Watch 10-24 00:30 10-24 00:45", "Watch 10-25 00:30 10-25 00:45", "Watch 10-26 01:30 10-26 01:45"]);
    // A night shift lasts as long as it does.
    let shift = calendar("BEGIN:VEVENT\nUID:b\nSUMMARY:Shift\nDTSTART;TZID=Europe/Budapest:20260327T220000\nDTEND;TZID=Europe/Budapest:20260328T060000\nRRULE:FREQ=DAILY;COUNT=2\nEND:VEVENT");
    assert_eq!(on(&shift, "Europe/Budapest", "2026-03-29", "2026-03-30"), ["Shift 03-28 22:00 03-29 07:00"]);
    // A whole day that a zone never had (Samoa went over the date line on 30 December 2011).
    assert_eq!(cal::moment(zone("Pacific/Apia"), time("2011-12-30 12:00")), time("2011-12-30 22:00").and_utc());
}

#[test]
fn exceptions_of_a_series() {
    // As large calendars write it: the changed day has another SEQUENCE, a second event the same hour.
    let series = calendar(
        "BEGIN:VEVENT\nUID:a\nSUMMARY:Class\nSEQUENCE:0\nDTSTART;TZID=Europe/Budapest:20260323T090000\nDTEND;TZID=Europe/Budapest:20260323T100000\nRRULE:FREQ=WEEKLY;BYDAY=MO\nEXDATE;TZID=Europe/Budapest:20260406T090000\nEND:VEVENT
        BEGIN:VEVENT\nUID:a\nSUMMARY:Class, in the garden\nSEQUENCE:3\nRECURRENCE-ID;TZID=Europe/Budapest:20260413T090000\nDTSTART;TZID=Europe/Budapest:20260415T110000\nDTEND;TZID=Europe/Budapest:20260415T120000\nEND:VEVENT
        BEGIN:VEVENT\nUID:a\nSUMMARY:Class\nSTATUS:CANCELLED\nRECURRENCE-ID:20260420T070000Z\nDTSTART;TZID=Europe/Budapest:20260420T090000\nEND:VEVENT
        BEGIN:VEVENT\nUID:b\nSUMMARY:Bins\nSEQUENCE:3\nDTSTART;TZID=Europe/Budapest:20260413T090000\nDTEND;TZID=Europe/Budapest:20260413T090500\nRRULE:FREQ=MONTHLY\nEND:VEVENT",
    );
    assert_eq!(
        on(&series, "Europe/Budapest", "2026-03-30", "2026-05-01"),
        ["Class 03-30 09:00 03-30 10:00", "Bins 04-13 09:00 04-13 09:05", "Class, in the garden 04-15 11:00 04-15 12:00", "Class 04-27 09:00 04-27 10:00"]
    );
    // A day that was moved out of its month is in the month it was moved to, and only there.
    let moved = calendar("BEGIN:VEVENT\nUID:a\nSUMMARY:Rent\nDTSTART;VALUE=DATE:20260131\nRRULE:FREQ=MONTHLY;BYMONTHDAY=-1\nEND:VEVENT\nBEGIN:VEVENT\nUID:a\nSUMMARY:Rent\nRECURRENCE-ID;VALUE=DATE:20260331\nDTSTART;VALUE=DATE:20260402\nEND:VEVENT");
    assert_eq!(on(&moved, "Europe/Budapest", "2026-03-01", "2026-04-01"), [""; 0]);
    assert_eq!(on(&moved, "Europe/Budapest", "2026-04-01", "2026-05-01"), ["Rent 04-02 00:00 04-03 00:00", "Rent 04-30 00:00 05-01 00:00"]);
    // Days added to a series, and a day left out of one with hours.
    let more = calendar("BEGIN:VEVENT\nUID:a\nSUMMARY:Swim\nDTSTART:20260601T070000\nRDATE:20260603T070000,20260610T080000\nEXDATE;VALUE=DATE:20260603\nEND:VEVENT");
    assert_eq!(on(&more, "Europe/Budapest", "2026-06-01", "2026-07-01"), ["Swim 06-01 07:00 06-01 07:00", "Swim 06-10 08:00 06-10 08:00"]);
}

#[test]
fn the_end_of_a_series_is_a_moment_in_its_own_zone() {
    // The end is given in UTC, as the standard has it: 31 March to its last second in Budapest.
    let late = calendar("BEGIN:VEVENT\nUID:a\nSUMMARY:Late\nDTSTART;TZID=Europe/Budapest:20260329T233000\nRRULE:FREQ=DAILY;UNTIL=20260331T215959Z\nEND:VEVENT");
    assert_eq!(on(&late, "Europe/Budapest", "2026-03-01", "2026-05-01").len(), 3);
    let form = Form::of(&late, zone("Europe/Budapest")).unwrap();
    assert_eq!((form.repeat, form.until), (Repeat::Daily, Some(day("2026-03-31"))));
    // Given as a day: that day still counts, for an event with an hour too.
    for start in ["DTSTART;VALUE=DATE:20260329", "DTSTART:20260329T200000"] {
        let days = calendar(&format!("BEGIN:VEVENT\nUID:a\nSUMMARY:Days\n{start}\nRRULE:FREQ=DAILY;UNTIL=20260331\nEND:VEVENT"));
        assert_eq!(on(&days, "Europe/Budapest", "2026-03-01", "2026-05-01").len(), 3, "{start}");
    }
    // Years on, a daily event without an end is still there, and one with 400 days is not.
    let forever = calendar("BEGIN:VEVENT\nUID:a\nSUMMARY:Walk\nDTSTART;TZID=Europe/Budapest:19990101T063000\nRRULE:FREQ=DAILY\nEND:VEVENT\nBEGIN:VEVENT\nUID:b\nSUMMARY:Diary\nDTSTART;VALUE=DATE:19990101\nRRULE:FREQ=DAILY;COUNT=400\nEND:VEVENT");
    assert_eq!(on(&forever, "Europe/Budapest", "2026-12-26", "2026-12-28"), ["Walk 12-26 06:30 12-26 06:30", "Walk 12-27 06:30 12-27 06:30"]);
    assert_eq!(on(&forever, "Europe/Budapest", "2000-02-04", "2000-02-06"), ["Diary 02-04 00:00 02-05 00:00", "Walk 02-04 06:30 02-04 06:30", "Walk 02-05 06:30 02-05 06:30"]);
    // Every other week keeps to its own weeks however long ago it began, a day that is not in the
    // rule is not made up on the way, and a long event that began before the month is in it.
    let old = calendar("BEGIN:VEVENT\nUID:a\nSUMMARY:Old\nDTSTART:19700101T080000\nRRULE:FREQ=DAILY\nEND:VEVENT\nBEGIN:VEVENT\nUID:b\nSUMMARY:Bins\nDTSTART:19991230T070000\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,FR\nEND:VEVENT\nBEGIN:VEVENT\nUID:c\nSUMMARY:Fast\nDTSTART;VALUE=DATE:20000101\nDTEND;VALUE=DATE:20000108\nRRULE:FREQ=DAILY;INTERVAL=20\nEND:VEVENT");
    let slow = |from: NaiveDate, to: NaiveDate, first: NaiveDate, step: i64, long: i64| (0..).map(|n| first + TimeDelta::days(n * step)).take_while(|&day| day < to).filter(|&day| day + TimeDelta::days(long) > from).collect::<Vec<_>>();
    for from in ["2026-12-01", "2026-12-06", "2027-01-01", "2027-03-01"].map(day) {
        let to = from + TimeDelta::days(31);
        let of = |title: &str| {
            let mut days: Vec<NaiveDate> = between(&old, zone("Europe/Budapest"), from, to).iter().filter(|event| event.title == title).map(|event| event.start.date()).collect();
            days.sort();
            days
        };
        assert_eq!(of("Old"), slow(from, to, day("1970-01-01"), 1, 1));
        // The weeks from Monday 27 December 1999 on: Tuesday the 28th is before the first day, Friday the 31st is not.
        let mut bins = [slow(from, to, day("1999-12-28"), 14, 1), slow(from, to, day("1999-12-31"), 14, 1)].concat();
        bins.sort();
        assert_eq!(of("Bins"), bins);
        assert_eq!(of("Fast"), slow(from, to, day("2000-01-01"), 20, 7));
    }
    // The 29th of February comes every four years, the 31st not in every month.
    let leap = calendar("BEGIN:VEVENT\nUID:a\nSUMMARY:Leap\nDTSTART;VALUE=DATE:20240229\nRRULE:FREQ=YEARLY\nEND:VEVENT\nBEGIN:VEVENT\nUID:b\nSUMMARY:Count\nDTSTART;VALUE=DATE:20240131\nRRULE:FREQ=MONTHLY\nEND:VEVENT");
    assert_eq!(on(&leap, "UTC", "2027-02-01", "2027-04-01"), ["Count 03-31 00:00 04-01 00:00"]);
    assert_eq!(on(&leap, "UTC", "2028-02-01", "2028-03-01"), ["Leap 02-29 00:00 03-01 00:00"]);
}

#[test]
fn zones_by_their_other_names() {
    let of = |name: &str, zones: &str| on(&calendar(&format!("{zones}\nBEGIN:VEVENT\nUID:a\nSUMMARY:Tea\nDTSTART;TZID={name}:20260706T160000\nDTEND;TZID={name}:20260706T163000\nEND:VEVENT")), "Europe/Budapest", "2026-07-06", "2026-07-07");
    assert_eq!(of("America/New_York", ""), ["Tea 07-06 22:00 07-06 22:30"]);
    // As Windows calls it, and by a name of the file's own that it explains.
    assert_eq!(of("Eastern Standard Time", ""), ["Tea 07-06 22:00 07-06 22:30"]);
    assert_eq!(of("Our office", "BEGIN:VTIMEZONE\nTZID:Our office\nX-LIC-LOCATION:Europe/London\nBEGIN:STANDARD\nDTSTART:19701025T020000\nTZOFFSETFROM:+0100\nTZOFFSETTO:+0000\nEND:STANDARD\nEND:VTIMEZONE"), ["Tea 07-06 17:00 07-06 17:30"]);
}

#[test]
fn days_on_which_an_event_is() {
    let shown = |start: &str, end: &str, whole| cal::Shown { part: 1, title: String::new(), start: time(start), end: time(end), day: whole, nth: None };
    let on = |event: &cal::Shown| ["2026-05-01", "2026-05-02", "2026-05-03"].map(|one| event.on(day(one)));
    assert_eq!(on(&shown("2026-05-01 22:00", "2026-05-02 00:00", false)), [true, false, false]);
    assert_eq!(on(&shown("2026-05-01 22:00", "2026-05-02 00:30", false)), [true, true, false]);
    assert_eq!(on(&shown("2026-05-02 00:00", "2026-05-02 00:00", false)), [false, true, false]);
    assert_eq!(on(&shown("2026-05-01 00:00", "2026-05-03 00:00", true)), [true, true, false]);
}

/// A form for an event with an hour.
fn form(title: &str, start: &str, minutes: i64, repeat: Repeat) -> Form {
    Form { title: title.into(), place: String::new(), day: false, start: time(start), end: time(start) + TimeDelta::minutes(minutes), repeat, until: None, count: None }
}

#[test]
fn an_event_of_our_own_is_written_read_and_changed() {
    let folder = Folder::new();
    let mut store = folder.store();
    let mut lesson = form("Piano, with Ő; and \\ more", "2026-03-23 17:00", 45, Repeat::Weekly);
    lesson.place = "Room 4\nupstairs".into();
    let at = store.add_event(&lesson).unwrap();
    assert_eq!(store.event(&at).unwrap(), lesson);
    let text = fs::read_to_string(&at).unwrap();
    // Under its zone's name, with the zone explained: other programs understand it.
    assert!(text.contains("DTSTART;TZID=Europe/Budapest:20260323T170000") && text.contains("BEGIN:VTIMEZONE") && text.contains("RRULE:FREQ=WEEKLY") && text.contains("UID:"), "{text}");
    let titles = |store: &mut Store, from: &str, to: &str| {
        store.forget();
        store.read_events();
        store.events(day(from), day(to)).iter().map(|event| event.shown.start.format("%m-%d %H:%M").to_string()).collect::<Vec<_>>()
    };
    assert_eq!(titles(&mut store, "2026-03-23", "2026-04-14"), ["03-23 17:00", "03-30 17:00", "04-06 17:00", "04-13 17:00"]);
    // One day out, then the series half an hour later: the day stays out.
    let nth = store.events(day("2026-04-06"), day("2026-04-07"))[0].shown.nth.unwrap();
    store.skip_day(&at, nth).unwrap();
    assert_eq!(titles(&mut store, "2026-03-23", "2026-04-14"), ["03-23 17:00", "03-30 17:00", "04-13 17:00"]);
    (lesson.start, lesson.end) = (time("2026-03-23 17:30"), time("2026-03-23 18:15"));
    store.change_event(&at, &lesson).unwrap();
    assert_eq!(titles(&mut store, "2026-03-23", "2026-04-14"), ["03-23 17:30", "03-30 17:30", "04-13 17:30"]);
    // Up to a day, which counts; then as whole days, for good.
    lesson.until = Some(day("2026-04-13"));
    store.change_event(&at, &lesson).unwrap();
    assert_eq!(store.event(&at).unwrap(), lesson);
    assert_eq!(titles(&mut store, "2026-04-07", "2026-06-01"), ["04-13 17:30"]);
    (lesson.day, lesson.start, lesson.end) = (true, time("2026-03-23 00:00"), time("2026-03-24 00:00"));
    store.change_event(&at, &lesson).unwrap();
    assert_eq!(store.event(&at).unwrap(), lesson);
    assert_eq!(titles(&mut store, "2026-04-07", "2026-06-01"), ["04-13 00:00"]);
    (lesson.repeat, lesson.until) = (Repeat::Never, None);
    store.change_event(&at, &lesson).unwrap();
    assert_eq!(titles(&mut store, "2026-01-01", "2027-01-01"), ["03-23 00:00"]);
    // Only another title: every other line stays as it was, but for the dates of the change.
    let before = fs::read_to_string(&at).unwrap();
    lesson.title = "Piano".into();
    store.change_event(&at, &lesson).unwrap();
    let lines = |text: &str| text.lines().filter(|line| !["SUMMARY", "DTSTAMP", "LAST-MOD", "SEQUENCE"].iter().any(|name| line.starts_with(name))).map(String::from).collect::<Vec<_>>();
    assert_eq!(lines(&before), lines(&fs::read_to_string(&at).unwrap()));
    // Nobody else may read it, and nothing else is left lying there.
    use std::os::unix::fs::PermissionsExt;
    assert_eq!((fs::metadata(&at).unwrap().permissions().mode() & 0o777, fs::read_dir(at.parent().unwrap()).unwrap().count()), (0o600, 1));
}

#[test]
fn a_series_in_every_zone_that_settings_offer() {
    // The names in Settings' list are known here, whatever they are.
    let list = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../settings/src/zones.rs")).unwrap_or_default();
    let names: Vec<&str> = list.lines().filter_map(|line| line.trim().strip_prefix("(\"")?.split('"').next()).filter(|name| name.contains('/')).collect();
    for name in names.iter().copied().chain(["UTC", "Europe/Budapest", "Australia/Lord_Howe", "Asia/Kathmandu"]) {
        let here = Tz::from_str(name).unwrap_or_else(|_| panic!("{name}"));
        let mut calendar = cal::fresh(calcard::icalendar::ICalendarComponentType::VEvent, "x", Utc::now());
        let daily = form("Bell", "2026-01-01 12:00", 5, Repeat::Daily);
        daily.put(&mut calendar, here, Utc::now());
        let again = cal::read(calendar.to_string().as_bytes()).remove(0);
        assert_eq!(Form::of(&again, here).unwrap(), daily, "{name}");
        let all = between(&again, here, day("2026-01-01"), day("2027-01-01"));
        assert!(all.len() == 365 && all.iter().all(|event| cal::hour(event.start) == "12:00" && event.end - event.start == TimeDelta::minutes(5)), "{name}");
    }
}

#[test]
fn a_rule_from_elsewhere_is_kept() {
    let here = zone("Europe/Budapest");
    let mut second = calendar("BEGIN:VEVENT\nUID:a\nSUMMARY:Board\nDTSTART;TZID=Europe/Budapest:20260113T100000\nDTEND;TZID=Europe/Budapest:20260113T110000\nRRULE:FREQ=MONTHLY;BYDAY=2TU;COUNT=5\nX-ELSEWHERE:kept\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT10M\nEND:VALARM\nEND:VEVENT");
    let mut form = Form::of(&second, here).unwrap();
    assert_eq!((form.repeat, form.count, form.until), (Repeat::Other, Some(5), None));
    form.title = "Board meeting".into();
    (form.start, form.end) = (time("2026-01-13 11:00"), time("2026-01-13 12:00"));
    form.put(&mut second, here, Utc::now());
    let text = second.to_string();
    assert!(text.contains("BYDAY=2TU") && text.contains("COUNT=5") && text.contains("X-ELSEWHERE:kept") && text.contains("TRIGGER"), "{text}");
    assert_eq!(on(&second, "Europe/Budapest", "2026-02-01", "2026-04-01"), ["Board meeting 02-10 11:00 02-10 12:00", "Board meeting 03-10 11:00 03-10 12:00"]);
    // "Every week on Friday" from a Friday is every week; on two days it is something else.
    for (rule, start, repeat) in [("WEEKLY;BYDAY=FR", "20260102", Repeat::Weekly), ("WEEKLY;BYDAY=FR", "20260103", Repeat::Other), ("WEEKLY;INTERVAL=2;WKST=MO", "20260102", Repeat::Fortnight), ("WEEKLY;BYDAY=MO,FR", "20260102", Repeat::Other), ("YEARLY;BYMONTH=1;BYMONTHDAY=2", "20260102", Repeat::Yearly), ("DAILY;INTERVAL=3", "20260102", Repeat::Other)] {
        let one = calendar(&format!("BEGIN:VEVENT\nUID:a\nDTSTART;VALUE=DATE:{start}\nRRULE:FREQ={rule}\nEND:VEVENT"));
        assert_eq!(Form::of(&one, here).unwrap().repeat, repeat, "{rule} from {start}");
    }
}

#[test]
fn a_file_is_taken_in_once() {
    let folder = Folder::new();
    let mut store = folder.store();
    let file = file(
        "BEGIN:VTIMEZONE\nTZID:Theirs\nX-LIC-LOCATION:Europe/Vienna\nBEGIN:STANDARD\nDTSTART:19701025T030000\nTZOFFSETFROM:+0200\nTZOFFSETTO:+0100\nEND:STANDARD\nEND:VTIMEZONE
        BEGIN:VEVENT\nUID:../../oddly named/one\nSUMMARY:Fair\nDTSTART;TZID=Theirs:20260502T100000\nDTEND;TZID=Theirs:20260502T160000\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT1H\nEND:VALARM\nEND:VEVENT
        BEGIN:VEVENT\nUID:weekly@example\nSUMMARY:Market\nDTSTART;TZID=Theirs:20260502T080000\nRRULE:FREQ=WEEKLY\nEND:VEVENT
        BEGIN:VEVENT\nUID:weekly@example\nSUMMARY:Market, on Friday\nRECURRENCE-ID;TZID=Theirs:20260509T080000\nDTSTART;TZID=Theirs:20260508T080000\nEND:VEVENT
        BEGIN:VEVENT\nSUMMARY:Nameless\nDTSTART:20260503T100000\nEND:VEVENT
        BEGIN:VTODO\nUID:t\nSUMMARY:Bring bags\nDUE:20260502T220000Z\nEND:VTODO",
    );
    for _ in 0..2 {
        assert_eq!(store.import(file.as_bytes()).unwrap(), (3, 1));
    }
    store.read_events();
    store.read_todos();
    let titles: Vec<String> = store.events(day("2026-05-01"), day("2026-05-20")).iter().map(|event| format!("{} {}", event.shown.title, event.shown.start.format("%d %H:%M"))).collect();
    assert_eq!(titles, ["Market 02 08:00", "Fair 02 10:00", "Nameless 03 10:00", "Market, on Friday 08 08:00", "Market 16 08:00"]);
    // Four files under names that stay in their folders, the alarm and the zone still in them.
    assert_eq!((fs::read_dir(store.root.join("calendar")).unwrap().count(), store.todos.len()), (3, 1));
    // Due at 22:00 UTC is due the next day here.
    assert_eq!((store.todos[0].text.as_str(), store.todos[0].due), ("Bring bags", Some(day("2026-05-03"))));
    let fair = fs::read_dir(store.root.join("calendar")).unwrap().map(|file| fs::read_to_string(file.unwrap().path()).unwrap()).find(|text| text.contains("Fair")).unwrap();
    assert!(fair.contains("BEGIN:VALARM") && fair.contains("TZID:Theirs") && fair.contains("oddly named"), "{fair}");
}

#[test]
fn to_dos_and_their_lists() {
    let folder = Folder::new();
    let mut store = folder.store();
    store.read_todos();
    assert_eq!((store.lists.len(), store.lists[0].name.as_str(), store.todos.len()), (1, "General", 0));
    let garden = store.name_list(None, " Garden ").unwrap();
    let late = store.add_todo(GENERAL, "Post the parcel", None, Some(day("2026-12-24"))).unwrap();
    store.add_todo(GENERAL, "Sometime", None, None).unwrap();
    let beans = store.add_todo(&garden, "Tie up beans", None, Some(day("2026-12-20"))).unwrap();
    let texts = |store: &mut Store| {
        store.forget();
        store.read_todos();
        store.todos.iter().map(|todo| todo.text.clone()).collect::<Vec<_>>()
    };
    assert_eq!(texts(&mut store), ["Tie up beans", "Post the parcel", "Sometime"]);
    assert_eq!(store.lists.iter().map(|list| list.name.as_str()).collect::<Vec<_>>(), ["General", "Garden"]);
    store.todo_done(&beans, true).unwrap();
    assert_eq!(texts(&mut store), ["Post the parcel", "Sometime", "Tie up beans"]);
    assert!(store.todos[2].done.is_some() && fs::read_to_string(&beans).unwrap().contains("STATUS:COMPLETED"));
    store.todo_done(&beans, false).unwrap();
    store.todo_due(&beans, None).unwrap();
    let moved = store.todo_list(&beans, GENERAL).unwrap();
    store.todo_text(&moved, "Tie up beans and peas").unwrap();
    assert_eq!(texts(&mut store), ["Post the parcel", "Sometime", "Tie up beans and peas"]);
    assert_eq!((store.todos[2].list.as_str(), store.todos[2].due, store.todos[2].done), (GENERAL, None, None));
    fs::remove_file(&late).unwrap();
    assert_eq!(texts(&mut store), ["Sometime", "Tie up beans and peas"]);
}

/// A picture of a slanted line, as the programs hand one over.
fn drawing(w: usize, h: usize) -> Vec<u8> {
    let grey = |at: usize| if (at % w * h).abs_diff(at / w * w) < 5 * w { 0u8 } else { 255 };
    [format!("P5\n{w} {h}\n255\n").into_bytes(), (0..w * h).map(grey).collect()].concat()
}

#[test]
fn what_comes_from_a_page_keeps_the_way_back() {
    let folder = Folder::new();
    let mut store = folder.store();
    let note = folder.0.join("files/Note/Garden plan.notes");
    fs::write(&note, "").unwrap();
    let png = picture::packed(&drawing(300, 60)).unwrap();
    store.keep(false, &What::Picture(png.clone(), None), &note, "17 2", "Garden plan, page 3").unwrap();
    store.keep(true, &What::Text("“Water, then wait;\nthen water again.”".into()), Path::new("/elsewhere/Book.epub"), "4 120", "Book, page 80").unwrap();
    store.read_todos();
    store.read_digests();
    let (todo, digest) = (&store.todos[0], &store.digests[0]);
    let from = todo.source.as_ref().unwrap();
    assert_eq!((from.file.as_ref(), from.place.as_str(), from.words.as_str(), from.locked), (Some(&note), "17 2", "Garden plan, page 3", false));
    assert_eq!((todo.picture.as_ref(), todo.text.as_str()), (Some(&png), ""));
    let grey = picture::unpacked(&png).unwrap();
    assert_eq!((grey.w, grey.h, grey.data == drawing(300, 60)[14..]), (300, 60, true));
    // The document is not there (any more); the excerpt is.
    assert_eq!((digest.text.as_str(), digest.source.as_ref().unwrap().file.as_ref()), ("“Water, then wait;\nthen water again.”", None));
    let kept = fs::read_to_string(&todo.file).unwrap();
    assert!(kept.contains("X-NOMAD-FILE:Note/Garden plan.notes") && kept.contains("ENCODING=BASE64"), "{kept}");
    // The notebook was written on by a Supernote tablet since, and is one of theirs now.
    fs::rename(&note, note.with_extension("note")).unwrap();
    assert_eq!(store.todo(todo.file.clone()).unwrap().source.unwrap().file, Some(note.with_extension("note")));
    // Locked in the Supernote software since: that is known.
    fs::write(folder.0.join("files/.locked"), "Note/Garden plan.note\n").unwrap();
    assert!(store.todo(todo.file.clone()).unwrap().source.unwrap().locked);
}

#[test]
fn excerpts_are_written_out_but_not_locked_ones() {
    let folder = Folder::new();
    let mut store = folder.store();
    for name in ["Plan.notes", "Diary.notes"] {
        fs::write(folder.0.join("files/Note").join(name), "").unwrap();
    }
    let at = |name: &str| folder.0.join("files/Note").join(name);
    store.keep(true, &What::Text("Two lines\nof it".into()), &at("Plan.notes"), "1 0", "Plan, page 1").unwrap();
    store.keep(true, &What::Picture(picture::packed(&drawing(80, 40)).unwrap(), None), &at("Plan.notes"), "2 1", "Plan, page 2").unwrap();
    store.keep(true, &What::Text("Not for others".into()), &at("Diary.notes"), "1 0", "Diary, page 1").unwrap();
    store.read_digests();
    let first = store.digests.iter().find(|digest| digest.text.starts_with("Two")).unwrap().file.clone();
    store.note_on(&first, "Ask about this").unwrap();
    fs::write(folder.0.join("files/.locked"), "Note/Diary.note\n").unwrap();
    assert_eq!(store.export().unwrap(), 2);
    let text = fs::read_to_string(folder.0.join("files/EXPORT/Digests.md")).unwrap();
    assert!(text.contains("## Plan, page 1\n\n> Two lines\n> of it\n\nAsk about this\n") && text.contains("![](Digests/") && !text.contains("Diary") && !text.contains("others"), "{text}");
    assert_eq!(fs::read_dir(folder.0.join("files/EXPORT/Digests")).unwrap().count(), 1);
}

/// Numbers that look like chance and are the same every time.
fn noise(seed: &mut u64) -> usize {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    (*seed >> 33) as usize
}

#[test]
fn damaged_files_are_left_alone_and_never_crash() {
    let whole = file(
        "BEGIN:VTIMEZONE\nTZID:Theirs\nX-LIC-LOCATION:Europe/Vienna\nEND:VTIMEZONE\nBEGIN:VEVENT\nUID:a\nSUMMARY:Class\nDTSTART;TZID=Theirs:20260323T090000\nDTEND;TZID=Theirs:20260323T100000\nRRULE:FREQ=MONTHLY;INTERVAL=2;BYDAY=MO,-1FR;BYSETPOS=1,2;UNTIL=20270406T000000Z\nEXDATE;TZID=Theirs:20260406T090000\nRDATE;VALUE=PERIOD:20260501T100000Z/PT1H\nEND:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20260413T070000Z\nDTSTART:20260415T110000\nDURATION:P1DT2H\nEND:VEVENT",
    )
    .into_bytes();
    let (here, mut seed) = (zone("Europe/Budapest"), 7);
    let started = std::time::Instant::now();
    for round in 0..if cfg!(debug_assertions) { 300 } else { 3000 } {
        let mut broken = whole.clone();
        for _ in 0..1 + noise(&mut seed) % 6 {
            let at = noise(&mut seed) % broken.len().max(1);
            if broken.is_empty() {
                break;
            }
            match noise(&mut seed) % 4 {
                0 => broken[at] = noise(&mut seed) as u8,
                1 => broken[at] = b"0123456789-;:=,TZ\n"[noise(&mut seed) % 18],
                2 => broken.truncate(at.max(1)),
                _ => drop(broken.drain(at..(at + noise(&mut seed) % 30).min(broken.len()))),
            }
        }
        for calendar in cal::read(&broken) {
            between(&calendar, here, day("2026-04-01"), day("2026-05-01"));
            if let Some(mut form) = Form::of(&calendar, here) {
                form.start += TimeDelta::minutes(5);
                form.put(&mut calendar.clone(), here, Utc::now());
            }
            cal::without(&mut calendar.clone(), here, Utc::now(), Utc::now());
            cal::read(calendar.to_string().as_bytes());
        }
        assert!(started.elapsed().as_secs() < 100, "round {round}");
    }
    // Rules that never come true or come every second end, and soon.
    for rule in ["FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30", "FREQ=SECONDLY", "FREQ=DAILY;INTERVAL=0", "FREQ=YEARLY;INTERVAL=65535", "FREQ=MINUTELY;COUNT=4000000000", "FREQ=NEVER", ""] {
        let started = std::time::Instant::now();
        let odd = calendar(&format!("BEGIN:VEVENT\nUID:a\nSUMMARY:Odd\nDTSTART:19700101T000000\nRRULE:{rule}\nEND:VEVENT"));
        between(&odd, here, day("2026-04-01"), day("2026-05-01"));
        assert!(started.elapsed().as_secs() < 5, "{rule}: {:?}", started.elapsed());
    }
    // In the planner's folder: what cannot be read is not shown and stays as it is.
    let folder = Folder::new();
    let mut store = folder.store();
    let good = store.add_todo(GENERAL, "Good", None, None).unwrap();
    let bad = good.with_file_name("bad.ics");
    fs::write(&bad, "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nSUMM").unwrap();
    fs::write(good.with_file_name("empty.ics"), "").unwrap();
    fs::write(good.with_file_name(".half.ics.part"), "BEGIN:VCAL").unwrap();
    store.read_todos();
    assert_eq!((store.todos.len(), store.todo_text(&bad, "x").is_err()), (1, true));
    assert_eq!(fs::read_to_string(&bad).unwrap(), "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nSUMM");
}

#[test]
#[ignore]
fn how_long_rules_take() {
    let here = zone("Europe/Budapest");
    for start in ["19700101T000000", "00260323T090000", "20260323T090000"] {
        for rule in ["FREQ=DAILY", "FREQ=WEEKLY;BYDAY=MO,WE,FR", "FREQ=MONTHLY;BYDAY=2TU", "FREQ=YEARLY", "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30", "FREQ=SECONDLY", "FREQ=HOURLY", "FREQ=HOURLY;BYDAY=MO", "FREQ=MINUTELY;BYMONTH=2;BYMONTHDAY=30", "FREQ=DAILY;INTERVAL=0", "FREQ=YEARLY;INTERVAL=65535", "FREQ=MINUTELY;COUNT=4000000000", "FREQ=MONTHLY;INTERVAL=2;BYDAY=-1FR,MO;BYSETPOS=9", "FREQ=DAILY;BYMONTHDAY=31;BYMONTH=2"] {
            let odd = calendar(&format!("BEGIN:VEVENT\nUID:a\nSUMMARY:Odd\nDTSTART:{start}\nRRULE:{rule}\nEND:VEVENT"));
            let started = std::time::Instant::now();
            let count = between(&odd, here, day("2026-04-01"), day("2026-05-01")).len();
            println!("{:8.2} ms {count:4} {start} {rule}", started.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

/// A computer that answers one request after another with these words, on this tablet.
fn answers(all: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/private-7c1f/me.ics?key=s3cret", listener.local_addr().unwrap());
    let asked = std::thread::spawn(move || {
        let answer = |answer: String| {
            let (mut to, mut request) = (listener.accept().unwrap().0, vec![0; 4096]);
            let count = to.read(&mut request).unwrap();
            to.write_all(answer.as_bytes()).unwrap();
            String::from_utf8_lossy(&request[..count]).into_owned()
        };
        all.into_iter().map(answer).collect()
    });
    (address, asked)
}

#[test]
fn a_subscription_is_fetched_and_keeps_its_secret() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let mut store = folder.store();
    let answer = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let good = file("X-WR-CALNAME:Club\nBEGIN:VEVENT\nUID:a\nSUMMARY:Match\nDTSTART;VALUE=DATE:20260502\nEND:VEVENT");
    let (address, asked) = answers(vec![
        answer(&good),
        answer(&good),
        answer("<html>Log in</html>"),
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
        answer(good.split_at(good.len() - 30).0),
        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
    ]);
    let id = store.subscribe("", &address).unwrap();
    let kept = store.root.join("subscriptions").join(&id);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&kept), mode(&kept.join("address"))), (0o700, 0o600));
    // Without https nothing is even asked.
    assert!(feed::update(&kept, true).is_err());
    let matches = |store: &mut Store| {
        store.forget();
        store.read_events();
        store.events(day("2026-05-01"), day("2026-05-03")).into_iter().map(|event| (event.shown.title, event.feed.unwrap())).collect::<Vec<_>>()
    };
    assert_eq!(matches(&mut store), []);
    assert_eq!(feed::due(&store, Duration::from_secs(3600)), [id.clone()]);
    feed::update(&kept, false).unwrap();
    assert_eq!((matches(&mut store), mode(&kept.join("calendar.ics"))), (vec![("Match".to_string(), "Club".to_string())], 0o600));
    assert_eq!((store.feeds[0].host.as_str(), feed::due(&store, Duration::from_secs(3600)).len()), ("127.0.0.1", 0));
    feed::update(&kept, false).unwrap();
    // A page to log in on, nothing there, half a calendar, another way that leads nowhere, no
    // answer: what was there stays, and no message has the address in it.
    for _ in 0..5 {
        let problem = feed::update(&kept, false).unwrap_err();
        assert!(!problem.contains("private") && !problem.contains("s3cret") && !problem.contains("127"), "{problem}");
        assert_eq!(matches(&mut store).len(), 1);
    }
    let asked = asked.join().unwrap();
    // Nothing that tells whose tablet it is.
    assert!(asked.len() == 6 && asked[0].starts_with("GET /private-7c1f/me.ics?key=s3cret ") && !asked[0].to_lowercase().contains("nomad"), "{}", asked[0]);
    store.name_feed(&id, "Chess").unwrap();
    assert_eq!(matches(&mut store)[0].1, "Chess");
    store.drop_feed(&id).unwrap();
    assert!(matches(&mut store).is_empty() && !kept.exists());
}

#[test]
fn addresses_of_calendars() {
    for (typed, kept) in [(" https://a.example/x.ics ", "https://a.example/x.ics"), ("webcal://a.example/x?k=1", "https://a.example/x?k=1"), ("a.example/x", "https://a.example/x"), ("HTTPS://a.example", "https://a.example")] {
        assert_eq!(feed::address(typed).unwrap(), kept);
    }
    for typed in ["http://a.example/x", "file:///etc/passwd", "ftp://a.example", "https://", "calendar", "https://a.example/x y", ""] {
        assert!(feed::address(typed).is_err(), "{typed}");
    }
    assert_eq!((feed::host("https://me:secret@a.example:8443/key"), feed::host("https://a.example?key"), feed::host("nothing")), ("a.example", "a.example", ""));
}

/// The program on a screen of this size, with the finger that a test has.
struct Tablet {
    folder: Folder,
    app: Planner,
    screen: Image,
    started: Rc<RefCell<Vec<String>>>,
}

impl Tablet {
    fn new(size: (i32, i32), page: Page) -> Self {
        Self::of(Folder::new(), size, page)
    }

    fn of(folder: Folder, size: (i32, i32), page: Page) -> Self {
        let mut app = Planner::new(folder.store(), page);
        app.reads = |_| None;
        // Nothing is kept by itself unless a test waits for that.
        app.pause = Duration::MAX;
        let started = Rc::new(RefCell::new(Vec::new()));
        let to = started.clone();
        app.start = Box::new(move |program, arguments| {
            to.borrow_mut().push([&[program], arguments].concat().join("|"));
            Ok(())
        });
        let mut tablet = Self { folder, app, screen: Image::new(size.0, size.1), started };
        tablet.app.draw(&mut tablet.screen.canvas());
        tablet
    }

    fn tap(&mut self, at: (i32, i32)) {
        self.app.touch(&mut self.screen.canvas(), at);
        self.app.release(&mut self.screen.canvas(), at, at, Duration::ZERO);
    }

    /// Taps the middle of the first place that answers with an act whose name begins so.
    fn press(&mut self, act: &str) {
        let place = self.app.hits.iter().find(|(_, one)| format!("{one:?}").starts_with(act)).map(|(place, _)| *place);
        let place = place.unwrap_or_else(|| panic!("{act} is not on {:?}: {:?}", self.app.page(), self.app.hits));
        assert!(place.w >= 116 && place.h >= 110, "{act} is small: {place:?}");
        let inside = Rect::new(0, 0, self.screen.size().0, self.screen.size().1);
        assert!(inside.contains((place.x, place.y)) && inside.contains((place.x + place.w - 1, place.y + place.h - 1)), "{act} is outside: {place:?}");
        // What answers on top of a row is at its sides.
        self.tap((place.x + place.w / 2, place.y + place.h / 2));
    }

    fn has(&self, act: &str) -> bool {
        self.app.hits.iter().any(|(_, one)| format!("{one:?}").starts_with(act))
    }

    /// Types on the keyboard that is drawn, then Enter.
    fn enter(&mut self, text: &str) {
        let keys = Planner::keys_box(&self.screen.canvas());
        for letter in text.chars() {
            let at = (0..keys.w / 40).flat_map(|x| (0..5).map(move |y| (keys.x + x * 40 + 20, keys.y + y * 124 + 62))).find(|&at| Keyboard::new().touch(keys, at) == Some(Key::Char(letter)));
            self.tap(at.unwrap_or_else(|| panic!("no key for {letter}")));
        }
        self.tap((keys.x + keys.w - 40, keys.y + keys.h - 40));
    }

    /// The pen goes through these places with its tip down, or with its other end.
    fn pen(&mut self, way: &[(i32, i32)], eraser: bool) {
        let mut canvas = self.screen.canvas();
        let place = |at: (i32, i32)| (at.0 as f64 + 0.4, at.1 as f64 + 0.4);
        let (x, y) = place(way[0]);
        self.app.pen(&mut canvas, Pen::Move { x, y });
        self.app.pen(&mut canvas, Pen::Down { x, y, eraser });
        for (x, y) in way[1..].iter().copied().map(place) {
            self.app.pen(&mut canvas, Pen::Move { x, y });
        }
        self.app.pen(&mut canvas, Pen::Up);
    }

    /// Taps with the pen what `press` taps with a finger.
    fn pen_press(&mut self, act: &str) {
        let place = self.app.hits.iter().find(|(_, one)| format!("{one:?}").starts_with(act)).unwrap_or_else(|| panic!("no {act}")).0;
        self.pen(&[(place.x + place.w / 2, place.y + place.h / 2)], false);
    }

    /// How many black pixels there are in this part of the screen.
    fn black(&self, part: Rect) -> usize {
        let (pixels, wide) = (self.screen.pixels(), self.screen.size().0);
        (part.y..part.y + part.h).flat_map(|y| (part.x..part.x + part.w).map(move |x| (y * wide + x) as usize)).filter(|&at| pixels[at] == BLACK).count()
    }

    fn swipe(&mut self, by: i32) {
        self.app.release(&mut self.screen.canvas(), (700, 700), (700 + by, 700), Duration::ZERO);
    }

    /// Writes the screen as NAME.ppm if somebody wants to look.
    fn shot(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("PLANNER_SHOTS") {
            let upright = if self.screen.size().0 < self.screen.size().1 { "" } else { "-lying" };
            fs::write(Path::new(&folder).join(format!("{name}{upright}.ppm")), self.screen.canvas().ppm()).unwrap();
        }
    }
}

const UPRIGHT: (i32, i32) = (1404, 1872);
const LYING: (i32, i32) = (1872, 1404);

#[test]
fn a_real_keyboard_writes_turns_and_goes_back() {
    let mut tablet = Tablet::new(UPRIGHT, Page::Calendar);
    let typed = |tablet: &mut Tablet, keys: &[Key]| keys.iter().for_each(|&key| tablet.app.typed(&mut tablet.screen.canvas(), key));
    let month = tablet.screen.pixels().to_vec();
    typed(&mut tablet, &[Key::PageDown, Key::Right, Key::Up]);
    assert!(tablet.screen.pixels() != month);
    typed(&mut tablet, &[Key::PageUp]);
    assert!(tablet.screen.pixels() == month);
    tablet.app.act(app::Act::Tab(Page::Todos));
    tablet.app.draw(&mut tablet.screen.canvas());
    tablet.press("Open(Write(Todo");
    typed(&mut tablet, &[Key::Char('ű'), Key::Char('r'), Key::Left, Key::Char('x'), Key::Backspace, Key::End, Key::Char('!'), Key::Enter]);
    assert!(*tablet.app.page() == Page::Todos && tablet.app.store.todos.iter().any(|todo| todo.text == "űr!"));
    // Esc: back a page; a question is let be, and nothing else reaches the page under it.
    tablet.press("Open(Todo(");
    tablet.press("Ask(");
    typed(&mut tablet, &[Key::Enter, Key::Char('x')]);
    assert!(tablet.has("Answer("));
    typed(&mut tablet, &[Key::Escape]);
    assert!(!tablet.has("Answer(") && matches!(tablet.app.page(), Page::Todo(_)) && tablet.app.store.todos.len() == 1);
    typed(&mut tablet, &[Key::Escape]);
    assert!(*tablet.app.page() == Page::Todos && tablet.app.running());
    typed(&mut tablet, &[Key::Escape]);
    assert!(!tablet.app.running());
}

#[test]
fn a_to_do_from_writing_it_to_deleting_it() {
    for size in [UPRIGHT, LYING] {
        let mut tablet = Tablet::new(size, Page::Todos);
        let today = tablet.app.store.now().date();
        tablet.press("Open(Write(Todo");
        // Nothing typed, nothing made.
        tablet.enter("");
        assert_eq!((tablet.app.page(), tablet.app.store.todos.len()), (&Page::Todos, 0));
        tablet.press("Open(Write(Todo");
        tablet.press("Due(1)");
        tablet.enter("call the dentist");
        assert_eq!((tablet.app.page(), tablet.app.store.todos[0].text.as_str(), tablet.app.store.todos[0].due), (&Page::Todos, "call the dentist", Some(today)));
        // Its box, then its row; its day, one of the month's.
        tablet.press("Tick");
        assert!(tablet.app.store.todos[0].done.is_some() && !tablet.has("Tick") && tablet.has("Open(Done"));
        tablet.press("Open(Done");
        tablet.press("Tick");
        tablet.press("Back");
        tablet.press("Open(Todo(");
        tablet.press("Open(Date(Due");
        tablet.press(&format!("Day(Some({}))", today.with_day(15).unwrap()));
        assert_eq!(tablet.app.store.todos[0].due, today.with_day(15));
        tablet.press("Open(Date(Due");
        tablet.press("Day(None)");
        // Another text, and another list.
        tablet.press("Open(Write(TodoText");
        tablet.enter(" at 9");
        assert_eq!((tablet.app.store.todos[0].text.as_str(), tablet.app.store.todos[0].due), ("call the dentist at 9", None));
        tablet.press("Back");
        tablet.press("Open(Lists");
        tablet.press("Open(Write(List");
        tablet.enter("health");
        let list = tablet.app.store.lists[1].id.clone();
        tablet.press("Back");
        tablet.press("Open(Todo(");
        tablet.press("Open(Put");
        tablet.press(&format!("Put({:?}, {list:?}", tablet.app.store.todos[0].file));
        assert_eq!((tablet.app.store.todos[0].list.as_str(), matches!(tablet.app.page(), Page::Todo(_))), (list.as_str(), true));
        // The list alone; a new one goes on it; and it is deleted with what is on it.
        tablet.press("Back");
        tablet.press("Open(Lists");
        tablet.press(&format!("View(Some({list:?}"));
        tablet.press("Open(Write(Todo");
        tablet.enter("floss");
        assert!(tablet.app.store.todos.iter().all(|todo| todo.list == list));
        tablet.press("Open(Lists");
        tablet.press(&format!("Open(List({list:?}"));
        tablet.press("Ask(List");
        tablet.press("Answer(0)");
        assert_eq!(tablet.app.store.todos.len(), 2);
        tablet.press("Ask(List");
        tablet.press("Answer(1)");
        assert_eq!((tablet.app.store.todos.len(), tablet.app.store.lists.len(), tablet.app.said.as_str()), (0, 1, ""));
    }
}

#[test]
fn a_to_do_is_written_by_hand_and_written_on_again() {
    for size in [UPRIGHT, LYING] {
        let mut tablet = Tablet::new(size, Page::Todos);
        let today = tablet.app.store.now().date();
        let size_of = |tablet: &Tablet| tablet.app.store.todos[0].picture.as_deref().map(|png| picture::size(png).unwrap());
        // The empty list is ruled paper. What the pen writes there is a to-do, and the page
        // stays the list: the driver draws on the paper alone, the program draws the same line.
        let (paper, thick) = (tablet.app.paper.unwrap(), tablet.app.ink().unwrap().1);
        assert!(tablet.app.hits.iter().all(|(place, _)| place.y + place.h <= paper.y) && (paper.x, paper.w, paper.y + paper.h) == (0, size.0, size.1));
        assert!(tablet.black(Rect::new(300, paper.y + 130, 24, 2)) > 0);
        let y = paper.y + 220;
        let line = Rect::new(200, y, 201, 1);
        let top = tablet.screen.pixels()[..(paper.y * size.0) as usize].to_vec();
        tablet.pen(&[(200, y), (300, y), (400, y)], false);
        assert_eq!((tablet.black(line), tablet.black(Rect::new(300, y - 10, 1, 20))), (201, thick as usize));
        assert!(tablet.screen.pixels()[..(paper.y * size.0) as usize] == top[..] && tablet.has("Tab(") && tablet.has("Open(Write(Todo"));
        // The choice of the day stands under the line that is written on, at the right.
        let due = |tablet: &Tablet| tablet.app.hits.iter().find(|(_, act)| *act == app::Act::Due(1)).unwrap().0;
        assert!((due(&tablet).y - paper.y) / 130 == 2 && due(&tablet).x > 500 && due(&tablet).h >= 110, "{:?}", due(&tablet));
        let one = tablet.screen.pixels().to_vec();
        // What is shown line by line is what a page drawn anew shows.
        tablet.app.draw(&mut tablet.screen.canvas());
        assert!(tablet.screen.pixels() == one);
        // A hovering pen leaves nothing, and the hand that holds it does nothing, on a button either.
        tablet.app.pen(&mut tablet.screen.canvas(), Pen::Move { x: 800.0, y: 800.0 });
        tablet.press("Back");
        tablet.press("Due(2)");
        assert!(tablet.screen.pixels() == one);
        // The pen's other end takes the middle out of the line.
        tablet.pen(&[(300, y)], true);
        assert!(tablet.black(line) < 170 && tablet.black(line) > 150);
        // Writing that goes on beside it, on the next line, sends it a line further down.
        tablet.pen(&[(420, y), (size.0 - 300, y)], false);
        assert_eq!((due(&tablet).y - paper.y) / 130, 2);
        tablet.pen(&[(200, y + 130), (400, y + 130)], false);
        assert_eq!((due(&tablet).y - paper.y) / 130, 3);
        tablet.pen_press("Due(1)");
        assert_eq!(tablet.app.page(), &Page::Ink(app::Text::Todo(1)));
        // Whatever is touched next, the to-do is kept first.
        tablet.pen_press("Open(Lists");
        let todo = tablet.app.store.todos[0].clone();
        assert_eq!((tablet.app.page(), todo.text.as_str(), todo.due), (&Page::Lists, "", Some(today)));
        tablet.pen_press("Back");
        let (w, h) = size_of(&tablet).unwrap();
        let grey = picture::unpacked(todo.picture.as_ref().unwrap()).unwrap();
        assert!(grey.data.iter().filter(|&&grey| grey == 0).count() > 1000 && grey.data.iter().all(|grey| [0, 255].contains(grey)));
        // Written on again it is there as it was; more is added, and the text beside it is another thing.
        tablet.press("Open(Todo(");
        tablet.press("Open(Ink(TodoText");
        tablet.pen_press("Save");
        assert_eq!(size_of(&tablet), Some((w, h)));
        tablet.pen_press("Open(Ink(TodoText");
        tablet.pen(&[(600, 600), (600, 800)], false);
        tablet.pen_press("Save");
        assert!(size_of(&tablet).unwrap().1 > 200);
        tablet.pen_press("Open(Write(TodoText");
        tablet.enter("fence");
        assert!(tablet.app.store.todos[0].text == "fence" && size_of(&tablet).unwrap().1 > 200);
        // The text can go again where there is writing.
        tablet.pen_press("Open(Write(TodoText");
        [[Key::Backspace; 5].as_slice(), &[Key::Enter]].concat().into_iter().for_each(|key| tablet.app.typed(&mut tablet.screen.canvas(), key));
        assert!(tablet.app.store.todos[0].text.is_empty() && size_of(&tablet).unwrap().1 > 200);
        tablet.pen_press("Open(Write(TodoText");
        tablet.enter("fence");
        // All of it rubbed out: the text is left. And what is closed without the tick is as it was.
        for (way_out, left) in [("Back", true), ("Save", false)] {
            tablet.pen_press("Open(Ink(TodoText");
            tablet.pen_press("Eraser");
            tablet.pen(&(0..80).map(|n| (if n % 2 == 0 { 20 } else { size.0 - 20 }, 140 + 20 * (n / 2) + 20 * (n % 2))).collect::<Vec<_>>(), false);
            tablet.pen_press(way_out);
            assert_eq!((tablet.app.store.todos[0].text.as_str(), size_of(&tablet).is_some()), ("fence", left));
        }
    }
}

#[test]
fn handwriting_is_read_until_the_person_puts_the_text_right() {
    let mut tablet = Tablet::new(UPRIGHT, Page::Todos);
    tablet.app.reads = |ink| Some(format!("{} ways", ink.split('/').count()));
    // The reading comes later, from a thread.
    fn wait(tablet: &mut Tablet, text: &str) {
        for _ in 0..300 {
            tablet.app.tick(&mut tablet.screen.canvas());
            if tablet.app.store.todos[0].text == text {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("{text}: {:?}", tablet.app.store.todos[0].text);
    }
    tablet.pen(&[(300, 700), (400, 700), (500, 700)], false);
    tablet.pen(&[(300, 800), (500, 800)], false);
    // The eraser takes the middle out of the first way, which makes two of it.
    tablet.pen(&[(400, 700)], true);
    tablet.app.act(app::Act::Save);
    tablet.app.draw(&mut tablet.screen.canvas());
    assert_eq!(tablet.app.store.todos[0].text, "");
    wait(&mut tablet, "3 ways");
    let todo = tablet.app.store.todos[0].clone();
    // The ways are kept in the picture's own pixels, and the text is marked as a reading.
    assert_eq!((todo.ink.as_deref(), todo.read), (Some("10:10/210:10/10:110 210:110"), true));
    // More written: the ways from before are still known, and it is read anew.
    tablet.pen_press("Open(Todo(");
    tablet.pen_press("Open(Ink(TodoText");
    tablet.pen(&[(300, 900), (500, 900)], false);
    tablet.pen_press("Save");
    wait(&mut tablet, "4 ways");
    assert_eq!(tablet.app.store.todos[0].ink.as_deref(), Some("10:10/210:10/10:110 210:110/236:728 436:728"));
    // Once the person has put the text right it is theirs: nothing reads over it.
    tablet.pen_press("Open(Write(TodoText");
    tablet.enter("x");
    assert_eq!((tablet.app.store.todos[0].text.as_str(), tablet.app.store.todos[0].read), ("4 waysx", false));
    tablet.pen_press("Open(Ink(TodoText");
    tablet.pen(&[(300, 1000), (500, 1000)], false);
    tablet.pen_press("Save");
    std::thread::sleep(std::time::Duration::from_millis(200));
    tablet.app.tick(&mut tablet.screen.canvas());
    assert_eq!((tablet.app.store.todos[0].text.as_str(), tablet.app.store.todos[0].ink.as_ref().unwrap().split('/').count()), ("4 waysx", 5));
    // A picture from a page has no ways: written on, it is not read, since half of it would be missing.
    let from = tablet.app.store.todos[0].picture.clone().unwrap();
    let mut tablet = Tablet::new(UPRIGHT, Page::Todos);
    tablet.app.reads = |_| Some("half".into());
    let file = tablet.app.store.add_todo(GENERAL, "", Some((from, None)), None).unwrap();
    tablet.app.store.forget();
    tablet.app.tick(&mut tablet.screen.canvas());
    tablet.press("Open(Todo(");
    tablet.press("Open(Ink(TodoText");
    tablet.pen(&[(300, 1200), (500, 1200)], false);
    tablet.pen_press("Save");
    std::thread::sleep(std::time::Duration::from_millis(200));
    tablet.app.tick(&mut tablet.screen.canvas());
    let todo = tablet.app.store.todo(file).unwrap();
    assert_eq!((todo.text.as_str(), todo.ink), ("", None));
}

#[test]
fn writing_under_the_list_begins_a_to_do() {
    for size in [UPRIGHT, LYING] {
        // An empty list is all paper; with to-dos the paper is what is under them.
        for full in [false, true] {
            let mut tablet = Tablet::new(size, Page::Todos);
            if full {
                tablet.app.store.add_todo(GENERAL, "Post the parcel", None, None).unwrap();
                tablet.app.store.forget();
                tablet.app.tick(&mut tablet.screen.canvas());
            }
            let paper = tablet.app.paper.unwrap();
            assert!(tablet.app.hits.iter().all(|(place, _)| place.y + place.h <= paper.y) && paper.y + paper.h == size.1, "{paper:?}");
            // The ruled lines stay where they are under the pen.
            let rules = |tablet: &Tablet| (paper.y + 60..size.1).filter(|&y| tablet.black(Rect::new(100, y, 24, 1)) > 0).collect::<Vec<_>>();
            let before = rules(&tablet);
            assert!(before.len() >= 2);
            let y = paper.y + 200;
            tablet.pen(&[(300, y), (500, y)], false);
            assert_eq!((tablet.app.page(), tablet.black(Rect::new(300, y, 201, 1))), (&Page::Ink(app::Text::Todo(0)), 201));
            assert_eq!(rules(&tablet), before);
            tablet.shot(if full { "todos-writing" } else { "todos-first" });
            tablet.app.act(app::Act::Save);
            tablet.app.draw(&mut tablet.screen.canvas());
            assert_eq!((tablet.app.page(), tablet.app.store.todos.iter().filter(|todo| todo.picture.is_some()).count()), (&Page::Todos, 1));
            // On a to-do the pen is a finger, as it was.
            tablet.pen_press("Open(Todo(");
            assert!(matches!(tablet.app.page(), Page::Todo(_)));
        }
    }
}

#[test]
fn an_hour_is_booked_by_drawing_a_box_and_writing_in_it() {
    let day = NaiveDate::from_ymd_opt(2027, 3, 9).unwrap();
    for size in [UPRIGHT, LYING] {
        // From the month, as a person gets there: the calendar is read by who looks at it.
        let mut tablet = Tablet::new(size, Page::Calendar);
        tablet.app.reads = |ink| Some(format!("{} ways", ink.split('/').count()));
        tablet.app.act(app::Act::Open(Page::Day(day)));
        tablet.app.draw(&mut tablet.screen.canvas());
        let (grid, _) = tablet.app.ink().unwrap();
        // The hours on the screen, from their lines: the day opens with eight o'clock on it.
        let lines: Vec<i32> = (grid.y..grid.y + grid.h).filter(|&y| tablet.black(Rect::new(grid.x, y, 24, 1)) > 0 && tablet.black(Rect::new(grid.x, y - 1, 24, 1)) == 0).collect();
        let hour = lines[1] - lines[0];
        let first = 8 - 8 % lines.len() as i32;
        let at = |clock: f32| grid.y + ((clock - first as f32) * hour as f32) as i32;
        // A box from a little after nine to a little before half past ten, in one way.
        let (top, bottom) = (at(9.0) + 6, at(10.5) - 5);
        tablet.pen(&[(400, top), (900, top), (900, bottom), (400, bottom), (400, top + 3)], false);
        assert_eq!(tablet.app.page(), &Page::Ink(app::Text::Slot(day)));
        // Its lines are where they were, and the ink is on the screen.
        assert_eq!(tablet.black(Rect::new(400, top, 501, 1)), 501);
        assert!(tablet.black(Rect::new(grid.x, lines[1], 24, 1)) > 0);
        tablet.pen(&[(500, top + 40), (600, top + 40)], false);
        tablet.pen(&[(650, top + 40), (700, top + 40)], false);
        // Once the pen rests, the event is there; its title comes when the writing is read.
        tablet.app.pause = Duration::ZERO;
        let title = |tablet: &mut Tablet, many: usize| {
            for _ in 0..300 {
                tablet.app.tick(&mut tablet.screen.canvas());
                let events = tablet.app.store.events(day, day + TimeDelta::days(1));
                if events.len() == many && events.iter().all(|event| !event.shown.title.is_empty()) {
                    return events.into_iter().map(|event| (event.shown.title, event.shown.start.time().to_string(), event.shown.end.time().to_string())).collect::<Vec<_>>();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("no title: {:?} {:?}", tablet.app.page(), tablet.app.store.events(day, day + TimeDelta::days(1)).iter().map(|e| (e.shown.title.clone(), e.shown.start)).collect::<Vec<_>>());
        };
        assert_eq!(title(&mut tablet, 1), [("2 ways".to_string(), "09:00:00".to_string(), "10:30:00".to_string())]);
        assert_eq!(tablet.app.page(), &Page::Day(day));
        // It stands in its hours, and a touch opens it.
        assert!(tablet.black(Rect::new(grid.x, at(9.0), grid.w - 8, 3)) > grid.w as usize * 2);
        tablet.pen_press("Event(");
        assert!(matches!(tablet.app.page(), Page::Form(_)));
        tablet.pen_press("Back");
        // Writing with no box is an hour from the half hour it is written in, beside what is there.
        tablet.app.tick(&mut tablet.screen.canvas());
        let last = lines.len() as i32 - 1;
        let y = at((first + last) as f32 + 0.75);
        tablet.pen(&[(grid.x + grid.w - 300, y), (grid.x + grid.w - 200, y + 20)], false);
        let hours = |clock: i32| format!("{:02}:30:00", first + clock);
        assert!(title(&mut tablet, 2).contains(&("1 ways".to_string(), hours(last), hours(last + 1))));
        // The other hours of the day are a touch away.
        tablet.press("Sheet(");
    }
}

/// The calendar a day, three days, a week or a month at a time, as the person last chose.
#[test]
fn the_calendar_is_looked_at_as_it_was_chosen() {
    let folder = Folder::new();
    fs::remove_file(folder.0.join("state/planner/view.txt")).unwrap();
    let mut tablet = Tablet::of(folder, UPRIGHT, Page::Calendar);
    let today = tablet.app.store.now().date();
    // A day where nothing was chosen; the month is under it.
    assert_eq!(tablet.app.page(), &Page::Day(today));
    tablet.app.draw(&mut tablet.screen.canvas());
    tablet.press("Span(7)");
    let monday = today - TimeDelta::days(today.weekday().num_days_from_monday() as i64);
    assert_eq!(tablet.app.page(), &Page::Day(monday));
    // A box in the third day's column is an event of that day.
    let (grid, _) = tablet.app.ink().unwrap();
    let (left, top) = (grid.x + grid.w * 2 / 7 + 20, grid.y + 30);
    tablet.pen(&[(left, top), (left + 140, top), (left + 140, top + 200), (left, top + 200), (left, top + 3)], false);
    tablet.app.pause = Duration::ZERO;
    tablet.app.tick(&mut tablet.screen.canvas());
    let wednesday = monday + TimeDelta::days(2);
    assert_eq!(tablet.app.store.events(monday, monday + TimeDelta::days(7)).iter().map(|event| event.shown.start.date()).collect::<Vec<_>>(), [wednesday]);
    // The next page is the next week, and the choice is kept.
    tablet.app.strip(&mut tablet.screen.canvas(), ui::strips::Does::Next);
    assert_eq!(tablet.app.page(), &Page::Day(monday + TimeDelta::days(7)));
    assert_eq!(tablet.app.store.span(), 7);
    tablet.press("Span(0)");
    assert_eq!((tablet.app.page(), tablet.app.store.span()), (&Page::Calendar, 0));
}

#[test]
fn a_box_is_told_from_writing() {
    let way = |points: &[(i32, i32)]| points.iter().map(|&(x, y)| (x as f32, y as f32)).collect::<Vec<_>>();
    // Four lines that do not quite meet, then a word: 200 pixels an hour from noon.
    let sides = [way(&[(100, 105), (500, 100)]), way(&[(505, 100), (500, 395)]), way(&[(495, 400), (105, 405)]), way(&[(100, 400), (102, 110)])];
    let word = way(&[(150, 200), (180, 240), (210, 200), (240, 240)]);
    let all: Vec<_> = sides.iter().cloned().chain([word.clone()]).collect();
    assert_eq!(app::slot(&all, 200, 12), Some((12 * 60 + 30, 14 * 60, Some("0:0 30:40 60:0 90:40".into()))));
    // A box alone has no title; a word alone is no box, nor is a long line under it.
    assert_eq!(app::slot(&sides, 200, 12), Some((12 * 60 + 30, 14 * 60, None)));
    let lined = [word.clone(), way(&[(150, 260), (400, 262)])];
    assert_eq!(app::slot(&lined, 200, 12).map(|(start, end, title)| (start, end, title.unwrap().matches('/').count())), Some((13 * 60, 14 * 60, 1)));
    assert_eq!(app::slot(&[], 200, 12), None);
}

#[test]
fn a_to_do_is_kept_when_the_pen_rests() {
    let mut tablet = Tablet::new(UPRIGHT, Page::Todos);
    let (paper, _) = tablet.app.ink().unwrap();
    tablet.pen(&[(300, paper.y + 300), (500, paper.y + 300)], false);
    // Not while the person is still at it.
    tablet.app.pause = Duration::from_secs(60);
    tablet.app.tick(&mut tablet.screen.canvas());
    assert!(matches!(tablet.app.page(), Page::Ink(_)) && tablet.app.store.todos.is_empty());
    tablet.app.pause = Duration::ZERO;
    tablet.app.tick(&mut tablet.screen.canvas());
    assert_eq!((tablet.app.page(), tablet.app.store.todos.iter().filter(|todo| todo.picture.is_some()).count()), (&Page::Todos, 1));
    // What is written again on a to-do waits for the person.
    tablet.pen_press("Open(Todo(");
    tablet.pen_press("Open(Ink(TodoText");
    tablet.pen(&[(300, 900), (500, 900)], false);
    tablet.app.tick(&mut tablet.screen.canvas());
    assert!(matches!(tablet.app.page(), Page::Ink(_)));
}

#[test]
fn handwriting_from_a_notebook_is_read() {
    let mut tablet = Tablet::new(UPRIGHT, Page::Todos);
    tablet.app.reads = |ink| Some(format!("{} ways", ink.split('/').count()));
    // As `planner add todo picture` keeps what `notes` hands over: the picture, then the ways.
    let given = [drawing(80, 40), b"10:10 70:10/10:30 70:30".to_vec()].concat();
    let (png, ink) = picture::split(&given).unwrap();
    assert!(picture::packed(&given).is_err());
    tablet.app.store.keep(false, &What::Picture(png, Some(String::from_utf8(ink.to_vec()).unwrap())), &tablet.app.store.files.join("Plan.notes"), "2 1", "Plan, page 2").unwrap();
    for _ in 0..300 {
        tablet.app.store.forget();
        tablet.app.tick(&mut tablet.screen.canvas());
        if tablet.app.store.todos.first().is_some_and(|todo| todo.text == "2 ways") {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{:?}", tablet.app.store.todos.first().map(|todo| &todo.text));
}

/// Ticks in several boxes, one after the other: all of them count when the pen rests.
#[test]
fn the_pen_ticks_several_at_once() {
    let mut tablet = Tablet::new(UPRIGHT, Page::Todos);
    for text in ["Post the parcel", "Mend the fence", "Call the dentist"] {
        tablet.app.store.add_todo(GENERAL, text, None, None).unwrap();
    }
    tablet.app.store.forget();
    tablet.app.tick(&mut tablet.screen.canvas());
    let boxes: Vec<Rect> = tablet.app.hits.iter().filter(|(_, act)| format!("{act:?}").starts_with("Tick(")).map(|(place, _)| *place).collect();
    for tick in &boxes[..2] {
        tablet.pen(&[(tick.x + 30, tick.y + 60), (tick.x + 50, tick.y + 90), (tick.x + 110, tick.y + 20)], false);
    }
    std::thread::sleep(Duration::from_millis(750));
    tablet.app.tick(&mut tablet.screen.canvas());
    let open: Vec<&str> = tablet.app.store.todos.iter().filter(|todo| todo.done.is_none()).map(|todo| todo.text.as_str()).collect();
    assert_eq!(open.len(), 1);
}

#[test]
fn the_pen_ticks_crosses_and_strikes_out() {
    let mut tablet = Tablet::new(UPRIGHT, Page::Todos);
    for text in ["Post the parcel", "Mend the fence", "Call the dentist", "Water the seedlings"] {
        tablet.app.store.add_todo(GENERAL, text, None, None).unwrap();
    }
    tablet.app.store.forget();
    tablet.app.tick(&mut tablet.screen.canvas());
    let open = |tablet: &Tablet| tablet.app.store.todos.iter().filter(|todo| todo.done.is_none()).count();
    let place = |tablet: &Tablet, act: &str| tablet.app.hits.iter().find(|(_, one)| format!("{one:?}").starts_with(act)).unwrap().0;
    let rest = |tablet: &mut Tablet| {
        std::thread::sleep(Duration::from_millis(750));
        tablet.app.tick(&mut tablet.screen.canvas());
    };
    // A tick drawn in the box, which is ink like all that the pen draws on the list.
    let tick = place(&tablet, "Tick(");
    assert!(tablet.app.ink().unwrap().0.contains((tick.x, tick.y)));
    tablet.pen(&[(tick.x + 30, tick.y + 60), (tick.x + 50, tick.y + 90), (tick.x + 110, tick.y + 20)], false);
    assert!(tablet.app.ink().is_some());
    // It counts when the pen rests: a cross has two strokes, and is one to-do.
    tablet.app.tick(&mut tablet.screen.canvas());
    assert_eq!(open(&tablet), 4);
    rest(&mut tablet);
    assert_eq!(open(&tablet), 3);
    let cross = place(&tablet, "Tick(");
    tablet.pen(&[(cross.x + 30, cross.y + 30), (cross.x + 90, cross.y + 90)], false);
    tablet.pen(&[(cross.x + 90, cross.y + 30), (cross.x + 30, cross.y + 90)], false);
    rest(&mut tablet);
    assert_eq!(open(&tablet), 2);
    // A line through the words; a short stroke on them is nothing, and no touch either.
    let row = place(&tablet, "Open(Todo(");
    tablet.pen(&[(row.x + 300, row.y + 60), (row.x + 340, row.y + 70)], false);
    assert!(tablet.black(Rect::new(row.x + 300, row.y + 50, 41, 30)) > 40);
    let clean = |tablet: &mut Tablet| {
        let now = tablet.screen.pixels().to_vec();
        tablet.app.draw(&mut tablet.screen.canvas());
        tablet.screen.pixels() == now
    };
    rest(&mut tablet);
    assert!(open(&tablet) == 2 && tablet.app.page() == &Page::Todos && clean(&mut tablet));
    tablet.pen(&[(row.x + 200, row.y + 60), (row.x + 700, row.y + 75)], false);
    // The line is in the picture while it waits, and goes with the to-do.
    let line = Rect::new(row.x + 440, row.y + 55, 20, 30);
    assert!(tablet.black(line) >= 20);
    rest(&mut tablet);
    assert!(open(&tablet) == 1 && tablet.app.page() == &Page::Todos && clean(&mut tablet));
    // The pen's tap is still a finger's.
    tablet.pen_press("Open(Todo(");
    assert!(matches!(tablet.app.page(), Page::Todo(_)));
}

/// With the real reader: PLANNER_NOTES names the folder of a `notes` built for this computer and
/// NOMAD_READER the model's; without them nothing is tested here.
#[test]
fn notes_reads_the_ways_of_the_pen() {
    let Ok(notes) = std::env::var("PLANNER_NOTES") else { return eprintln!("PLANNER_NOTES is not set: not tested") };
    std::env::set_var("PATH", format!("{notes}:{}", std::env::var("PATH").unwrap()));
    let ink = include_str!("../../recognise/tests/line.txt").lines().map(|way| way.replace(',', ":")).collect::<Vec<_>>().join("/");
    assert_eq!(crate::read(&ink).unwrap().trim_end_matches('.'), include_str!("../../recognise/tests/line.expected").trim().trim_end_matches('.'));
}

#[test]
fn writing_that_cannot_be_kept_stays_on_the_screen() {
    let mut tablet = Tablet::new(UPRIGHT, Page::Todos);
    let lists = tablet.app.store.root.join("todos");
    fs::create_dir_all(lists.parent().unwrap()).unwrap();
    fs::write(&lists, "in the way").unwrap();
    let line = Rect::new(200, 700, 201, 1);
    tablet.pen(&[(200, 700), (400, 700)], false);
    // Nor is it left for another page while it cannot be kept.
    tablet.app.act(app::Act::Open(Page::Lists));
    tablet.app.draw(&mut tablet.screen.canvas());
    assert!(tablet.app.said.contains("could not be saved") && tablet.has("Due(") && tablet.black(line) == 201);
    // The pen on a button is a finger, also when it slides onto the paper: nobody draws ink for it.
    let place = tablet.app.hits.iter().find(|(_, act)| *act == app::Act::Due(1)).unwrap().0;
    tablet.app.pen(&mut tablet.screen.canvas(), Pen::Down { x: place.x as f64 + 9.0, y: place.y as f64 + 9.0, eraser: false });
    tablet.app.pen(&mut tablet.screen.canvas(), Pen::Move { x: 300.0, y: 1100.0 });
    assert_eq!((tablet.app.ink(), tablet.black(Rect::new(290, 1090, 20, 20))), (None, 0));
    tablet.app.pen(&mut tablet.screen.canvas(), Pen::Up);
    assert!(tablet.app.ink().is_some());
    fs::remove_file(&lists).unwrap();
    tablet.app.act(app::Act::Save);
    tablet.app.tick(&mut tablet.screen.canvas());
    assert!(tablet.app.page() == &Page::Todos && tablet.app.store.todos[0].picture.is_some());
}

#[test]
fn a_screen_that_is_turned_takes_no_writing_away() {
    let mut tablet = Tablet::new(UPRIGHT, Page::Todos);
    tablet.pen(&[(200, 1800), (400, 1800)], false);
    tablet.screen = Image::new(LYING.0, LYING.1);
    tablet.app.draw(&mut tablet.screen.canvas());
    // It is under the screen's foot now.
    assert_eq!(tablet.black(Rect::new(200, 1300, 201, 1)), 0);
    tablet.pen(&[(1700, 600), (1800, 600)], false);
    tablet.app.act(app::Act::Save);
    tablet.app.draw(&mut tablet.screen.canvas());
    let (w, h) = picture::size(tablet.app.store.todos[0].picture.as_ref().unwrap()).unwrap();
    assert!(w > 1600 && h > 1200, "{w} x {h}");
    // Upright again it is made smaller to be seen whole.
    tablet.screen = Image::new(UPRIGHT.0, UPRIGHT.1);
    tablet.app.draw(&mut tablet.screen.canvas());
    tablet.press("Open(Todo(");
    tablet.press("Open(Ink(TodoText");
    let (paper, _) = tablet.app.ink().unwrap();
    assert!(tablet.screen.pixels().chunks(UPRIGHT.0 as usize).skip(paper.y as usize).all(|row| row[row.len() - 60..].iter().all(|&pixel| pixel == WHITE)));
}

#[test]
fn an_event_from_writing_it_to_deleting_a_day_of_it() {
    for size in [UPRIGHT, LYING] {
        let mut tablet = Tablet::new(size, Page::Calendar);
        let today = tablet.app.store.now().date();
        let day = today.with_day(10).unwrap();
        tablet.press(&format!("Open(Day({day}"));
        tablet.press("Open(Write(Event");
        tablet.enter("choir");
        tablet.press("Open(Time(");
        tablet.press("Hour(18)");
        tablet.press("Minute(30)");
        tablet.press("Back");
        tablet.press("Open(Repeats");
        tablet.press("Repeat(Weekly)");
        let of = |tablet: &Tablet| {
            let Page::Form(file) = tablet.app.page() else { panic!("{:?}", tablet.app.page()) };
            tablet.app.store.event(file).unwrap()
        };
        let form = of(&tablet);
        assert_eq!((form.title.as_str(), form.start, form.end, form.repeat), ("choir", day.and_hms_opt(18, 30, 0).unwrap(), day.and_hms_opt(19, 30, 0).unwrap(), Repeat::Weekly));
        // It begins two days later and lasts as long; it ends no sooner than it begins.
        tablet.press("Open(Date(Starts");
        tablet.press(&format!("Day(Some({}))", day + TimeDelta::days(2)));
        tablet.press("Open(Date(Ends");
        tablet.press(&format!("Day(Some({day}))"));
        let form = of(&tablet);
        assert_eq!((form.start, form.end), ((day + TimeDelta::days(2)).and_hms_opt(18, 30, 0).unwrap(), (day + TimeDelta::days(2)).and_hms_opt(18, 30, 0).unwrap()));
        tablet.press("Whole(true)");
        assert!(of(&tablet).day);
        // From one of its days, that day alone is deleted.
        tablet.press("Back");
        assert_eq!(tablet.app.page(), &Page::Day(day));
        tablet.press(&format!("Month({}", day - TimeDelta::days(1)));
        for _ in 0..10 {
            tablet.swipe(-300);
        }
        assert_eq!(tablet.app.page(), &Page::Day(day + TimeDelta::days(9)));
        tablet.press("Event(");
        tablet.press("Ask(Event");
        tablet.press("Answer(1)");
        let days = |tablet: &Tablet| tablet.app.store.events(day, day + TimeDelta::days(20)).iter().map(|event| (event.shown.start.date() - day).num_days()).collect::<Vec<_>>();
        assert_eq!((tablet.app.page(), days(&tablet)), (&Page::Day(day + TimeDelta::days(9)), vec![2, 16]));
        for _ in 0..7 {
            tablet.swipe(300);
        }
        tablet.press("Event(");
        tablet.press("Ask(Event");
        tablet.press("Answer(2)");
        assert_eq!(days(&tablet), []);
    }
}

#[test]
fn a_source_is_opened_where_it_was() {
    let folder = Folder::new();
    let (note, book) = (folder.0.join("files/Note/It's a plan.notes"), folder.0.join("files/Book.epub"));
    fs::write(&note, "").unwrap();
    fs::write(&book, "").unwrap();
    let store = folder.store();
    store.keep(false, &What::Picture(picture::packed(&drawing(300, 60)).unwrap(), None), &note, "17 2", "It's a plan, page 3").unwrap();
    store.keep(true, &What::Text("Words".into()), &book, "4 120", "Book, page 80").unwrap();
    let mut tablet = Tablet::of(folder, UPRIGHT, Page::Todos);
    tablet.press("Open(Todo(");
    tablet.press("Source");
    tablet.press("Back");
    tablet.press("Tab(Digests");
    tablet.press("Open(Digest");
    tablet.press("Open(Write(Note");
    tablet.enter("why");
    assert_eq!(tablet.app.store.digests[0].note, "why");
    tablet.press("Source");
    assert_eq!(*tablet.started.borrow(), [format!("notes|{}|17|2", note.display()), format!("reader|{}|4|120", book.display())]);
    // Locked since the page was drawn: it is not opened, and from the next start on not shown.
    fs::write(tablet.folder.0.join("files/.locked"), "Note/It's a plan.note\nBook.epub\n").unwrap();
    tablet.press("Source");
    assert!(tablet.app.said.contains("locked") && tablet.started.borrow().len() == 2);
    let mut app = Planner::new(tablet.folder.store(), Page::Digests);
    let words = |app: &Planner| app.parts(1200).unwrap().iter().map(|part| match part {
        app::Part::Row(item) => format!("{} {:?} {}|", item.label, item.lines, item.picture.is_some()),
        app::Part::Text(text, _) => format!("{text}|"),
        app::Part::Picture(_) => "picture|".into(),
        app::Part::Head(_) => String::new(),
    }).collect::<String>();
    assert_eq!(words(&app), " [\"Locked\"] false|");
    app.act(app::Act::Open(Page::Digest(app.store.digests[0].file.clone())));
    assert!(!words(&app).contains("Words") && !words(&app).contains("why") && words(&app).contains("Locked"));
    app.act(app::Act::Tab(Page::Todos));
    assert_eq!(words(&app), "Locked [] false|");
}

/// Everything there is a screen for, with things made up for it, on the real panel's sizes.
#[test]
fn screens() {
    for size in [UPRIGHT, LYING] {
        let folder = Folder::new();
        let files = folder.0.join("files");
        for name in ["Note/Garden plan.notes", "Note/Diary.notes", "Seed catalogue.pdf", "The patient gardener.epub", "Village fair.ics"] {
            fs::write(files.join(name), "").unwrap();
        }
        let store = folder.store();
        let mut tablet = Tablet::of(Folder::new(), size, Page::Todos);
        for (page, name) in [(Page::Todos, "todos-none"), (Page::Calendar, "month-none"), (Page::Digests, "digests-none"), (Page::Import, "import-none"), (Page::Calendars, "calendars-none")] {
            tablet.app.act(app::Act::Tab(page));
            tablet.app.draw(&mut tablet.screen.canvas());
            tablet.shot(name);
        }
        let today = store.now().date();
        let garden = store.name_list(None, "Garden").unwrap();
        store.name_list(None, "Things to ask at the town hall when it is open again").unwrap();
        for (list, text, due) in [
            (GENERAL, "Post the parcel", Some(-2)),
            (&garden, "Order seeds before the good ones are gone, and ask whether the old beans still sprout", Some(-1)),
            (GENERAL, "Call the dentist", Some(0)),
            (&garden, "Water the seedlings", Some(0)),
            (&garden, "Mend the fence", Some(3)),
            (GENERAL, "Renew the library card", Some(40)),
            (GENERAL, "Frame the map", None),
            (GENERAL, "Learn to whistle", None),
        ] {
            store.add_todo(list, text, None, due.map(|due| today + TimeDelta::days(due))).unwrap();
        }
        let done = store.add_todo(GENERAL, "Fix the bicycle", None, None).unwrap();
        store.todo_done(&done, true).unwrap();
        let written = |w, h| What::Picture(picture::packed(&writing(w, h)).unwrap(), None);
        let picture = store.keep(false, &written(900, 150), &files.join("Note/Garden plan.notes"), "17 2", "Garden plan, page 3").unwrap();
        store.todo_due(&picture, Some(today)).unwrap();
        let words = "Whoever sows too early sows twice. The soil says when: take a handful, press it, and open your hand. If it falls apart, begin; if it stays a ball, go home and sharpen the hoe. There is always something to sharpen, and nothing that was sown into mud was ever thankful for the hurry.";
        let digest = store.keep(true, &What::Text(words.into()), &files.join("The patient gardener.epub"), "4 120", "The patient gardener, page 80").unwrap();
        store.note_on(&digest, "Try this in the north bed first.").unwrap();
        store.keep(true, &What::Text("Broad beans, 12 seeds".into()), &files.join("Seed catalogue.pdf"), "11 40", "Seed catalogue, page 12").unwrap();
        store.keep(true, &written(1100, 420), &files.join("Note/Garden plan.notes"), "17 2", "Garden plan, page 3").unwrap();
        store.keep(true, &written(500, 90), &files.join("Note/Diary.notes"), "3 0", "Diary, page 1").unwrap();
        fs::write(files.join(".locked"), "Note/Diary.note\n").unwrap();
        let first = today.with_day(1).unwrap();
        let weekly = store.add_event(&Form { place: "Church hall".into(), until: Some(today + TimeDelta::days(200)), ..form("Choir", &format!("{} 18:30", first + TimeDelta::days(1)), 90, Repeat::Weekly) }).unwrap();
        store.add_event(&form("Dentist", &format!("{today} 09:20"), 30, Repeat::Never)).unwrap();
        store.add_event(&form("Night train", &format!("{today} 22:10"), 600, Repeat::Never)).unwrap();
        let whole = |title: &str, from: i64, days: i64| Form { title: title.into(), day: true, start: (first + TimeDelta::days(from)).and_hms_opt(0, 0, 0).unwrap(), end: (first + TimeDelta::days(from + days - 1)).and_hms_opt(0, 0, 0).unwrap(), ..form("", "2026-01-01 00:00", 0, Repeat::Never) };
        store.add_event(&whole("Holiday by the lake", 10, 4)).unwrap();
        store.add_event(&whole("Grandmother's birthday", 11, 1)).unwrap();
        store.add_event(&form("Lunch", &format!("{} 12:00", first + TimeDelta::days(11)), 60, Repeat::Never)).unwrap();
        store.add_event(&form("Boat back", &format!("{} 16:45", first + TimeDelta::days(11)), 60, Repeat::Never)).unwrap();
        let feed = store.subscribe("Village", "https://calendar.example/secret/abc.ics").unwrap();
        let theirs = file(&format!("BEGIN:VEVENT\nUID:v\nSUMMARY:Council, open meeting\nLOCATION:Town hall\\, small room\nDESCRIPTION:On the new footbridge\\, the lamps by the pond and what to do about the geese.\\n\\nQuestions may be handed in before.\nDTSTART;TZID=Europe/Budapest:{}T190000\nDTEND;TZID=Europe/Budapest:{}T210000\nEND:VEVENT", today.format("%Y%m%d"), today.format("%Y%m%d")));
        store::write(&store.root.join("subscriptions").join(&feed).join("calendar.ics"), theirs.as_bytes(), 0o600).unwrap();
        fs::write(files.join("Village fair.ics"), &theirs).unwrap();
        let mut tablet = Tablet::of(folder, size, Page::Todos);
        let mut look = |act: app::Act, name: &str| {
            tablet.app.act(act);
            tablet.app.draw(&mut tablet.screen.canvas());
            tablet.shot(name);
        };
        use app::{Act, Ask, Date, Text};
        look(Act::Sheet(0), "todos");
        look(Act::Sheet(1), "todos-2");
        look(Act::Open(Page::Done), "done");
        look(Act::Tab(Page::Lists), "lists");
        look(Act::Tab(Page::Todo(picture.clone())), "todo");
        look(Act::Open(Page::Put(picture.clone())), "put");
        look(Act::Tab(Page::Date(Date::Due(picture.clone()), today)), "due");
        look(Act::Tab(Page::Write(Text::Todo(1))), "write");
        look(Act::Open(Page::Ink(Text::TodoText(picture.clone()))), "ink-again");
        look(Act::Open(Page::Ink(Text::Todo(1))), "ink");
        look(Act::Open(Page::Write(Text::Address)), "address");
        look(Act::Tab(Page::Calendar), "month");
        look(Act::Span(3), "three-days");
        look(Act::Span(7), "week");
        look(Act::Span(1), "day-view");
        look(Act::Span(0), "month-view");
        look(Act::Month(first + Months::new(1)), "month-next");
        look(Act::Tab(Page::Day(today)), "day");
        look(Act::Tab(Page::Day(first + TimeDelta::days(11))), "day-other");
        look(Act::Event(weekly.clone(), None), "event");
        look(Act::Ask(Ask::Event(weekly.clone(), Some(Utc::now()))), "event-delete");
        look(Act::Answer(0), "event");
        look(Act::Open(Page::Time(weekly.clone(), true)), "time");
        look(Act::Open(Page::Repeats(weekly.clone())), "repeats");
        look(Act::Open(Page::Date(Date::Until(weekly), today)), "until");
        look(Act::Tab(Page::Calendars), "calendars");
        look(Act::Open(Page::Feed(feed)), "feed");
        look(Act::Tab(Page::Import), "import");
        look(Act::Tab(Page::Digests), "digests");
        look(Act::Sheet(1), "digests-2");
        look(Act::Open(Page::Digest(digest)), "digest");
        let event = store_event(&tablet.folder.store(), today);
        tablet.app.act(app::Act::Tab(Page::Event(Box::new(event))));
        tablet.app.said = "It could not be saved. The storage may be full.".into();
        tablet.app.draw(&mut tablet.screen.canvas());
        tablet.shot("event-read");
    }
}

fn store_event(store: &Store, today: NaiveDate) -> store::Event {
    let mut store = Store::open(store.root.parent().unwrap(), &store.files);
    store.read_events();
    store.events(today, today + TimeDelta::days(1)).into_iter().find(|event| event.feed.is_some()).unwrap()
}

/// Something like three lines of writing: waves.
fn writing(w: usize, h: usize) -> Vec<u8> {
    let mut data = vec![255u8; w * h];
    let lines = (h / 150).max(1);
    for line in 0..lines {
        for step in 0..w * 8 {
            let t = step as f64 / 8.0;
            let (x, y) = (t + 9.0 * (t / 7.0).sin(), (line as f64 + 0.5) * (h / lines) as f64 + (h / lines) as f64 * 0.32 * (t / 13.0).sin() * (0.4 + 0.6 * (t / 61.0).sin().abs()));
            if (t / 97.0).sin() < 0.92 {
                for (dx, dy) in (0..5).flat_map(|dx| (0..5).map(move |dy| (dx, dy))) {
                    let (x, y) = (x as usize + dx, y as usize + dy);
                    if x < w && y < h {
                        data[y * w + x] = 0;
                    }
                }
            }
        }
    }
    [format!("P5\n{w} {h}\n255\n").into_bytes(), data].concat()
}
