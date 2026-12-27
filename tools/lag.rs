//! Dev tool: how long the screen takes to answer a touch.
//!
//!   lag X Y [TIMES]        (X Y in the touch sensor's own numbers)
//!
//! Plays a finger tap into the touchscreen and watches the regulator that powers the panel,
//! which the screen driver switches on when it starts to draw and off when it is done. Prints,
//! for each tap, the milliseconds until drawing began and until the panel was at rest again.
//! Between taps it waits for the panel to rest, so every number is a fresh start.
use std::{
    fs::{self, OpenOptions},
    io::Write,
    thread::sleep,
    time::{Duration, Instant},
};

/// Whether the panel's rails have a user besides the driver's standing claim.
fn drawing() -> bool {
    let summary = fs::read_to_string("/sys/kernel/debug/regulator/regulator_summary").expect("no regulator summary (is debugfs mounted?)");
    let line = summary.lines().find(|line| line.trim_start().starts_with("eink_rails")).expect("no regulator called eink_rails");
    line.split_whitespace().nth(1).and_then(|count| count.parse::<u32>().ok()).expect("no count") > 1
}

fn main() {
    let numbers: Vec<i32> = std::env::args().skip(1).map(|word| word.parse().expect("usage: lag X Y [TIMES]")).collect();
    let (x, y, times) = (numbers[0], numbers[1], numbers.get(2).copied().unwrap_or(5));
    let touch = fs::read_dir("/sys/class/input").unwrap().flatten().find(|entry| fs::read_to_string(entry.path().join("device/name")).is_ok_and(|name| name.trim() == "Nomad touchscreen") && entry.file_name().to_string_lossy().starts_with("event"));
    let mut device = OpenOptions::new().write(true).open(format!("/dev/input/{}", touch.expect("no touchscreen").file_name().to_string_lossy())).unwrap();
    let mut report = |events: &[(u16, u16, i32)]| {
        for &(kind, code, value) in events.iter().chain(&[(0, 0, 0)]) {
            let mut event = [0u8; 24];
            event[16..18].copy_from_slice(&kind.to_le_bytes());
            event[18..20].copy_from_slice(&code.to_le_bytes());
            event[20..24].copy_from_slice(&value.to_le_bytes());
            device.write_all(&event).unwrap();
        }
    };
    let (mut began, mut rested) = (Vec::new(), Vec::new());
    for _ in 0..times {
        while drawing() {
            sleep(Duration::from_millis(20));
        }
        sleep(Duration::from_millis(1500));
        let start = Instant::now();
        report(&[(3, 0x2f, 0), (3, 0x39, 77), (3, 0x35, x), (3, 0x36, y), (1, 0x14a, 1)]);
        let (mut begin, mut lifted) = (None, false);
        let rest = loop {
            let (now, on) = (start.elapsed(), drawing());
            if !lifted && now > Duration::from_millis(60) {
                report(&[(3, 0x2f, 0), (3, 0x39, -1), (1, 0x14a, 0)]);
                lifted = true;
            }
            match (begin, on) {
                (None, true) => begin = Some(now),
                (Some(_), false) => break Some(now),
                _ if now > Duration::from_secs(5) => break None,
                _ => {}
            }
        };
        match (begin, rest) {
            (Some(begin), Some(rest)) => {
                println!("began after {} ms, at rest after {} ms", begin.as_millis(), rest.as_millis());
                began.push(begin.as_millis());
                rested.push(rest.as_millis());
            }
            _ => println!("the screen did not answer within 5 s"),
        }
    }
    began.sort();
    rested.sort();
    if let (Some(a), Some(b)) = (began.get(began.len() / 2), rested.get(rested.len() / 2)) {
        println!("median: began after {a} ms, at rest after {b} ms");
    }
}
