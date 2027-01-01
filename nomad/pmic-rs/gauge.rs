// SPDX-License-Identifier: GPL-2.0
//! What the RK817's battery gauge and charger registers say, in the kernel's units. The numbers
//! and formulas are those of the kernel's C driver (drivers/power/supply/rk817_charger.c), which
//! has them from Rockchip's own; the layout of the kept values is the one Rockchip's driver in
//! the tablet's Android uses too, so both systems read the same battery.
//!
//! Only `core` is used: `rustc --test gauge.rs` runs the tests on a PC.

/// The registers this driver reads, and the two it writes (see `rk817_rs.rs`).
pub(crate) mod reg {
    /// Bit 7: the chip has new calibration values for the current measurement.
    pub(crate) const ADC_CONFIG1: u8 = 0x55;
    pub(crate) const CALIB_UPD: u8 = 0x80;
    /// The charge counter, four bytes, highest first.
    pub(crate) const Q_PRES: u8 = 0x74;
    /// Battery voltage, battery current (signed) and the charger's input voltage: two bytes each.
    pub(crate) const BAT_VOL: u8 = 0x78;
    pub(crate) const BAT_CUR: u8 = 0x7a;
    pub(crate) const USB_VOL: u8 = 0x7e;
    /// Where the current measurement's zero is kept, and what the chip last measured it as.
    pub(crate) const CAL_OFFSET: u8 = 0x91;
    pub(crate) const IOFFSET: u8 = 0x97;
    /// The voltage measurement's readings at 2.3 V and at 4.025 V.
    pub(crate) const VCALIB0: u8 = 0x93;
    /// What the battery holds when full, in mAh, three bytes, lowest first; kept by whichever
    /// system has learned it.
    pub(crate) const FULL: u8 = 0xa0;
    /// Bits 6:4: the voltage the battery is charged to, 4.1 V and up in steps of 50 mV; bits 2:0:
    /// the charging current. Bit 7 is left as it is: clearing it switched this tablet off.
    pub(crate) const CHRG_OUT: u8 = 0xe4;
    /// Bit 7: a battery is there; bits 6:4: what the charger is doing.
    pub(crate) const CHRG_STS: u8 = 0xeb;
    /// The chip's name, 0x817 in the upper twelve bits of two bytes.
    pub(crate) const ID: u8 = 0xed;
    /// Bit 6: a charger is plugged in.
    pub(crate) const SYS_STS: u8 = 0xf0;
}

/// The registers as read.
#[derive(Clone, Copy, Default)]
pub(crate) struct Raw {
    pub(crate) charge: u32,
    pub(crate) voltage: u16,
    pub(crate) current: i16,
    /// The current measurement's zero: the one in use, and what the chip last measured it as.
    pub(crate) zero: u16,
    pub(crate) measured_zero: u16,
    pub(crate) input: u16,
    /// The voltage readings at 2.3 V and at 4.025 V.
    pub(crate) calib: (u16, u16),
    pub(crate) full_mah: u32,
    pub(crate) chrg_out: u8,
    pub(crate) chrg_sts: u8,
    pub(crate) sys_sts: u8,
}

/// What the board's description says of the battery and its wiring.
#[derive(Clone, Copy, Default)]
pub(crate) struct Board {
    /// What the battery held when new, in uAh.
    pub(crate) design_uah: i32,
    /// 2 with a 20 mOhm resistor in the battery's line, 1 with 10 mOhm.
    pub(crate) res_div: i32,
    pub(crate) min_uv: i32,
    pub(crate) max_uv: i32,
    /// The voltage the battery is charged to, in uV; 0 if the description does not say, and
    /// then the driver never sets one.
    pub(crate) charge_uv: i32,
}

/// What the charger is doing, as bits 6:4 of its status say.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Charger {
    #[default]
    Off,
    Dead,
    Trickle,
    Charging,
    Finished,
    Fault,
}

/// The battery as the kernel's power-supply files show it.
#[derive(Clone, Copy, Default)]
pub(crate) struct Reading {
    pub(crate) present: bool,
    pub(crate) plugged: bool,
    pub(crate) charger: Charger,
    pub(crate) now_uah: i32,
    pub(crate) full_uah: i32,
    /// Percent of `full_uah`.
    pub(crate) level: i32,
    pub(crate) volt_uv: i32,
    pub(crate) cur_ua: i32,
    /// The battery feeds the tablet. With a cable in, a current that may be the zero's error is none.
    pub(crate) draining: bool,
    pub(crate) input_uv: i32,
    pub(crate) charge_volt_uv: i32,
    pub(crate) charge_cur_ua: i32,
}

/// A voltage reading in uV: on the line through the chip's two calibration points.
fn volts(adc: u16, (low, high): (u16, u16)) -> i32 {
    if high <= low {
        return 0; // no calibration: no voltage, rather than a wrong one
    }
    (2_300_000 + (adc as i64 - low as i64) * 1_725_000 / (high - low) as i64) as i32
}

