// SPDX-License-Identifier: GPL-2.0
//! The part of the "PIP" protocol of Cypress/Parade TrueTouch controllers a touch driver needs.
//!
//! Only decoding, no I/O, and nothing but `core`, so it is tested on a PC:
//!
//!     rustc --edition 2021 --test pip.rs && ./pip
//!     PIP_TRACE=../../logs/stage7-strips/i2c-trace-before-fix.txt ./pip   # replays a recording
//!
//! Layouts follow the kernel's C driver, drivers/input/touchscreen/cyttsp5.c.

/// Longest message the controller sends.
pub(crate) const MAX_MESSAGE: usize = 512;
/// Most touch ids the protocol tells apart (5 bits).
pub(crate) const MAX_IDS: usize = 32;

/// Asks for the HID descriptor (register 1), which is `HID_DESCRIPTOR_SIZE` bytes long.
/// Bootloader and application both answer; see [`in_bootloader`].
pub(crate) const GET_HID_DESCRIPTOR: [u8; 2] = [0x01, 0x00];
pub(crate) const HID_DESCRIPTOR_SIZE: usize = 32;

/// Who sent this message, if it is a HID descriptor: the bootloader (`true`) or the touch
/// application. They sign with different report ids.
pub(crate) fn in_bootloader(message: &[u8]) -> Option<bool> {
    match message {
        [_, _, 0xff, ..] if message.len() == HID_DESCRIPTOR_SIZE => Some(true),
        [_, _, 0xf7, ..] if message.len() == HID_DESCRIPTOR_SIZE => Some(false),
        _ => None,
    }
}
/// Tells the bootloader to start the touch application. The application then announces itself
/// with a [`Message::Reset`]. Output register 4, then the command with its checksum.
pub(crate) const LAUNCH_APPLICATION: [u8; 13] =
    [0x04, 0x00, 0x0b, 0x00, 0x40, 0x00, 0x01, 0x3b, 0x00, 0x00, 0x20, 0xc7, 0x17];
/// Asks the application for the panel's properties; answered with a [`Message::Response`].
pub(crate) const GET_SYSINFO: [u8; 7] = [0x04, 0x00, 0x05, 0x00, 0x2f, 0x00, 0x02];
const SYSINFO_COMMAND: u8 = 0x02;

const TOUCH_REPORT: u8 = 0x01;
const APP_RESPONSE: u8 = 0x1f;
const TOUCH_HEADER: usize = 7;
const TOUCH_RECORD: usize = 10;

/// Total length of the message that starts with these two bytes, the two bytes included.
pub(crate) fn length(start: [u8; 2]) -> usize {
    match u16::from_le_bytes(start) {
        // Since protocol version 1.7 this is how "nothing to say" looks; the low byte is noise.
        0xff00.. => 2,
        length => length as usize,
    }
}

/// One message as read from the input register.
pub(crate) enum Message<'a> {
    /// The controller (bootloader or application) has just started.
    Reset,
    /// Nothing to say.
    Empty,
    /// Fingers on the sensor; none in it means the last one has left.
    Touches(Touches<'a>),
    /// The answer to a command, whole.
    Response(&'a [u8]),
    /// Anything else, whole: the HID descriptor, buttons, bootloader answers.
    Other(&'a [u8]),
}

impl<'a> Message<'a> {
    /// Decodes `data`, which starts with the length; `None` if it is cut short or inconsistent.
    pub(crate) fn new(data: &'a [u8]) -> Option<Self> {
        let message = data.get(..length([*data.first()?, *data.get(1)?]))?;
        Some(match message {
            [] => Self::Reset,
            [_, _] => Self::Empty,
            [_, _, TOUCH_REPORT, ..] => {
                // Low five bits: how many records follow the header.
                let count = (message.get(5)? & 0x1f) as usize;
                Self::Touches(Touches(message.get(TOUCH_HEADER..TOUCH_HEADER + count * TOUCH_RECORD)?))
            }
            [_, _, APP_RESPONSE, ..] => Self::Response(message),
            _ => Self::Other(message),
        })
    }
}

/// One finger in a touch report.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) struct Touch {
    /// Stays the same from touch-down to lift-off; below [`MAX_IDS`].
    pub(crate) id: usize,
    /// False in the report that says this finger has left.
    pub(crate) down: bool,
    pub(crate) x: u16,
    pub(crate) y: u16,
    pub(crate) pressure: u8,
}

/// The fingers of one touch report.
pub(crate) struct Touches<'a>(&'a [u8]);

