// SPDX-License-Identifier: Apache-2.0
//! Time zones. The tablet's system has no time zone files, but its C library understands a
//! zone's rule when it is spelled out in the `TZ` variable ("CET-1CEST,M3.5.0,M10.5.0/3": an
//! hour ahead of UTC, summer time from the last Sunday of March to the last of October). So
//! a zone here is a name and its rule, as the time zone database (2026) gives it.
// shortcut: a zone whose rule changes needs a new table; read the rules from the tzdata
// package instead once the system installs it.

pub const ZONES: [(&str, &str); 58] = [
    ("UTC", "UTC0"),
    ("Europe/London", "GMT0BST,M3.5.0/1,M10.5.0"),
    ("Europe/Lisbon", "WET0WEST,M3.5.0/1,M10.5.0"),
    ("Europe/Budapest", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Berlin", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Paris", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Madrid", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Rome", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Amsterdam", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Vienna", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Warsaw", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Stockholm", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Zurich", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Prague", "CET-1CEST,M3.5.0,M10.5.0/3"),
    ("Europe/Helsinki", "EET-2EEST,M3.5.0/3,M10.5.0/4"),
    ("Europe/Athens", "EET-2EEST,M3.5.0/3,M10.5.0/4"),
    ("Europe/Kyiv", "EET-2EEST,M3.5.0/3,M10.5.0/4"),
    ("Europe/Bucharest", "EET-2EEST,M3.5.0/3,M10.5.0/4"),
    ("Europe/Istanbul", "<+03>-3"),
    ("Europe/Moscow", "MSK-3"),
    ("Africa/Cairo", "EET-2EEST,M4.5.5/0,M10.5.4/24"),
    ("Africa/Johannesburg", "SAST-2"),
    ("Africa/Lagos", "WAT-1"),
    ("Africa/Nairobi", "EAT-3"),
    ("Asia/Dubai", "<+04>-4"),
    ("Asia/Tehran", "<+0330>-3:30"),
    ("Asia/Karachi", "PKT-5"),
    ("Asia/Kolkata", "IST-5:30"),
    ("Asia/Dhaka", "<+06>-6"),
    ("Asia/Bangkok", "<+07>-7"),
    ("Asia/Jakarta", "WIB-7"),
    ("Asia/Shanghai", "CST-8"),
    ("Asia/Hong_Kong", "HKT-8"),
    ("Asia/Singapore", "<+08>-8"),
    ("Asia/Manila", "PST-8"),
    ("Asia/Tokyo", "JST-9"),
    ("Asia/Seoul", "KST-9"),
    ("Asia/Jerusalem", "IST-2IDT,M3.4.4/26,M10.5.0"),
    ("Australia/Perth", "AWST-8"),
    ("Australia/Adelaide", "ACST-9:30ACDT,M10.1.0,M4.1.0/3"),
    ("Australia/Brisbane", "AEST-10"),
    ("Australia/Sydney", "AEST-10AEDT,M10.1.0,M4.1.0/3"),
    ("Pacific/Auckland", "NZST-12NZDT,M9.5.0,M4.1.0/3"),
    ("Pacific/Honolulu", "HST10"),
    ("America/Anchorage", "AKST9AKDT,M3.2.0,M11.1.0"),
    ("America/Los_Angeles", "PST8PDT,M3.2.0,M11.1.0"),
    ("America/Phoenix", "MST7"),
    ("America/Denver", "MST7MDT,M3.2.0,M11.1.0"),
    ("America/Chicago", "CST6CDT,M3.2.0,M11.1.0"),
    ("America/Mexico_City", "CST6"),
    ("America/New_York", "EST5EDT,M3.2.0,M11.1.0"),
    ("America/Toronto", "EST5EDT,M3.2.0,M11.1.0"),
    ("America/Bogota", "<-05>5"),
    ("America/Halifax", "AST4ADT,M3.2.0,M11.1.0"),
    ("America/St_Johns", "NST3:30NDT,M3.2.0,M11.1.0"),
    ("America/Sao_Paulo", "<-03>3"),
    ("America/Argentina/Buenos_Aires", "<-03>3"),
    ("America/Santiago", "<-04>4<-03>,M9.1.6/24,M4.1.6/24"),
];

/// The rule of the zone called `name`; UTC's if there is none of that name.
pub fn rule(name: &str) -> &'static str {
    ZONES.iter().find(|(zone, _)| *zone == name).map_or("UTC0", |(_, rule)| rule)
}

/// The zone's place as people say it, and the part of the world it is in: "America/New_York"
/// is "New York" in "America".
pub fn place(name: &str) -> (String, &str) {
    let (region, city) = (name.split('/').next().filter(|_| name.contains('/')).unwrap_or(""), name.rsplit('/').next().unwrap_or(name));
    (city.replace('_', " "), region)
}

#[test]
fn rules_are_the_databases() {
    assert_eq!((place("America/Argentina/Buenos_Aires"), place("UTC")), (("Buenos Aires".to_string(), "America"), ("UTC".to_string(), "")));
    assert_eq!((rule("Europe/Budapest"), rule("Asia/Kolkata"), rule("Nowhere")), ("CET-1CEST,M3.5.0,M10.5.0/3", "IST-5:30", "UTC0"));
    // No name twice, and nothing in a rule that a line of a file or a shell could trip on.
    assert!(ZONES.iter().enumerate().all(|(i, (name, _))| ZONES[..i].iter().all(|(other, _)| other != name)));
    assert!(ZONES.iter().all(|(_, rule)| rule.chars().all(|c| c.is_ascii_alphanumeric() || "<>+-,./:".contains(c))));
    // Where this computer has the database, every rule is the last line of the zone's file there.
    for (name, rule) in ZONES {
        if let Ok(file) = std::fs::read(format!("/usr/share/zoneinfo/{name}")) {
            assert_eq!(String::from_utf8_lossy(&file).trim_end().rsplit('\n').next(), Some(rule), "{name}");
        }
    }
}