pub(crate) fn reading(raw: &Raw, board: &Board) -> Reading {
    let res_div = board.res_div.max(1) as i64;
    // What it holds when full: what was learned, unless that cannot be (the C driver's limits).
    let full_uah = match raw.full_mah as i64 * 1000 {
        learned if raw.full_mah >= 500 && learned <= board.design_uah as i64 => learned as i32,
        _ => board.design_uah,
    };
    // The counter is signed; below zero is an empty battery.
    let now_uah = ((raw.charge as i32).max(0) as i64 * 172 / 3600 / res_div).min(full_uah as i64) as i32;
    Reading {
        present: raw.chrg_sts & 0x80 != 0,
        plugged: raw.sys_sts & 0x40 != 0,
        charger: match raw.chrg_sts >> 4 & 7 {
            0 => Charger::Off,
            1 => Charger::Dead,
            2 => Charger::Trickle,
            3 => Charger::Charging,
            4 => Charger::Finished,
            _ => Charger::Fault,
        },
        now_uah,
        full_uah,
        level: if full_uah > 0 { ((now_uah as i64 * 100 + full_uah as i64 / 2) / full_uah as i64) as i32 } else { 0 },
        volt_uv: volts(raw.voltage, raw.calib),
        cur_ua: (raw.current as i64 * 172 / res_div) as i32,
        draining: raw.sys_sts & 0x40 == 0 || raw.current < -ZERO_STEPS,
        // The input is measured through a divider; readings of 0 and 1 mean nothing is there.
        input_uv: if raw.input > 1 { (volts(raw.input, raw.calib) as i64 * 60 / 46) as i32 } else { 0 },
        charge_volt_uv: 4_100_000 + (raw.chrg_out >> 4 & 7) as i32 * 50_000,
        charge_cur_ua: [1_000_000, 1_500_000, 2_000_000, 2_500_000, 2_750_000, 3_000_000, 3_500_000, 500_000][(raw.chrg_out & 7) as usize],
    }
}

/// How far the current's zero may be from the one the chip measures, in steps of 172 uA: 26 mA.
const ZERO_STEPS: i16 = 150;

/// What the current's zero is to be set to, if it is to change. The one the chip measures is off:
/// on the owner's tablet an idle battery read as charging with 12 mA, and the charge counter climbed
/// by half a percent an hour. So while the charger is in and has finished, when no current flows,
/// the zero goes one step a look to where the reading is none: a moment's real current does no harm.
/// The chip keeps it over sleep and restarts. Its own (`fresh`: it has measured anew) is taken over
/// only where the one in use cannot be right.
pub(crate) fn zero(raw: &Raw, fresh: bool) -> Option<u16> {
    let near = |zero: u16| zero.abs_diff(raw.measured_zero) <= ZERO_STEPS as u16;
    if !near(raw.zero) {
        return fresh.then_some(raw.measured_zero);
    }
    let idle = raw.sys_sts & 0x40 != 0 && raw.chrg_sts >> 4 & 7 == 4;
    let new = raw.zero.wrapping_add_signed(raw.current.signum());
    (idle && raw.current != 0 && (-ZERO_STEPS..=ZERO_STEPS).contains(&raw.current) && near(new)).then_some(new)
}

/// The lowest voltage the chip charges to; where the level is held, it is told to charge to
/// this, which a battery at that level is above, so nothing more goes in.
pub(crate) const HOLD_UV: i32 = 4_100_000;

/// Whether charging is to be held back: from the level `limit` on, until the battery has lost
/// five percent again (so the charger does not switch at every percent), the charger is pulled
/// or the limit is taken away. `holding` is what it was.
pub(crate) fn hold(holding: bool, level: i32, limit: i32, plugged: bool) -> bool {
    match () {
        _ if limit >= 100 || !plugged => false,
        _ if level >= limit => true,
        _ if level + 5 <= limit => false,
        _ => holding,
    }
}

