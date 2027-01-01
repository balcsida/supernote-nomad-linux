// SPDX-License-Identifier: GPL-2.0
//! The RK817's interrupt line, power key and clock, as far as they are arithmetic: which
//! registers and bits, what a read of the interrupt registers means, and the clock's digits.
//! From the kernel's C drivers drivers/mfd/rk8xx-core.c (the chip's interrupts),
//! drivers/input/misc/rk805-pwrkey.c and drivers/rtc/rtc-rk808.c, with include/linux/mfd/rk808.h.
//!
//! Only `core` is used: `rustc --test system.rs` runs the tests on a PC.

/// The registers of the chip's system side that the driver reads or writes (see `rk817_rs.rs`).
pub(crate) mod reg {
    /// Seconds, minutes, hours, day, month, year, day of the week: one digit per half byte.
    pub(crate) const SECONDS: u8 = 0x00;
    /// The alarm's seconds to year, six registers of the same kind.
    pub(crate) const ALARM_SECONDS: u8 = 0x07;
    pub(crate) const RTC_CTRL: u8 = 0x0d;
    /// Bit 0: the clock stands still.
    pub(crate) const RTC_STOP: u8 = 1 << 0;
    /// Bit 6: copy the running time into the registers that are read.
    pub(crate) const RTC_GET_TIME: u8 = 1 << 6;
    /// Bit 7: reads give that copy, not the counters themselves.
    pub(crate) const RTC_READSEL: u8 = 1 << 7;
    /// Written with 0xfe, it forgets every clock event it has noted.
    pub(crate) const RTC_STATUS: u8 = 0x0e;
    pub(crate) const RTC_STATUS_ALL: u8 = 0xfe;
    /// Bit 3: the alarm may raise the interrupt line.
    pub(crate) const RTC_INT: u8 = 0x0f;
    pub(crate) const RTC_INT_ALARM: u8 = 1 << 3;
    /// Bits 5:4 and 6: the temperatures at which the chip warns and switches off.
    pub(crate) const SYS_CFG1: u8 = 0xf2;
    pub(crate) const HOT_MASK: u8 = 0x70;
    /// Warn at 105 degrees, off at 140.
    pub(crate) const HOT_105_OFF_140: u8 = 0x20;
    /// Bit 7: the 32 kHz output that the Wi-Fi chip runs on.
    pub(crate) const CLK32K_OUT2: u8 = 1 << 7;
    /// Bits 4:3: what the chip does when its sleep pin is pulled: 0 nothing, 1 the rails' sleep
    /// settings, 2 power off, 3 reset. Only read here.
    pub(crate) const SYS_CFG3: u8 = 0xf4;
    pub(crate) const SLPPIN_MASK: u8 = 3 << 3;
    /// Bit 0: written with a 1, the chip switches the tablet off at once.
    pub(crate) const DEV_OFF: u8 = 1 << 0;
    /// Three pairs: what has happened (written with a 1, a bit is forgotten), and next to each
    /// the bits that may not raise the interrupt line.
    pub(crate) const INT_STS0: u8 = 0xf8;
    pub(crate) const INT_MSK1: u8 = 0xfb;
    /// Bit 1: the interrupt line is high when something happened; 0: low.
    pub(crate) const GPIO_INT_CFG: u8 = 0xfe;
    pub(crate) const INT_POL: u8 = 1 << 1;
}

/// Bits of the first status register: the power key went down, came up; the alarm.
pub(crate) const PWRON_FALL: u8 = 1 << 0;
pub(crate) const PWRON_RISE: u8 = 1 << 1;
pub(crate) const RTC_ALARM: u8 = 1 << 5;
/// Bits of the second: a charger was plugged in, was pulled.
pub(crate) const PLUG_IN: u8 = 1 << 0;
pub(crate) const PLUG_OUT: u8 = 1 << 1;

