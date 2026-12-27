// SPDX-License-Identifier: GPL-2.0
//! Reports of Wacom EMR pen digitisers on I2C (W9013 and relatives).
//!
//! Only decoding, no I/O, and nothing but `core`, so it is tested on a PC:
//!
//!     rustc --edition 2021 --test pen.rs && ./pen
//!
//! Layouts follow the kernel's C driver, drivers/input/touchscreen/wacom_i2c.c.

/// Length of the query answer and of a pen report.
pub(crate) const REPORT_SIZE: usize = 19;

/// Asks for feature report 3, "pen query data": a HID GET_REPORT through command register 4
/// with the answer in data register 5.
pub(crate) const QUERY: [u8; 6] = [0x04, 0x00, 0x30 | 3, 0x02, 0x05, 0x00];

fn le16(data: &[u8; REPORT_SIZE], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

/// What the digitiser says about itself.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Features {
    pub(crate) x_max: u16,
    pub(crate) y_max: u16,
    pub(crate) pressure_max: u16,
    pub(crate) firmware: u16,
    /// Tilt runs from minus this to this, in hundredths of a degree.
    pub(crate) tilt_max: u16,
}

impl Features {
    /// Decodes the answer to [`QUERY`]; `None` if it cannot be one (a digitiser that is not
    /// ready answers with nothing but zeros or ones).
    pub(crate) fn new(data: &[u8; REPORT_SIZE]) -> Option<Self> {
        let features = Self {
            x_max: le16(data, 3),
            y_max: le16(data, 5),
            pressure_max: le16(data, 11),
            firmware: le16(data, 13),
            tilt_max: le16(data, 17),
        };
        let sane = |max: u16| max != 0 && max != u16::MAX;
        (sane(features.x_max) && sane(features.y_max) && sane(features.pressure_max)).then_some(features)
    }
}

/// Which end of the pen is at the screen.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Tool {
    Pen,
    Rubber,
}

/// One pen report, as it goes to the input layer.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) x: u16,
    pub(crate) y: u16,
    pub(crate) pressure: u16,
    pub(crate) tilt_x: i16,
    pub(crate) tilt_y: i16,
    /// The pen is close enough to be tracked.
    pub(crate) near: bool,
    /// Tip or rubber touches the screen.
    pub(crate) touching: bool,
    pub(crate) button: bool,
    pub(crate) button2: bool,
    pub(crate) tool: Tool,
}

/// Decodes pen reports; remembers which end of the pen came near.
#[derive(Default)]
pub(crate) struct Pen {
    near: bool,
    rubber: bool,
}

impl Pen {
    pub(crate) fn report(&mut self, data: &[u8; REPORT_SIZE]) -> Report {
        const TIP: u8 = 1 << 0;
        const BUTTON: u8 = 1 << 1;
        const RUBBER: u8 = 1 << 2;
        const INVERTED: u8 = 1 << 3;
        const BUTTON2: u8 = 1 << 4;
        const NEAR: u8 = 1 << 5;
        let flags = data[3];
        // The end is decided when the pen comes near and holds until it leaves: the rubber
        // bit alone also goes off and on with the rubber's pressure.
        if !self.near {
            self.rubber = flags & (RUBBER | INVERTED) != 0;
        }
        self.near = flags & NEAR != 0;
        Report {
            x: le16(data, 4),
            y: le16(data, 6),
            pressure: le16(data, 8),
            tilt_x: le16(data, 11) as i16,
            tilt_y: le16(data, 13) as i16,
            near: self.near,
            touching: flags & (TIP | RUBBER) != 0,
            button: flags & BUTTON != 0,
            button2: flags & BUTTON2 != 0,
            tool: if self.rubber { Tool::Rubber } else { Tool::Pen },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // shortcut: the pen reports here are built from the C drivers' layout, not read from a
    // device (the tilt fields come from a driver for a sister model); replace them with
    // recorded reports once a pen has been seen.
    fn report(flags: u8, x: u16, y: u16, pressure: u16) -> [u8; REPORT_SIZE] {
        let mut data = [0; REPORT_SIZE];
        data[3] = flags;
        data[4..6].copy_from_slice(&x.to_le_bytes());
        data[6..8].copy_from_slice(&y.to_le_bytes());
        data[8..10].copy_from_slice(&pressure.to_le_bytes());
        data
    }

    #[test]
    fn features() {
        // Read from the Supernote Nomad's digitiser.
        let data = [
            0x15, 0x00, 0x03, 0xcb, 0x3d, 0x58, 0x2e, 0xcb, 0x3d, 0x58, 0x2e, 0xff, 0x0f, 0x57, 0x04, 0xff, 0xff,
            0x28, 0x23,
        ];
        let expected =
            Features { x_max: 15819, y_max: 11864, pressure_max: 4095, firmware: 0x457, tilt_max: 9000 };
        assert_eq!(Features::new(&data), Some(expected));
        assert_eq!(Features::new(&[0; REPORT_SIZE]), None);
        assert_eq!(Features::new(&[0xff; REPORT_SIZE]), None);
    }

    #[test]
    fn pen_stroke() {
        let mut pen = Pen::default();
        let hover = pen.report(&report(0x20, 1000, 2000, 0));
        assert!(hover.near && !hover.touching && hover.tool == Tool::Pen);
        let down = pen.report(&report(0x21, 1001, 2002, 300));
        assert_eq!((down.x, down.y, down.pressure, down.touching), (1001, 2002, 300, true));
        let mut tilted = report(0x33, 1001, 2002, 300);
        tilted[11..15].copy_from_slice(&[0x10, 0x27, 0xf0, 0xd8]); // 10000, -10000
        let button = pen.report(&tilted);
        assert!(button.button && button.button2);
        assert_eq!((button.tilt_x, button.tilt_y), (10000, -10000));
        assert!(!pen.report(&report(0x00, 0, 0, 0)).near);
    }

    #[test]
    fn rubber_holds_until_the_pen_leaves() {
        let mut pen = Pen::default();
        assert_eq!(pen.report(&report(0x28, 5, 5, 0)).tool, Tool::Rubber); // inverted, hovering
        let rubbing = pen.report(&report(0x24, 5, 5, 90));
        assert!(rubbing.touching && rubbing.tool == Tool::Rubber);
        assert_eq!(pen.report(&report(0x20, 5, 5, 0)).tool, Tool::Rubber); // bits gone, still near
        pen.report(&report(0x00, 0, 0, 0));
        assert_eq!(pen.report(&report(0x20, 5, 5, 0)).tool, Tool::Pen);
    }
}
