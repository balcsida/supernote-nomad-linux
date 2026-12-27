// SPDX-License-Identifier: GPL-2.0
//! Turns touches on the Supernote Nomad's two side strips into swipes.
//!
//! Reads the strip sensor's input device (kernel driver cyttsp5, multitouch protocol B) and
//! prints one line per swipe: `left up`, `left down`, `right up` or `right down`. What a swipe
//! does is up to whoever reads those lines:
//!
//!     strip-swipe /dev/input/event0 | while read side direction; do ...; done
//!
//! With `--keys` after the device it also makes a keyboard of its own ("Nomad strip keys", needs
//! /dev/uinput) and presses F13 (left up), F14 (left down), F15 (right up) or F16 (right down) on
//! it: a compositor hands key presses to the program in front, and to that one alone. `sleepd` presses
//! two more on it, KEY_SLEEP and KEY_WAKEUP.
//!
//! Build (no dependencies) and test:
//!
//!     rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld strip_swipe.rs
//!     rustc --edition 2021 --test strip_swipe.rs && ./strip_swipe

use std::{
    env,
    ffi::{c_int, c_ulong},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::fd::AsRawFd,
    process::ExitCode,
};

extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
}

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
/// The key each swipe presses: F13 to F16, which no keyboard on a desk sends.
const KEYS: [(&str, &str, u16); 4] = [("left", "up", 183), ("left", "down", 184), ("right", "up", 185), ("right", "down", 186)];
/// The keys `sleepd` presses here: KEY_SLEEP, KEY_WAKEUP.
const SLEEPD_KEYS: [u16; 2] = [142, 143];
const EV_ABS: u16 = 3;
const ABS_MT_SLOT: u16 = 0x2f;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;

/// Bytes of a `struct input_event` on 64-bit Linux: two 64-bit time fields, type, code, value.
const EVENT: usize = 24;

// The sensor reports 80 x 240 positions. Measured on the tablet: the left strip is x = 50, the
// right one x = 10, and y runs from 0 at the bottom to 239 at the top.
const SPLIT_X: i32 = 30;
/// A quarter of a strip: less is a resting hand, not a swipe.
const MIN_TRAVEL: i32 = 60;

/// The driver's limit of touches it tells apart.
const SLOTS: usize = 32;

#[derive(Clone, Copy, Default)]
struct Finger {
    x: i32,
    y: i32,
    /// Where the touch began; `None` while the finger is up.
    start_y: Option<i32>,
    /// Touch began in the report that is still coming in.
    fresh: bool,
}

#[derive(Default)]
struct Strips {
    fingers: [Finger; SLOTS],
    slot: usize,
}

impl Strips {
    /// Takes one input event and returns the swipe it completes, if any, as (side, direction).
    fn event(&mut self, kind: u16, code: u16, value: i32) -> Option<(&'static str, &'static str)> {
        if kind == EV_SYN {
            // The kernel leaves out a position that did not change since the slot's last
            // touch, so a new touch's start is only known when its first report is complete.
            for f in self.fingers.iter_mut().filter(|f| f.fresh) {
                (f.start_y, f.fresh) = (Some(f.y), false);
            }
            return None;
        }
        if kind != EV_ABS {
            return None;
        }
        if code == ABS_MT_SLOT {
            self.slot = value as usize;
            return None;
        }
        let f = self.fingers.get_mut(self.slot)?;
        match code {
            ABS_MT_POSITION_X => f.x = value,
            ABS_MT_POSITION_Y => f.y = value,
            ABS_MT_TRACKING_ID if value >= 0 => f.fresh = true,
            ABS_MT_TRACKING_ID => {
                f.fresh = false;
                let travel = f.y - f.start_y.take()?;
                if travel.abs() >= MIN_TRAVEL {
                    let side = if f.x < SPLIT_X { "right" } else { "left" };
                    return Some((side, if travel > 0 { "up" } else { "down" }));
                }
            }
            _ => {}
        }
        None
    }
}

fn packed(kind: u16, code: u16, value: i32) -> [u8; EVENT] {
    let mut event = [0u8; EVENT];
    event[16..18].copy_from_slice(&kind.to_ne_bytes());
    event[18..20].copy_from_slice(&code.to_ne_bytes());
    event[20..].copy_from_slice(&value.to_ne_bytes());
    event
}

