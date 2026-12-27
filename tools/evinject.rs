//! Dev tool: plays input events into a device as if its hardware had sent them, to test the
//! screen with pen strokes nobody has to draw.
//!
//!   evinject /dev/input/eventN < script
//!
//! Script lines are "TYPE CODE VALUE" (decimal or 0x hex; "0 0 0" ends a report) or
//! "sleep MILLISECONDS".
use std::{
    fs::OpenOptions,
    io::{BufRead, Write},
    time::Duration,
};

fn main() {
    let path = std::env::args().nth(1).expect("usage: evinject /dev/input/eventN < script");
    let mut device = OpenOptions::new().write(true).open(path).expect("cannot open the device");
    let number = |s: &str| {
        s.strip_prefix("0x").map_or_else(|| s.parse(), |hex| i64::from_str_radix(hex, 16)).expect("not a number")
    };
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        match line.split_whitespace().collect::<Vec<_>>()[..] {
            [] => {}
            ["sleep", ms] => std::thread::sleep(Duration::from_millis(number(ms) as u64)),
            [kind, code, value] => {
                // struct input_event on a 64-bit kernel: 16 bytes of time (ignored when written),
                // then type, code and value.
                let mut event = [0u8; 24];
                event[16..18].copy_from_slice(&(number(kind) as u16).to_le_bytes());
                event[18..20].copy_from_slice(&(number(code) as u16).to_le_bytes());
                event[20..24].copy_from_slice(&(number(value) as i32).to_le_bytes());
                device.write_all(&event).expect("cannot write to the device");
            }
            _ => panic!("bad line: {line}"),
        }
    }
}