/// The three mask registers while Linux runs: everything quiet but what this driver handles
/// (what the C drivers leave after rk805-pwrkey, rtc-rk808 and rk817_charger have asked for
/// their lines)...
pub(crate) const MASK_AWAKE: [u8; 3] = [!(PWRON_FALL | PWRON_RISE | RTC_ALARM), !(PLUG_IN | PLUG_OUT), 0xff];
/// ...and while it sleeps: a charger plugged in or pulled does not wake the tablet...
pub(crate) const MASK_ASLEEP: [u8; 3] = [MASK_AWAKE[0], 0xff, 0xff];
/// ...except that pulling it ends the light sleep, which is the one for a tablet on the charger:
/// `sleepd` then goes on to the deep one.
pub(crate) const MASK_ASLEEP_LIGHT: [u8; 3] = [MASK_AWAKE[0], !PLUG_OUT, 0xff];

/// What one read of the interrupt registers says.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Events {
    /// What to write back to the three status registers, so the chip forgets what is handled.
    pub(crate) ack: [u8; 3],
    /// The power key's reports in order: `Some(true)` down, `Some(false)` up.
    pub(crate) key: [Option<bool>; 2],
    pub(crate) alarm: bool,
    pub(crate) plug: bool,
}

/// Reads the six registers from `INT_STS0` on (status and mask in turn). `down` is what the key
/// was last reported as. Only what is not masked counts, as the line only speaks of that.
pub(crate) fn events(six: [u8; 6], down: bool) -> Events {
    let ack = [six[0] & !six[1], six[2] & !six[3], six[4] & !six[5]];
    let (fall, rise) = (ack[0] & PWRON_FALL != 0, ack[0] & PWRON_RISE != 0);
    let key = match (fall, rise) {
        (false, false) => [None, None],
        (true, false) => [Some(true), None],
        (false, true) => [Some(false), None],
        // Both since the last look. A key that was down came up and went down again; one that
        // was up was pressed and let go.
        (true, true) if down => [Some(false), Some(true)],
        (true, true) => [Some(true), Some(false)],
    };
    Events { ack, key, alarm: ack[0] & RTC_ALARM != 0, plug: ack[1] & (PLUG_IN | PLUG_OUT) != 0 }
}

/// `old` with the bits of `mask` set to those of `value`.
pub(crate) fn updated(old: u8, mask: u8, value: u8) -> u8 {
    old & !mask | value & mask
}

/// A date and time as the clock keeps it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Time {
    pub(crate) second: u8,
    pub(crate) minute: u8,
    pub(crate) hour: u8,
    pub(crate) day: u8,
    /// 1 to 12.
    pub(crate) month: u8,
    /// Years after 2000, up to 99.
    pub(crate) year: u8,
    /// 0 is Sunday.
    pub(crate) weekday: u8,
}

fn digits(value: u8) -> u8 {
    (value / 10) << 4 | value % 10
}

fn number(digits: u8) -> u8 {
    (digits >> 4) * 10 + (digits & 15)
}

// The C driver also shifts every date by a day per year since 2016: the RK808's calendar has a
// 31st of November. This chip's has not, and the Android on the same tablet (Rockchip's own
// driver, which shifts for the RK808 and RK818 only) reads the same clock unshifted, so the
// digits are taken as they are.
impl Time {
    /// The seven registers from `SECONDS` on; the alarm takes the first six.
    pub(crate) fn registers(&self) -> [u8; 7] {
        [self.second, self.minute, self.hour, self.day, self.month, self.year, self.weekday].map(digits)
    }

