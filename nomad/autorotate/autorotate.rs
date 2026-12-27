// SPDX-License-Identifier: GPL-2.0
//! Turns the Supernote Nomad's screen the way the tablet is held.
//!
//! The tablet has a MEMSIC MXC6655XA acceleration sensor on I2C bus 4 at address 0x15 (no
//! gyroscope). While `auto_rotate=on` stands in Settings' file this reads it twice a second and,
//! when the tablet has been held another way up for two readings, tells the compositor:
//!
//!     autorotate [OUTPUT]        (sway's name of the screen, DPI-1 if not given)
//!
//! Lying flat, or held between two ways, the screen stays as it is. So does a way chosen by
//! hand, in Settings or with the notebook's button, until the tablet is turned again.
//! `/tmp/autorotate` exists while this runs and has found the sensor: Settings offers its switch
//! only then.
//!
//! Build (no dependencies) and test:
//!
//!     rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld autorotate.rs
//!     rustc --edition 2021 --test autorotate.rs && ./autorotate
// shortcut: reads the chip itself through /dev/i2c-4 and asks it twice a second. A kernel driver
// (mainline has drivers/iio/accel/mxc4005.c, in C) and the chip's own "turned" interrupt when
// another program needs the sensor or the asking shows in the battery's hours.

use std::{env, fs, fs::File, os::fd::AsRawFd, process::Command, thread::sleep, time::Duration};

const BUS: &str = "/dev/i2c-4";
const CHIP: u16 = 0x15;
/// Registers: the three readings (two bytes each, high first), the mode, the chip's name.
const XOUT: u8 = 0x03;
const CONTROL: u8 = 0x0d;
const DEVICE_ID: u8 = 0x0e;
/// One g at the range the chip starts with (2 g over 12 bits).
const G: i32 = 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Portrait,
    Landscape,
    PortraitDown,
    LandscapeDown,
}

impl Way {
    /// sway's word for it. The panel itself is a landscape one: upright is a turn.
    fn transform(self) -> &'static str {
        match self {
            Way::Portrait => "270",
            Way::Landscape => "normal",
            Way::PortraitDown => "90",
            Way::LandscapeDown => "180",
        }
    }
}

/// Which edge is up, from the pull along the chip's x and y: none while the tablet lies flatter
/// than 30 degrees or is held nearer than 27 degrees to a diagonal.
// The chip's axes against the screen are taken from the stock system's description of the
// board ("layout 7": x and z the other way round) and Android's portrait: its y points to the
// top of the upright screen, its x to that screen's left.
fn held(x: i32, y: i32) -> Option<Way> {
    let (major, minor) = (x.abs().max(y.abs()), x.abs().min(y.abs()));
    if major < G / 2 || major < 2 * minor {
        return None;
    }
    Some(match (y.abs() > x.abs(), x > 0, y > 0) {
        (true, _, true) => Way::Portrait,
        (true, _, false) => Way::PortraitDown,
        (false, false, _) => Way::Landscape,
        (false, true, _) => Way::LandscapeDown,
    })
}

/// The chip's six bytes as x, y and z: twelve bits each, at the top of two bytes.
fn reading(raw: [u8; 6]) -> (i32, i32, i32) {
    let axis = |n: usize| (i16::from_be_bytes([raw[n], raw[n + 1]]) >> 4) as i32;
    (axis(0), axis(2), axis(4))
}

/// Whether the last `auto_rotate=` line of Settings' file says on.
fn wanted(settings: &str) -> bool {
    settings.lines().filter_map(|line| line.strip_prefix("auto_rotate=")).last().map(str::trim) == Some("on")
}

#[repr(C)]
struct Msg {
    addr: u16,
    flags: u16,
    len: u16,
    buf: *mut u8,
}

#[repr(C)]
struct Rdwr {
    msgs: *mut Msg,
    n: u32,
}

extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
}