/// `chrg_out` with the charging voltage `uv` (4.1 V to 4.45 V); the other bits stay.
pub(crate) fn with_charge_voltage(chrg_out: u8, uv: i32) -> Option<u8> {
    let steps = (uv - 4_100_000) / 50_000;
    (uv >= 4_100_000 && steps <= 7).then(|| chrg_out & !0x70 | (steps as u8) << 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registers of the owner's tablet on 25 December 2026: full, on a charger.
    const FULL: Raw = Raw { charge: 0x0362_e837, voltage: 0xf25e, current: 0x0045, zero: 0x8298, measured_zero: 0x8298, input: 0xd178, calib: (0x8001, 0xdfa9), full_mah: 2700, chrg_out: 0xe1, chrg_sts: 0xc3 | 0x40, sys_sts: 0xc0 };
    const BOARD: Board = Board { design_uah: 2_700_000, res_div: 1, min_uv: 3_400_000, max_uv: 4_400_000, charge_uv: 4_400_000 };

    #[test]
    fn a_full_battery_on_a_charger() {
        let r = reading(&FULL, &BOARD);
        assert!(r.present && r.plugged);
        assert_eq!(r.charger, Charger::Finished);
        assert_eq!((r.full_uah, r.now_uah, r.level), (2_700_000, 2_700_000, 100)); // the counter says 2714 mAh: no more than full
        assert!((4_355_000..4_370_000).contains(&r.volt_uv), "{}", r.volt_uv);
        assert_eq!(r.cur_ua, 69 * 172);
        assert!((4_850_000..5_000_000).contains(&r.input_uv), "{}", r.input_uv);
        assert_eq!((r.charge_volt_uv, r.charge_cur_ua), (4_400_000, 1_500_000));
    }

    #[test]
    fn half_way_and_draining() {
        let raw = Raw { charge: 0x0362_e837 / 2, current: -1000, input: 0, chrg_sts: 0x80, sys_sts: 0x80, full_mah: 2500, ..FULL };
        let r = reading(&raw, &BOARD);
        assert_eq!((r.plugged, r.charger, r.input_uv), (false, Charger::Off, 0));
        assert_eq!((r.full_uah, r.cur_ua), (2_500_000, -172_000));
        assert_eq!(r.level, 54); // 1357 of 2500 mAh
        // What cannot be a learned capacity counts as the design's; a counter below zero as empty.
        assert_eq!(reading(&Raw { full_mah: 0, ..raw }, &BOARD).full_uah, 2_700_000);
        assert_eq!(reading(&Raw { full_mah: 3000, ..raw }, &BOARD).full_uah, 2_700_000);
        assert_eq!(reading(&Raw { charge: 0xffff_ff00, ..raw }, &BOARD).level, 0);
        // A 20 mOhm resistor halves what a count is worth.
        assert_eq!(reading(&raw, &Board { res_div: 2, ..BOARD }).cur_ua, -86_000);
        // Without calibration there is no voltage.
        assert_eq!(reading(&Raw { calib: (5, 5), ..raw }, &BOARD).volt_uv, 0);
    }

    #[test]
    fn the_currents_zero_is_learned_while_nothing_flows() {
        // The chip as measured on 1 January 2027: with the zero at 0x82df the reading is none.
        let mut raw = FULL;
        for look in 0.. {
            raw.current = (0x82df - raw.zero as i32) as i16;
            let Some(new) = zero(&raw, look % 60 == 59) else { break };
            raw.zero = new;
        }
        assert_eq!((raw.zero, raw.current), (0x82df, 0));
        // The chip measures its own anew: the learned one stays.
        assert_eq!(zero(&Raw { measured_zero: 0x8295, ..raw }, true), None);
        // Android or a new battery left something else: the chip's own, once it has one.
        let strange = Raw { zero: 0, ..raw };
        assert_eq!((zero(&strange, false), zero(&strange, true)), (None, Some(0x8298)));
        // Nothing is learned from a battery that charges, feeds the tablet or is off the cable...
        for other in [Raw { chrg_sts: 0xb0, ..FULL }, Raw { current: -ZERO_STEPS - 1, ..FULL }, Raw { sys_sts: 0x80, ..FULL }] {
            assert_eq!(zero(&other, true), None);
        }
        // ...and never more than the chip's own can be wrong by.
        assert_eq!(zero(&Raw { zero: 0x8298 + ZERO_STEPS as u16, ..FULL }, true), None);
    }

    #[test]
    fn the_zeros_error_is_no_draining() {
        let draining = |current, sys_sts| reading(&Raw { current, sys_sts, ..FULL }, &BOARD).draining;
        assert_eq!([draining(1, 0xc0), draining(-1, 0xc0), draining(-ZERO_STEPS, 0xc0), draining(-ZERO_STEPS - 1, 0xc0)], [false, false, false, true]);
        assert!(draining(0, 0x80)); // no cable: what runs, runs from the battery
    }

    #[test]
    fn the_limit_holds_with_five_percent_of_slack() {
        assert!(!hold(false, 79, 80, true));
        assert!(hold(false, 80, 80, true));
        assert!(hold(true, 76, 80, true)); // still held
        assert!(!hold(true, 75, 80, true)); // charges again
        assert!(!hold(false, 76, 80, true)); // and goes on until 80
        assert!(!hold(true, 90, 100, true)); // no limit
        assert!(!hold(true, 90, 80, false)); // no charger
    }

    #[test]
    fn the_charging_voltage_keeps_the_other_bits() {
        assert_eq!(with_charge_voltage(0xe1, HOLD_UV), Some(0x81));
        assert_eq!(with_charge_voltage(0x81, 4_400_000), Some(0xe1));
        assert_eq!(with_charge_voltage(0xe1, 4_450_000), Some(0xf1));
        assert_eq!((with_charge_voltage(0xe1, 4_000_000), with_charge_voltage(0xe1, 4_500_000)), (None, None));
    }
}