    /// From six or seven registers as read; the bits that are no digits are left out, as in the
    /// C driver.
    pub(crate) fn from_registers(r: &[u8]) -> Self {
        Self {
            second: number(r[0] & 0x7f),
            minute: number(r[1] & 0x7f),
            hour: number(r[2] & 0x3f),
            day: number(r[3] & 0x3f),
            month: number(r[4] & 0x1f),
            year: number(r[5]),
            weekday: r.get(6).map_or(0, |&day| number(day & 7)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_masks_let_through_what_is_handled() {
        assert_eq!(MASK_AWAKE, [0xdc, 0xfc, 0xff]);
        assert_eq!(MASK_ASLEEP, [0xdc, 0xff, 0xff]);
        assert_eq!(MASK_ASLEEP_LIGHT, [0xdc, 0xfd, 0xff]);
    }

    #[test]
    fn a_press_and_a_release() {
        let read = |sts0: u8, sts1: u8| [sts0, MASK_AWAKE[0], sts1, MASK_AWAKE[1], 0, MASK_AWAKE[2]];
        assert_eq!(events(read(0, 0), false), Events::default());
        let press = events(read(PWRON_FALL, 0), false);
        assert_eq!((press.key, press.ack), ([Some(true), None], [PWRON_FALL, 0, 0]));
        assert_eq!(events(read(PWRON_RISE, 0), true).key, [Some(false), None]);
        // A short press that was over before anyone looked (the press that wakes the tablet).
        assert_eq!(events(read(PWRON_FALL | PWRON_RISE, 0), false).key, [Some(true), Some(false)]);
        // Let go and pressed again between two looks.
        assert_eq!(events(read(PWRON_FALL | PWRON_RISE, 0), true).key, [Some(false), Some(true)]);
    }

    #[test]
    fn what_is_masked_is_left_alone() {
        // Bit 2 ("key held") and the low-battery bit are set in the chip but masked: neither
        // acknowledged nor acted on. The alarm and the charger are.
        let e = events([0x04 | 0x80 | RTC_ALARM, MASK_AWAKE[0], PLUG_IN | 0x10, MASK_AWAKE[1], 0xff, MASK_AWAKE[2]], false);
        assert_eq!(e, Events { ack: [RTC_ALARM, PLUG_IN, 0], key: [None, None], alarm: true, plug: true });
        // Asleep the charger is masked too.
        let e = events([0, MASK_ASLEEP[0], PLUG_OUT, MASK_ASLEEP[1], 0, MASK_ASLEEP[2]], false);
        assert_eq!(e, Events::default());
        // In the light sleep only pulling it counts.
        let light = |sts1: u8| events([0, MASK_ASLEEP_LIGHT[0], sts1, MASK_ASLEEP_LIGHT[1], 0, MASK_ASLEEP_LIGHT[2]], false).plug;
        assert!(light(PLUG_OUT) && !light(PLUG_IN));
    }

    #[test]
    fn only_the_named_bits_change() {
        assert_eq!(updated(0xa0, reg::HOT_MASK, reg::HOT_105_OFF_140), 0xa0); // as the tablet has it: nothing to write
        assert_eq!(updated(0x80, reg::HOT_MASK, reg::HOT_105_OFF_140), 0xa0);
        assert_eq!(updated(0xff, reg::INT_POL, 0), 0xfd);
        assert_eq!(updated(0x09, reg::RTC_STOP | reg::RTC_READSEL, reg::RTC_READSEL), 0x88);
    }

    #[test]
    fn the_clock_counts_in_digits() {
        let t = Time { second: 59, minute: 7, hour: 23, day: 26, month: 12, year: 26, weekday: 6 };
        assert_eq!(t.registers(), [0x59, 0x07, 0x23, 0x26, 0x12, 0x26, 0x06]);
        assert_eq!(Time::from_registers(&t.registers()), t);
        // The alarm has no day of the week; stray high bits are no digits.
        assert_eq!(Time::from_registers(&[0xd9, 0x87, 0xe3, 0xe6, 0xf2, 0x26]), Time { weekday: 0, ..t });
        // The 30th of November is followed by the 1st of December here: nothing is shifted.
        let november = Time { second: 0, minute: 0, hour: 0, day: 30, month: 11, year: 26, weekday: 1 };
        assert_eq!(Time::from_registers(&november.registers()), november);
    }
}