impl Iterator for Touches<'_> {
    type Item = Touch;

    fn next(&mut self) -> Option<Touch> {
        let (r, rest) = self.0.split_first_chunk::<TOUCH_RECORD>()?;
        self.0 = rest;
        Some(Touch {
            id: (r[1] & 0x1f) as usize,
            down: r[1] & 0x80 != 0,
            x: u16::from_le_bytes([r[2], r[3]]),
            y: u16::from_le_bytes([r[4], r[5]]),
            pressure: r[6],
        })
    }
}

/// How the sensor sits behind the screen, as the device tree's touchscreen-* properties say.
#[derive(Clone, Copy, Default)]
pub(crate) struct Orientation {
    pub(crate) invert_x: bool,
    pub(crate) invert_y: bool,
    pub(crate) swap: bool,
}

impl Orientation {
    /// Positions along x and y as reported, from the sensor's own.
    pub(crate) fn size(self, res_x: u16, res_y: u16) -> (u16, u16) {
        if self.swap { (res_y, res_x) } else { (res_x, res_y) }
    }

    /// A sensor position as reported. Inversion comes before the swap, as in the kernel's
    /// touchscreen_report_pos().
    pub(crate) fn apply(self, (x, y): (u16, u16), (res_x, res_y): (u16, u16)) -> (u16, u16) {
        let flip = |on: bool, value: u16, res: u16| if on { res.saturating_sub(1).saturating_sub(value) } else { value };
        let (x, y) = (flip(self.invert_x, x, res_x), flip(self.invert_y, y, res_y));
        if self.swap { (y, x) } else { (x, y) }
    }
}

/// What the controller says about its panel.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Sysinfo {
    /// Positions along x and y; coordinates run from 0 to one less.
    pub(crate) res_x: u16,
    pub(crate) res_y: u16,
    pub(crate) max_pressure: u16,
    pub(crate) max_touches: u8,
}