/// Makes the keyboard that the swipes are pressed on.
fn keyboard() -> io::Result<File> {
    let mut pad = OpenOptions::new().write(true).open("/dev/uinput")?;
    let fd = pad.as_raw_fd();
    // SAFETY: Requests of linux/uinput.h that take a number or nothing, on a file that stays open.
    let ask = |request: c_ulong, value: c_int| if unsafe { ioctl(fd, request, value) } < 0 { Err(io::Error::last_os_error()) } else { Ok(()) };
    ask(0x4004_5564, EV_KEY as c_int)?; // UI_SET_EVBIT
    for key in KEYS.map(|(.., key)| key).into_iter().chain(SLEEPD_KEYS) {
        ask(0x4004_5565, key as c_int)?; // UI_SET_KEYBIT
    }
    // struct uinput_user_dev: 80 bytes of name, then ids and limits, which all stay nought.
    let mut about = [0u8; 1116];
    about[..16].copy_from_slice(b"Nomad strip keys");
    pad.write_all(&about)?;
    ask(0x5501, 0)?; // UI_DEV_CREATE
    Ok(pad)
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let (path, keys) = match &args[..] {
        [path] => (path, false),
        [path, keys] if keys == "--keys" => (path, true),
        _ => {
            eprintln!("usage: strip-swipe /dev/input/eventN [--keys]");
            return ExitCode::from(2);
        }
    };
    // Without the keyboard the lines are still printed.
    let mut pad = keys.then(keyboard).and_then(|pad| pad.map_err(|e| eprintln!("strip-swipe: no keyboard for the swipes: {e}")).ok());
    let mut device = match File::open(path) {
        Ok(file) => file,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut strips = Strips::default();
    let mut event = [0u8; EVENT];
    while device.read_exact(&mut event).is_ok() {
        let kind = u16::from_ne_bytes([event[16], event[17]]);
        let code = u16::from_ne_bytes([event[18], event[19]]);
        let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
        if let Some((side, direction)) = strips.event(kind, code, value) {
            if let (Some(pad), Some(&(.., key))) = (&mut pad, KEYS.iter().find(|key| (key.0, key.1) == (side, direction))) {
                // Down and up at once: a swipe is over when it is known.
                let _ = [(EV_KEY, key, 1), (EV_SYN, 0, 0), (EV_KEY, key, 0), (EV_SYN, 0, 0)].iter().try_for_each(|&(kind, code, value)| pad.write_all(&packed(kind, code, value)));
            }
            if writeln!(io::stdout(), "{side} {direction}").is_err() {
                break;
            }
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds whole reports; each ends with the kernel's SYN_REPORT.
    fn swipes(reports: &[&[(u16, i32)]]) -> Vec<(&'static str, &'static str)> {
        let mut strips = Strips::default();
        let mut found = Vec::new();
        for report in reports {
            for &(code, value) in *report {
                found.extend(strips.event(EV_ABS, code, value));
            }
            found.extend(strips.event(EV_SYN, 0, 0));
        }
        found
    }

    const X: u16 = ABS_MT_POSITION_X;
    const Y: u16 = ABS_MT_POSITION_Y;
    const ID: u16 = ABS_MT_TRACKING_ID;

    #[test]
    fn sides_and_directions() {
        // As recorded on the tablet: left strip upwards, then right strip downwards.
        let found = swipes(&[
            &[(ID, 1), (X, 50), (Y, 0)],
            &[(Y, 120)],
            &[(Y, 239)],
            &[(ID, -1)],
            &[(ID, 2), (X, 10)], // y is still 239 and is not sent again
            &[(Y, 100)],
            &[(Y, 0)],
            &[(ID, -1)],
        ]);
        assert_eq!(found, [("left", "up"), ("right", "down")]);
    }

    #[test]
    fn resting_hand_is_no_swipe() {
        assert!(swipes(&[&[(ID, 1), (X, 50), (Y, 100)], &[(Y, 130)], &[(ID, -1)]]).is_empty());
    }

    #[test]
    fn two_fingers_and_strays() {
        let found = swipes(&[
            &[(ABS_MT_SLOT, 0), (ID, 1), (X, 50), (Y, 200), (ABS_MT_SLOT, 1), (ID, 2), (X, 10), (Y, 20)],
            &[(ABS_MT_SLOT, 0), (Y, 100), (ABS_MT_SLOT, 1), (Y, 150)],
            &[(ABS_MT_SLOT, 0), (ID, -1)],
            &[(ABS_MT_SLOT, 1), (ID, -1)],
            &[(ID, -1)],                 // a lift without a touch
            &[(ABS_MT_SLOT, 99), (Y, 5)], // a slot that does not exist
            &[(ABS_MT_SLOT, -1), (ID, -1)],
        ]);
        assert_eq!(found, [("left", "down"), ("right", "up")]);
    }
}
