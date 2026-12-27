// SPDX-License-Identifier: Apache-2.0
//! The clock on the wall: the day and time where the tablet is, and the short words for when
//! a file was last changed. Everything but `now` and `offset` is plain arithmetic on "local
//! seconds" (seconds since 1970 plus the zone's offset), so that it can be tested.

use std::ffi::{c_char, c_int, c_long};
use std::time::{SystemTime, UNIX_EPOCH};

const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The C library's broken-down time; only `gmtoff` is read.
#[repr(C)]
struct Tm {
    fields: [c_int; 9],
    gmtoff: c_long,
    zone: *const c_char,
}

extern "C" {
    fn localtime_r(time: *const i64, tm: *mut Tm) -> *mut Tm;
}

/// Seconds since 1970.
pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64)
}

/// How many seconds the tablet's zone is ahead of UTC at that moment: the desktop exports the
/// zone's rule as `TZ`, and the C library knows how to read it.
pub fn offset(unix: i64) -> i64 {
    let mut tm = Tm { fields: [0; 9], gmtoff: 0, zone: std::ptr::null() };
    // SAFETY: Both point at values of the types the C library expects, alive for the call.
    if unsafe { localtime_r(&unix, &mut tm) }.is_null() {
        return 0;
    }
    tm.gmtoff as i64
}

/// Year, month (1 to 12), day, day of the week (0 is Monday), hour and minute of local seconds.
pub fn civil(local: i64) -> (i64, usize, i64, usize, i64, i64) {
    let (days, rest) = (local.div_euclid(86400), local.rem_euclid(86400));
    // Days to a date, counting from 1 March of year 0 so that the leap day comes last.
    let z = days + 719_468;
    let (era, day_of_era) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let (day, month) = (day_of_year - (153 * shifted + 2) / 5 + 1, if shifted < 10 { shifted + 3 } else { shifted - 9 });
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month as usize, day, (days + 3).rem_euclid(7) as usize, rest / 3600, rest % 3600 / 60)
}

/// "Fri 25 Dec · 14:32": the day and time as the shutter shows them.
pub fn clock(local: i64) -> String {
    let (_, month, day, weekday, hour, minute) = civil(local);
    format!("{} {day} {} · {hour:02}:{minute:02}", DAYS[weekday], MONTHS[month - 1])
}

/// When something happened, as short as it can be said `now`: "14:32" if that was today,
/// "12 Dec" this year, "12 Dec 2025" before.
pub fn short(then: i64, now: i64) -> String {
    let ((year, month, day, _, hour, minute), today) = (civil(then), civil(now));
    match (year == today.0, month == today.1 && day == today.2) {
        (true, true) => format!("{hour:02}:{minute:02}"),
        (true, false) => format!("{day} {}", MONTHS[month - 1]),
        _ => format!("{day} {} {year}", MONTHS[month - 1]),
    }
}

/// The small line under a file's name: "Today 14:32", "12 Dec".
pub fn stamp(then: i64, now: i64) -> String {
    let short = short(then, now);
    if short.contains(':') { format!("Today {short}") } else { short }
}

#[test]
fn days_times_and_short_words_for_them() {
    // Friday 25 December 2026, 14:32 local.
    let now = 1_798_205_520 + 3600;
    assert_eq!(clock(now), "Fri 25 Dec · 14:32");
    assert_eq!((clock(0), clock(1_709_251_140), clock(1_709_251_140 + 60)), ("Thu 1 Jan · 00:00".into(), "Thu 29 Feb · 23:59".into(), "Fri 1 Mar · 00:00".into()));
    assert_eq!(civil(1_797_066_300), (2026, 12, 12, 5, 9, 5));
    assert_eq!(stamp(now - 12 * 60, now), "Today 14:20");
    assert_eq!(stamp(now - 14 * 3600 - 32 * 60, now), "Today 00:00");
    assert_eq!(stamp(now - 14 * 3600 - 33 * 60, now), "24 Dec");
    assert_eq!((stamp(1_797_066_300, now), stamp(1_765_530_300, now)), ("12 Dec".into(), "12 Dec 2025".into()));
    // The zone the desktop exports is read by the C library; UTC has no offset.
    assert_eq!(offset(0) % 900, 0);
    assert!(self::now() > 1_700_000_000);
}