impl Sysinfo {
    /// Decodes the response to [`GET_SYSINFO`]; `None` if `response` is not one.
    pub(crate) fn new(response: &[u8]) -> Option<Self> {
        // Bit 7 of the command code alternates between responses.
        if response.get(4)? & 0x7f != SYSINFO_COMMAND {
            return None;
        }
        // "Sensing configuration data": electrodes (2 bytes), physical size (4), then these.
        let s = response.get(33..51)?;
        Some(Self {
            res_x: u16::from_le_bytes([s[6], s[7]]),
            res_y: u16::from_le_bytes([s[8], s[9]]),
            max_pressure: u16::from_le_bytes([s[10], s[11]]),
            max_touches: s[17],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        text.split('-').map(|byte| u8::from_str_radix(byte, 16).unwrap()).collect()
    }

    fn touches(text: &str) -> Vec<Touch> {
        match Message::new(&hex(text)) {
            Some(Message::Touches(t)) => t.collect(),
            _ => panic!("not a touch report: {text}"),
        }
    }

    // All samples below were read from the Supernote Nomad's strip sensor.

    #[test]
    fn touch_reports() {
        let down = touches("11-00-01-eb-67-01-80-00-a0-32-00-00-00-25-00-00-00");
        assert_eq!(down, [Touch { id: 0, down: true, x: 50, y: 0, pressure: 0x25 }]);
        let lift = touches("11-00-01-46-90-01-80-00-60-0a-00-00-00-39-00-00-00");
        assert_eq!(lift, [Touch { id: 0, down: false, x: 10, y: 0, pressure: 0x39 }]);
        assert!(touches("07-00-01-57-90-00-c0").is_empty());
        // Bytes after the stated length are left alone.
        assert!(touches("07-00-01-57-90-00-c0-ff-ff").is_empty());
    }

    #[test]
    fn other_messages() {
        assert!(matches!(Message::new(&hex("00-00")), Some(Message::Reset)));
        assert!(matches!(Message::new(&hex("02-00")), Some(Message::Empty)));
        // The Nomad's main touchscreen (protocol 1.12) when idle, with what followed on the bus.
        assert!(matches!(Message::new(&hex("05-ff-1f-00-80-01")), Some(Message::Empty)));
        assert!(matches!(Message::new(&hex("05-00-30-00-01")), Some(Message::Other(_))));
        // Cut short: by the length, and by the number of touches.
        assert!(Message::new(&hex("11")).is_none());
        assert!(Message::new(&hex("11-00-01-eb-67-01-80-00-a0-32")).is_none());
        assert!(Message::new(&hex("07-00-01-57-90-01-c0")).is_none());
    }

    #[test]
    fn sysinfo() {
        let response = hex(
            "33-00-1f-00-82-01-06-07-00-01-0a-5b-6c-10-00-02-ff-02-00-9b-22-21-0b-a3-7b-40-05-0a-27-0b-00-1e-03-\
             04-12-20-03-f0-00-50-00-f0-00-ff-00-02-01-07-00-03-04",
        );
        let Some(Message::Response(whole)) = Message::new(&response) else { panic!("not a response") };
        let expected = Sysinfo { res_x: 80, res_y: 240, max_pressure: 255, max_touches: 4 };
        assert_eq!(Sysinfo::new(whole), Some(expected));
        assert_eq!(Sysinfo::new(&response[..50]), None);
        // The Nomad's main touchscreen: portrait sensor, five fingers.
        let main = hex("33-00-1f-00-02-01-0c-0d-00-03-01-16-30-10-00-0d-00-01-06-ff-0a-00-70-23-16-02-4c-4e-92-1d-00-0a-02-18-20-1c-2e-8e-3d-7c-05-50-07-ff-00-02-01-ff-00-03-05");
        let expected = Sysinfo { res_x: 1404, res_y: 1872, max_pressure: 255, max_touches: 5 };
        assert_eq!(Sysinfo::new(&main), Some(expected));
        // The HID descriptor is no sysinfo.
        assert_eq!(Sysinfo::new(&hex("20-00-f7-00-00-01-ec-00-02-00-03-00-fe-00-04-00")), None);
    }

    #[test]
    fn who_is_speaking() {
        // The Nomad's main touchscreen, application running.
        let application = hex("20-00-f7-00-00-01-e6-00-02-00-03-00-fe-00-04-00-fe-00-05-00-06-00-b4-04-01-c1-00-01-00-00-00-00");
        assert_eq!(in_bootloader(&application), Some(false));
        // The Nomad's side strips after their reset.
        let bootloader = hex("20-00-ff-00-00-01-1d-00-02-00-03-00-00-01-04-00-00-01-05-00-06-00-b4-04-00-c1-01-00-00-00-00-00");
        assert_eq!(in_bootloader(&bootloader), Some(true));
        assert_eq!(in_bootloader(&application[..16]), None);
        assert_eq!(in_bootloader(&hex("0b-00-0a-81-00-01-01-00-00-3f-83")), None);
    }

    #[test]
    fn orientation() {
        let plain = Orientation::default();
        assert_eq!((plain.size(80, 240), plain.apply((50, 239), (80, 240))), ((80, 240), (50, 239)));
        // The Nomad's main touchscreen, as its maker's driver turns it: the sensor's x runs
        // against the screen's y.
        let nomad = Orientation { invert_x: true, invert_y: false, swap: true };
        assert_eq!(nomad.size(1404, 1872), (1872, 1404));
        assert_eq!(nomad.apply((0, 0), (1404, 1872)), (0, 1403));
        assert_eq!(nomad.apply((1403, 1871), (1404, 1872)), (1871, 0));
        let upside_down = Orientation { invert_x: true, invert_y: true, swap: false };
        assert_eq!(upside_down.apply((0, 239), (80, 240)), (79, 0));
        // A position off the sensor does not wrap around.
        assert_eq!(upside_down.apply((200, 0), (80, 240)), (0, 239));
    }

    /// Replays an i2c trace of the strip sensor (lines with `l=<n> [aa-bb-...]`): two swipes
    /// up the left strip (x = 50) and down again, then the same on the right one (x = 10).
    #[test]
    fn recorded_swipes() {
        let Ok(path) = std::env::var("PIP_TRACE") else { return };
        let (mut start, mut swipes) = (None, Vec::new());
        for line in std::fs::read_to_string(path).unwrap().lines() {
            let Some((_, bytes)) = line.split_once('[') else { continue };
            let data = hex(bytes.trim_end_matches(']'));
            let Some(Message::Touches(report)) = Message::new(&data) else { continue };
            for touch in report {
                let from = *start.get_or_insert((touch.x, touch.y));
                if !touch.down {
                    swipes.push((from.0, touch.x, from.1, touch.y));
                    start = None;
                }
            }
        }
        assert_eq!(swipes, [(50, 50, 0, 239), (50, 50, 239, 0), (10, 10, 0, 239), (10, 10, 239, 0)]);
    }
}