/// One transaction with the chip: writes `out`, then reads `into` if it is not empty.
fn transfer(bus: &File, out: &mut [u8], into: &mut [u8]) -> bool {
    let mut msgs = [Msg { addr: CHIP, flags: 0, len: out.len() as u16, buf: out.as_mut_ptr() }, Msg { addr: CHIP, flags: 1, len: into.len() as u16, buf: into.as_mut_ptr() }];
    let n = if into.is_empty() { 1 } else { 2 };
    let mut both = Rdwr { msgs: msgs.as_mut_ptr(), n };
    // SAFETY: I2C_RDWR reads `n` messages, whose buffers live until it returns.
    unsafe { ioctl(bus.as_raw_fd(), 0x0707, &mut both) == n as i32 }
}

fn main() {
    let output = env::args().nth(1).unwrap_or("DPI-1".into());
    let settings = env::var("NOMAD_STATE").unwrap_or("/cache/mainline/settings".into()) + "/settings.txt";
    let bus = match fs::OpenOptions::new().read(true).write(true).open(BUS) {
        Ok(bus) => bus,
        Err(e) => return eprintln!("autorotate: {BUS}: {e}"),
    };
    let mut name = [0];
    if !transfer(&bus, &mut [DEVICE_ID], &mut name) {
        return eprintln!("autorotate: no sensor answers on {BUS} at {CHIP:#x}");
    }
    let _ = fs::write("/tmp/autorotate", format!("sensor {:#x}\n", name[0]));
    // What the screen was last turned to by this program, and what the reading before said.
    let (mut shown, mut seen, mut on) = (None, None, false);
    loop {
        sleep(Duration::from_millis(500));
        let was = on;
        on = fs::read_to_string(&settings).is_ok_and(|text| wanted(&text));
        if !on {
            (shown, seen) = (None, None);
            sleep(Duration::from_millis(1500));
            continue;
        }
        if !was {
            // Measuring, at 2 g, whatever ran before left the chip in (it can be put to sleep).
            transfer(&bus, &mut [CONTROL, 0], &mut []);
        }
        let mut raw = [0; 6];
        if !transfer(&bus, &mut [XOUT], &mut raw) {
            continue;
        }
        let (x, y, _) = reading(raw);
        let now = held(x, y);
        if let (Some(way), true) = (now, now == seen && now != shown) {
            match Command::new("swaymsg").args(["output", &output, "transform", way.transform()]).output() {
                Ok(done) if done.status.success() => shown = now,
                other => eprintln!("autorotate: the screen was not turned: {other:?}"),
            }
        }
        seen = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edge_that_is_up() {
        // As read on the tablet lying on a desk: nothing to say.
        assert_eq!(reading([0xff, 0x00, 0xff, 0x90, 0xb1, 0x20]), (-16, -7, -1262));
        assert_eq!(held(-16, -7), None);
        // Held up each way, a little askew; and leaning back by 60 degrees it still counts.
        assert_eq!([held(90, 1000), held(-80, -990), held(-1000, 60), held(1010, -100)], [Some(Way::Portrait), Some(Way::PortraitDown), Some(Way::Landscape), Some(Way::LandscapeDown)]);
        assert_eq!(held(0, 520), Some(Way::Portrait));
        // Flatter than that, or on a corner: as it was.
        assert_eq!([held(0, 500), held(700, 700), held(-600, 400)], [None; 3]);
        assert_eq!([Way::Portrait, Way::Landscape, Way::PortraitDown, Way::LandscapeDown].map(Way::transform), ["270", "normal", "90", "180"]);
    }

    #[test]
    fn the_switch_in_settings() {
        assert!(wanted("wifi=on\nauto_rotate=off\nauto_rotate=on\n") && wanted("auto_rotate=on"));
        assert!(!wanted("") && !wanted("auto_rotate=on\nauto_rotate=off\n") && !wanted("rotation=portrait\n"));
    }
}
