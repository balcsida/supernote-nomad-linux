// SPDX-License-Identifier: GPL-2.0
//! Battery gauge and charger of the Rockchip RK817 power chip, as in the Supernote Nomad.
//!
//! A Rust take on the kernel's C driver drivers/power/supply/rk817_charger.c, with the same two
//! power supplies (`rk817-battery`, `rk817-charger`). What the registers mean is in `gauge.rs`,
//! in safe Rust; this file is the kernel side.
//!
//! Its device tree node is its own (`nomad,rk817-gauge`, with the C driver's `charger`
//! properties in it): the tablet's boot loader takes a `rockchip,rk817` node for its own use
//! and does not start Linux when that node lacks the rails.
//!
//! It differs from the C driver in what it writes, because this tablet also starts Android,
//! whose own driver keeps the gauge: the charge counter, the learned capacity and the charger's
//! limits are read here and never set. Two things are written: the current measurement's zero,
//! learned while no current flows (both other drivers take the chip's own, which is off; see
//! `gauge::zero`), and the voltage the battery is charged to, while charging is held at a level
//! (`charge_control_end_threshold`).
//!
//! With the chip's interrupt line in the device tree it is also the power key (the C driver
//! drivers/input/misc/rk805-pwrkey.c: an input device that reports KEY_POWER), the clock with its
//! alarm (drivers/rtc/rtc-rk808.c) and, of drivers/mfd/rk8xx-core.c, the handling of the one line
//! that the key, the alarm and the charger's plug share; see `system.rs` for the registers. The
//! key and the alarm wake a sleeping tablet when the node says `wakeup-source` (the I2C core
//! arms the line then), and so does pulling the charger in the light sleep. Every write to the chip names the line of the C driver it is from.
//!
//! Left out of rk8xx-core.c, each for a reason of its own:
//! - the rails (regulators): they stay as the boot loader set them, and a node that described
//!   them would be taken by the boot loader (see above). Of the two 32 kHz outputs the Wi-Fi
//!   chip's is switched on, which Android does too: it is off after the chip itself was;
//! - restarting through the chip (`system-power-controller`): that clears the register that tells
//!   the boot loader where to start, which the boot menu needs, and the property belongs to the
//!   node name the boot loader takes. Switching off goes through the chip (`power_off`);
//! - the sleep pin's function (the C driver sets "sleep" at suspend, "none" at resume, "power
//!   down" at shutdown): with "sleep" the rails follow settings in the chip that Android wrote
//!   last. This driver only reads the field and refuses deep sleep unless it says "none";
//! - stopping the clock when the driver starts (the C driver's first write, undone by its clock
//!   driver a moment later): the clock would lose that moment at every start;
//! - the codec's registers: there is no sound driver.
// `charge_full` cannot be written (the C driver takes a learned capacity there): it would
// change what Android reads.

use core::{
    ffi::{
        c_int,
        c_uint,
        c_void, //
    },
    mem::zeroed,
    ptr,
    sync::atomic::{
        AtomicBool,
        AtomicPtr,
        Ordering::Relaxed, //
    },
};
use kernel::{
    bindings,
    container_of,
    device::{
        self,
        Bound,
        Core, //
    },
    error::{
        from_err_ptr,
        to_result, //
    },
    i2c,
    of,
    prelude::*,
    sync::{
        aref::ARef,
        new_condvar,
        new_mutex,
        static_lock_class,
        CondVar,
        Mutex, //
    },
    time::{
        delay::fsleep,
        msecs_to_jiffies,
        Delta, //
    },
    types::Opaque, //
};

mod gauge;
mod system;
#[path = "../input-rs/transfer.rs"]
mod transfer;
use gauge::{reg, Charger};
use system::{reg as sys, Time};
use transfer::transfer;

/// `PM_SUSPEND_MEM` of linux/suspend.h: the sleep in which the firmware switches the processor
/// off ("deep"), as opposed to the one where Linux only idles ("s2idle").
const PM_SUSPEND_MEM: bindings::suspend_state_t = 3;
/// `PM_SUSPEND_TO_IDLE` of the same file: the light sleep.
const PM_SUSPEND_TO_IDLE: bindings::suspend_state_t = 1;

/// How often the chip is read, as in the C driver.
const EVERY_MS: u32 = 8000;

/// Tables that C reads; they never change.
struct Table<T>(T);
// SAFETY: Read-only after the module is loaded.
unsafe impl<T> Sync for Table<T> {}

use bindings::power_supply_property as Property;

static BATTERY_PROPERTIES: [Property; 15] = [
    bindings::power_supply_property_POWER_SUPPLY_PROP_PRESENT,
    bindings::power_supply_property_POWER_SUPPLY_PROP_STATUS,
    bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_TYPE,
    bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_FULL,
    bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_FULL_DESIGN,
    bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_EMPTY_DESIGN,
    bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_NOW,
    bindings::power_supply_property_POWER_SUPPLY_PROP_CONSTANT_CHARGE_VOLTAGE_MAX,
    bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_AVG,
    bindings::power_supply_property_POWER_SUPPLY_PROP_CONSTANT_CHARGE_CURRENT_MAX,
    bindings::power_supply_property_POWER_SUPPLY_PROP_CURRENT_AVG,
    bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_MIN_DESIGN,
    bindings::power_supply_property_POWER_SUPPLY_PROP_CAPACITY,
    bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_MAX_DESIGN,
    // Not in the C driver: the level at which charging stops, 100 for none.
    bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_CONTROL_END_THRESHOLD,
];

static CHARGER_PROPERTIES: [Property; 5] = [
    bindings::power_supply_property_POWER_SUPPLY_PROP_ONLINE,
    bindings::power_supply_property_POWER_SUPPLY_PROP_USB_TYPE,
    bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_MAX_DESIGN,
    bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_MIN_DESIGN,
    bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_AVG,
];

static BATTERY: Table<bindings::power_supply_desc> = Table(bindings::power_supply_desc {
    name: c"rk817-battery".as_ptr(),
    type_: bindings::power_supply_type_POWER_SUPPLY_TYPE_BATTERY,
    properties: BATTERY_PROPERTIES.as_ptr(),
    num_properties: BATTERY_PROPERTIES.len(),
    get_property: Some(battery_get),
    set_property: Some(battery_set),
    property_is_writeable: Some(battery_writeable),
    // SAFETY: All-zero is a description with nothing else in it.
    ..unsafe { zeroed() }
});

static CHARGER: Table<bindings::power_supply_desc> = Table(bindings::power_supply_desc {
    name: c"rk817-charger".as_ptr(),
    type_: bindings::power_supply_type_POWER_SUPPLY_TYPE_USB,
    usb_types: 1 << bindings::power_supply_usb_type_POWER_SUPPLY_USB_TYPE_DCP | 1 << bindings::power_supply_usb_type_POWER_SUPPLY_USB_TYPE_UNKNOWN,
    properties: CHARGER_PROPERTIES.as_ptr(),
    num_properties: CHARGER_PROPERTIES.len(),
    get_property: Some(charger_get),
    // SAFETY: As above.
    ..unsafe { zeroed() }
});

/// What the files show and what the limit stands at; behind the chip's lock.
struct State {
    reading: gauge::Reading,
    /// The level at which charging stops, 100 for none.
    limit: i32,
    /// Charging is held back: the chip has been told to charge to the lowest voltage only.
    holding: bool,
    /// The driver is going: the reader ends.
    stop: bool,
    /// The system is asleep or on its way: the reader leaves the chip alone.
    paused: bool,
}

#[pin_data]
struct Chip {
    client: ARef<i2c::I2cClient>,
    board: gauge::Board,
    #[pin]
    state: Mutex<State>,
    /// Wakes the reader before its time: a new limit, a charger plugged or pulled, or the end.
    #[pin]
    wake: CondVar,
    /// Held by the reader while it talks to the chip, so that going to sleep can wait for it.
    #[pin]
    looking: Mutex<()>,
}

// SAFETY: The I2C device may be used from any thread, and the rest is behind the lock.
unsafe impl Send for Chip {}
// SAFETY: As above.
unsafe impl Sync for Chip {}

fn read(client: &i2c::I2cClient, register: u8, into: &mut [u8]) -> Result {
    transfer(client, &[register], into)
}

/// Writes up to seven registers from `register` on.
fn write(client: &i2c::I2cClient, register: u8, value: &[u8]) -> Result {
    let mut message = [register, 0, 0, 0, 0, 0, 0, 0];
    message[1..=value.len()].copy_from_slice(value);
    transfer(client, &message[..=value.len()], &mut [])
}

/// Sets the bits of `mask` in `register` to those of `value`; nothing is written if they are
/// so already (the C drivers' regmap_update_bits).
fn update(client: &i2c::I2cClient, register: u8, mask: u8, value: u8) -> Result {
    let mut old = [0];
    read(client, register, &mut old)?;
    let new = system::updated(old[0], mask, value);
    if new != old[0] {
        write(client, register, &[new])?;
    }
    Ok(())
}

impl Chip {
    fn read(&self, register: u8, into: &mut [u8]) -> Result {
        read(&self.client, register, into)
    }

    fn write(&self, register: u8, value: &[u8]) -> Result {
        write(&self.client, register, value)
    }

    fn update(&self, register: u8, mask: u8, value: u8) -> Result {
        update(&self.client, register, mask, value)
    }

    /// Which of its events may pull the interrupt line: the three mask registers. (regmap-irq
    /// writes them for rk817_irq_chip, rk8xx-core.c:646: a set bit keeps an event quiet.)
    fn mask(&self, masks: [u8; 3]) -> Result {
        for (i, mask) in masks.into_iter().enumerate() {
            self.write(sys::INT_STS0 + 1 + 2 * i as u8, &[mask])?;
        }
        Ok(())
    }

    /// Reads the gauge and the charger.
    fn look(&self) -> Result<gauge::Raw> {
        let (mut one, mut two, mut four, mut calib) = ([0; 1], [0; 2], [0; 4], [0; 4]);
        let mut raw = gauge::Raw::default();
        self.read(reg::ADC_CONFIG1, &mut one)?;
        let config = one[0];
        self.read(reg::CAL_OFFSET, &mut two)?;
        raw.zero = u16::from_be_bytes(two);
        self.read(reg::IOFFSET, &mut two)?;
        raw.measured_zero = u16::from_be_bytes(two);
        self.read(reg::Q_PRES, &mut four)?;
        raw.charge = u32::from_be_bytes(four);
        self.read(reg::BAT_VOL, &mut two)?;
        raw.voltage = u16::from_be_bytes(two);
        self.read(reg::BAT_CUR, &mut two)?;
        raw.current = i16::from_be_bytes(two);
        self.read(reg::USB_VOL, &mut two)?;
        raw.input = u16::from_be_bytes(two);
        self.read(reg::VCALIB0, &mut calib)?;
        raw.calib = (u16::from_be_bytes([calib[0], calib[1]]), u16::from_be_bytes([calib[2], calib[3]]));
        self.read(reg::FULL, &mut four[..3])?;
        raw.full_mah = u32::from_le_bytes([four[0], four[1], four[2], 0]);
        self.read(reg::CHRG_OUT, &mut one)?;
        raw.chrg_out = one[0];
        self.read(reg::CHRG_STS, &mut one)?;
        raw.chrg_sts = one[0];
        self.read(reg::SYS_STS, &mut one)?;
        raw.sys_sts = one[0];
        let fresh = config & reg::CALIB_UPD != 0;
        if let Some(zero) = gauge::zero(&raw, fresh) {
            self.write(reg::CAL_OFFSET, &zero.to_be_bytes())?;
        }
        if fresh {
            self.write(reg::ADC_CONFIG1, &[config | reg::CALIB_UPD])?; // seen: writing the bit clears it
        }
        Ok(raw)
    }

    /// Tells the chip to charge to `uv`; the rest of the register stays as it is read now.
    fn charge_to(&self, uv: i32) -> Result {
        let mut one = [0; 1];
        self.read(reg::CHRG_OUT, &mut one)?;
        let new = gauge::with_charge_voltage(one[0], uv).ok_or(EINVAL)?;
        if new != one[0] {
            self.write(reg::CHRG_OUT, &[new])?;
        }
        Ok(())
    }

    /// One look at the chip: what the files show from now on, and the limit kept. True if
    /// something changed that programs want to hear of.
    fn refresh(&self) -> Result<bool> {
        let reading = gauge::reading(&self.look()?, &self.board);
        let mut state = self.state.lock();
        let before = core::mem::replace(&mut state.reading, reading);
        let hold = self.board.charge_uv != 0 && gauge::hold(state.holding, reading.level, state.limit, reading.plugged);
        if hold != state.holding {
            // The board's voltage is checked when the driver starts, the low one is the chip's lowest.
            self.charge_to(if hold { gauge::HOLD_UV } else { self.board.charge_uv })?;
            state.holding = hold;
            return Ok(true);
        }
        // `draining` decides between charging and discharging (`battery_get`), which the lights follow.
        Ok((before.level, before.plugged, before.charger, before.present, before.draining) != (reading.level, reading.plugged, reading.charger, reading.present, reading.draining))
    }

    /// Before the system goes down or the driver goes: the battery charges fully again, for
    /// whatever starts next.
    fn release(&self) {
        let mut state = self.state.lock();
        (state.stop, state.limit) = (true, 100);
        if core::mem::take(&mut state.holding) {
            if let Err(e) = self.charge_to(self.board.charge_uv) {
                pr_err!("rk817_rs: charging voltage not set back: {:?}\n", e);
            }
        }
        drop(state);
        self.wake.notify_all();
    }
}

/// Reads the chip every eight seconds until the driver goes.
unsafe extern "C" fn reader(work: *mut bindings::work_struct) {
    // SAFETY: `work` is the field of a live `Supplies`: the driver waits for this function to
    // end before it frees them. `Opaque` does not change the field's address.
    let supplies = unsafe { &*container_of!(work.cast::<Opaque<bindings::work_struct>>(), Supplies, work_of) };
    let chip = &supplies.chip;
    let mut failing = false;
    loop {
        let looking = chip.looking.lock();
        let paused = chip.state.lock().paused;
        match if paused { Ok(false) } else { chip.refresh() } {
            Ok(changed) => {
                failing = false;
                if changed {
                    supplies.changed();
                }
            }
            // Said once, not every eight seconds.
            Err(e) if !failing => {
                failing = true;
                pr_warn!("rk817_rs: chip not read: {:?}\n", e);
            }
            Err(_) => {}
        }
        drop(looking);
        let mut state = chip.state.lock();
        if state.stop {
            break;
        }
        let _ = chip.wake.wait_interruptible_timeout(&mut state, msecs_to_jiffies(EVERY_MS));
        if state.stop {
            break;
        }
    }
}

/// The chip of a power supply's callback.
///
/// # Safety
///
/// `supply` is one of the two that `probe` registered, and is still registered.
unsafe fn chip_of<'a>(supply: *mut bindings::power_supply) -> &'a Chip {
    // SAFETY: Both are registered with the `Chip`, which outlives them.
    unsafe { &*bindings::power_supply_get_drvdata(supply).cast::<Chip>() }
}

unsafe extern "C" fn battery_get(supply: *mut bindings::power_supply, property: Property, value: *mut bindings::power_supply_propval) -> c_int {
    // SAFETY: The power-supply core calls this for a registered supply.
    let chip = unsafe { chip_of(supply) };
    let state = chip.state.lock();
    let (r, board) = (&state.reading, &chip.board);
    let answer = match property {
        bindings::power_supply_property_POWER_SUPPLY_PROP_PRESENT => r.present as i32,
        bindings::power_supply_property_POWER_SUPPLY_PROP_STATUS => (match r.charger {
            _ if r.draining => bindings::POWER_SUPPLY_STATUS_DISCHARGING,
            // Held at the limit with a charger in: what programs know as "not charging".
            _ if state.holding => bindings::POWER_SUPPLY_STATUS_NOT_CHARGING,
            Charger::Off => bindings::POWER_SUPPLY_STATUS_NOT_CHARGING,
            Charger::Dead | Charger::Trickle | Charger::Charging => bindings::POWER_SUPPLY_STATUS_CHARGING,
            Charger::Finished => bindings::POWER_SUPPLY_STATUS_FULL,
            Charger::Fault => bindings::POWER_SUPPLY_STATUS_UNKNOWN,
        }) as i32,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_TYPE => (match r.charger {
            Charger::Off | Charger::Finished => bindings::power_supply_charge_type_POWER_SUPPLY_CHARGE_TYPE_NONE,
            Charger::Trickle => bindings::power_supply_charge_type_POWER_SUPPLY_CHARGE_TYPE_TRICKLE,
            Charger::Dead | Charger::Charging => bindings::power_supply_charge_type_POWER_SUPPLY_CHARGE_TYPE_STANDARD,
            Charger::Fault => bindings::power_supply_charge_type_POWER_SUPPLY_CHARGE_TYPE_UNKNOWN,
        }) as i32,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_FULL => r.full_uah,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_FULL_DESIGN => board.design_uah,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_EMPTY_DESIGN => 0,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_NOW => r.now_uah,
        // With charging held this would say the low voltage it is held with: the battery's own.
        bindings::power_supply_property_POWER_SUPPLY_PROP_CONSTANT_CHARGE_VOLTAGE_MAX if state.holding => board.charge_uv,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CONSTANT_CHARGE_VOLTAGE_MAX => r.charge_volt_uv,
        bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_AVG => r.volt_uv,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CONSTANT_CHARGE_CURRENT_MAX => r.charge_cur_ua,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CURRENT_AVG => r.cur_ua,
        bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_MIN_DESIGN => board.min_uv,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CAPACITY => r.level,
        bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_MAX_DESIGN => board.max_uv,
        bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_CONTROL_END_THRESHOLD => state.limit,
        _ => return EINVAL.to_errno(),
    };
    // SAFETY: `value` is the core's place for the answer.
    unsafe { (*value).intval = answer };
    0
}

unsafe extern "C" fn battery_set(supply: *mut bindings::power_supply, property: Property, value: *const bindings::power_supply_propval) -> c_int {
    // SAFETY: As in `battery_get`; `value` holds what was written.
    let (chip, new) = unsafe { (chip_of(supply), (*value).intval) };
    if property != bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_CONTROL_END_THRESHOLD || !(1..=100).contains(&new) {
        return EINVAL.to_errno();
    }
    if chip.board.charge_uv == 0 && new < 100 {
        return ENODEV.to_errno(); // the board does not say what to charge to: nothing to go back to
    }
    chip.state.lock().limit = new;
    chip.wake.notify_all(); // the reader applies it at once
    0
}

unsafe extern "C" fn battery_writeable(_supply: *mut bindings::power_supply, property: Property) -> c_int {
    (property == bindings::power_supply_property_POWER_SUPPLY_PROP_CHARGE_CONTROL_END_THRESHOLD) as c_int
}

unsafe extern "C" fn charger_get(supply: *mut bindings::power_supply, property: Property, value: *mut bindings::power_supply_propval) -> c_int {
    // SAFETY: As in `battery_get`.
    let chip = unsafe { chip_of(supply) };
    let state = chip.state.lock();
    let answer = match property {
        bindings::power_supply_property_POWER_SUPPLY_PROP_ONLINE => state.reading.plugged as i32,
        bindings::power_supply_property_POWER_SUPPLY_PROP_USB_TYPE => bindings::power_supply_usb_type_POWER_SUPPLY_USB_TYPE_DCP as i32,
        // The C driver's numbers for what the input takes.
        bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_MAX_DESIGN => 5_500_000,
        bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_MIN_DESIGN => 3_800_000,
        bindings::power_supply_property_POWER_SUPPLY_PROP_VOLTAGE_AVG => state.reading.input_uv,
        _ => return EINVAL.to_errno(),
    };
    // SAFETY: As in `battery_get`.
    unsafe { (*value).intval = answer };
    0
}

/// The interrupt thread: the chip pulled its line. One line for the power key, the alarm and
/// the charger's plug (the C drivers get one each from regmap-irq, which reads and acknowledges
/// the same registers the same way).
unsafe extern "C" fn interrupt(_irq: c_int, data: *mut c_void) -> bindings::irqreturn_t {
    // SAFETY: `data` is the `Supplies` given to `request_threaded_irq`, which stay where they
    // are until `free_irq`; what is used of them here is not written after that request.
    let supplies = unsafe { &*data.cast::<Supplies>() };
    let chip = &supplies.chip;
    let mut six = [0; 6];
    if chip.read(sys::INT_STS0, &mut six).is_err() {
        // As in regmap-irq: nothing handled. The line is still pulled, so this runs again at
        // once; the kernel switches the line off after a hundred thousand of these. The pause
        // (not in the C driver) makes that a quarter of an hour of an unreadable chip, not a
        // moment of a bus that is not awake yet.
        fsleep(Delta::from_millis(10));
        return bindings::irqreturn::IRQ_NONE;
    }
    let events = system::events(six, supplies.down.load(Relaxed));
    if events.ack == [0; 3] {
        return bindings::irqreturn::IRQ_NONE;
    }
    let mut forgotten = true;
    for (i, bits) in events.ack.into_iter().enumerate() {
        if bits != 0 {
            // Writing a 1 makes the chip forget the event (regmap-irq's acknowledge).
            forgotten &= chip.write(sys::INT_STS0 + 2 * i as u8, &[bits]).is_ok();
        }
    }
    for down in events.key.into_iter().flatten() {
        supplies.down.store(down, Relaxed);
        // SAFETY: The key and the device are those of `probe`, alive while the line is requested.
        unsafe {
            // rk805-pwrkey.c, pwrkey_fall_irq and pwrkey_rise_irq.
            bindings::input_event(supplies.key, bindings::EV_KEY, bindings::KEY_POWER, down.into());
            bindings::input_event(supplies.key, bindings::EV_SYN, bindings::SYN_REPORT, 0);
            // Not in the C driver: a press while the system is on its way to sleep counts as a
            // reason to stay awake, so whoever asked for the sleep is told "busy" instead of
            // the press waiting in a queue until the next wake.
            bindings::pm_wakeup_dev_event(supplies.dev, 0, false);
        }
    }
    if events.alarm {
        // rtc-rk808.c, rk808_alarm_irq.
        let _ = chip.write(sys::RTC_STATUS, &[sys::RTC_STATUS_ALL]);
        // SAFETY: The clock is that of `probe`, registered until after `free_irq`.
        unsafe { bindings::rtc_update_irq(supplies.rtc, 1, (bindings::RTC_IRQF | bindings::RTC_AF) as usize) };
    }
    if events.plug {
        chip.wake.notify_all(); // the reader looks at once
        // SAFETY: A plain number, written by the sleep code; the device is that of `probe`.
        unsafe {
            // Pulled on the way to the light sleep: that is called off, as by the key.
            if bindings::pm_suspend_target_state == PM_SUSPEND_TO_IDLE {
                bindings::pm_wakeup_dev_event(supplies.dev, 0, false);
            }
        }
    }
    // An event the chip could not be made to forget keeps the line pulled: that must count as
    // unhandled, or this thread would run for ever.
    if forgotten {
        bindings::irqreturn::IRQ_HANDLED
    } else {
        fsleep(Delta::from_millis(10));
        bindings::irqreturn::IRQ_NONE
    }
}

/// The power key, as in rk805-pwrkey.c (name and all, for programs that look for it).
fn register_key(dev: *mut bindings::device) -> Result<*mut bindings::input_dev> {
    // SAFETY: `dev` is the bound device; the input device is set up before it is registered.
    unsafe {
        let key = bindings::devm_input_allocate_device(dev);
        if key.is_null() {
            return Err(ENOMEM);
        }
        (*key).name = c"rk805 pwrkey".as_ptr();
        (*key).phys = c"rk805_pwrkey/input0".as_ptr();
        (*key).id.bustype = bindings::BUS_HOST as u16;
        bindings::input_set_capability(key, bindings::EV_KEY, bindings::KEY_POWER);
        to_result(bindings::input_register_device(key))?;
        Ok(key)
    }
}

/// Linux has ended and every device is shut down: the chip takes the tablet's power away
/// (rk8xx-core.c, rk808_power_off). The C driver does this a step later, where nothing may sleep.
unsafe extern "C" fn power_off(data: *mut bindings::sys_off_data) -> c_int {
    // SAFETY: The kernel hands over the device that `probe` registered this for, still bound.
    let client = unsafe { client_of((*data).dev) };
    if let Err(e) = update(client, sys::SYS_CFG3, sys::DEV_OFF, sys::DEV_OFF) {
        pr_err!("rk817_rs: not switched off: {:?}\n", e);
    }
    bindings::NOTIFY_DONE as c_int // still on: the firmware is asked next
}

// ---- The clock: drivers/rtc/rtc-rk808.c. Its callbacks get the chip's device and need nothing
// but the bus, so they do not depend on the rest of the driver being there.

/// The I2C device behind a clock callback's `dev`.
///
/// # Safety
///
/// `dev` is the device the clock was registered for.
unsafe fn client_of<'a>(dev: *mut bindings::device) -> &'a i2c::I2cClient {
    // SAFETY: That device is the one inside an I2C client, which the kernel crate's type wraps
    // without adding anything (see `transfer.rs`); it outlives the clock registered under it.
    unsafe { &*container_of!(dev, bindings::i2c_client, dev).cast::<i2c::I2cClient>() }
}

fn to_tm(time: &Time, tm: &mut bindings::rtc_time) {
    (tm.tm_sec, tm.tm_min, tm.tm_hour) = (time.second.into(), time.minute.into(), time.hour.into());
    (tm.tm_mday, tm.tm_mon, tm.tm_year, tm.tm_wday) = (time.day.into(), time.month as c_int - 1, time.year as c_int + 100, time.weekday.into());
}

/// The clock keeps the years 2000 to 2099.
fn from_tm(tm: &bindings::rtc_time) -> Result<Time> {
    if !(100..200).contains(&tm.tm_year) {
        return Err(EINVAL);
    }
    Ok(Time {
        second: tm.tm_sec as u8,
        minute: tm.tm_min as u8,
        hour: tm.tm_hour as u8,
        day: tm.tm_mday as u8,
        month: tm.tm_mon as u8 + 1,
        year: (tm.tm_year - 100) as u8,
        weekday: tm.tm_wday as u8,
    })
}

fn errno(result: Result) -> c_int {
    result.map_or_else(|e| e.to_errno(), |()| 0)
}

unsafe extern "C" fn read_time(dev: *mut bindings::device, tm: *mut bindings::rtc_time) -> c_int {
    // SAFETY: The clock core calls this for the registered clock, with room for the time.
    let (client, tm) = unsafe { (client_of(dev), &mut *tm) };
    errno((|| {
        // rk808_rtc_readtime: setting and clearing this bit copies the running time into the
        // registers that are read.
        update(client, sys::RTC_CTRL, sys::RTC_GET_TIME, sys::RTC_GET_TIME)?;
        update(client, sys::RTC_CTRL, sys::RTC_GET_TIME, 0)?;
        let mut registers = [0; 7];
        read(client, sys::SECONDS, &mut registers)?;
        to_tm(&Time::from_registers(&registers), tm);
        Ok(())
    })())
}

unsafe extern "C" fn set_time(dev: *mut bindings::device, tm: *mut bindings::rtc_time) -> c_int {
    // SAFETY: As in `read_time`.
    let (client, tm) = unsafe { (client_of(dev), &*tm) };
    errno((|| {
        let registers = from_tm(tm)?.registers();
        // rk808_rtc_set_time: the clock stands still while its seven registers are written.
        update(client, sys::RTC_CTRL, sys::RTC_STOP, sys::RTC_STOP)?;
        let written = write(client, sys::SECONDS, &registers);
        update(client, sys::RTC_CTRL, sys::RTC_STOP, 0)?; // also when the write failed
        written
    })())
}

unsafe extern "C" fn read_alarm(dev: *mut bindings::device, alarm: *mut bindings::rtc_wkalrm) -> c_int {
    // SAFETY: As in `read_time`.
    let (client, alarm) = unsafe { (client_of(dev), &mut *alarm) };
    errno((|| {
        // rk808_rtc_readalarm.
        let (mut registers, mut int) = ([0; 6], [0]);
        read(client, sys::ALARM_SECONDS, &mut registers)?;
        read(client, sys::RTC_INT, &mut int)?;
        to_tm(&Time::from_registers(&registers), &mut alarm.time);
        alarm.enabled = (int[0] & sys::RTC_INT_ALARM != 0).into();
        Ok(())
    })())
}

unsafe extern "C" fn set_alarm(dev: *mut bindings::device, alarm: *mut bindings::rtc_wkalrm) -> c_int {
    // SAFETY: As in `read_time`.
    let (client, alarm) = unsafe { (client_of(dev), &*alarm) };
    errno((|| {
        let registers = from_tm(&alarm.time)?.registers();
        // rk808_rtc_setalarm: alarm off, its six registers, alarm on if asked for.
        update(client, sys::RTC_INT, sys::RTC_INT_ALARM, 0)?;
        write(client, sys::ALARM_SECONDS, &registers[..6])?;
        if alarm.enabled != 0 {
            update(client, sys::RTC_INT, sys::RTC_INT_ALARM, sys::RTC_INT_ALARM)?;
        }
        Ok(())
    })())
}

unsafe extern "C" fn alarm_irq_enable(dev: *mut bindings::device, enabled: c_uint) -> c_int {
    // SAFETY: As in `read_time`.
    let client = unsafe { client_of(dev) };
    // rk808_rtc_alarm_irq_enable.
    errno(update(client, sys::RTC_INT, sys::RTC_INT_ALARM, if enabled != 0 { sys::RTC_INT_ALARM } else { 0 }))
}

static CLOCK: Table<bindings::rtc_class_ops> = Table(bindings::rtc_class_ops {
    read_time: Some(read_time),
    set_time: Some(set_time),
    read_alarm: Some(read_alarm),
    set_alarm: Some(set_alarm),
    alarm_irq_enable: Some(alarm_irq_enable),
    // SAFETY: All-zero is a clock that can do nothing else.
    ..unsafe { zeroed() }
});

/// Starts the clock if it stands, and registers it (rk808_rtc_probe).
fn register_clock(dev: *mut bindings::device, client: &i2c::I2cClient) -> Result<*mut bindings::rtc_device> {
    update(client, sys::RTC_CTRL, sys::RTC_STOP | sys::RTC_READSEL, sys::RTC_READSEL)?;
    write(client, sys::RTC_STATUS, &[sys::RTC_STATUS_ALL])?;
    // The module itself, as the kernel's `module!` names it; the clock holds on to it.
    #[allow(improper_ctypes)]
    extern "C" {
        static __this_module: Opaque<bindings::module>;
    }
    // SAFETY: `dev` is the bound device, which the clock is tied to; the callbacks are static.
    unsafe {
        let rtc = from_err_ptr(bindings::devm_rtc_allocate_device(dev))?;
        (*rtc).ops = &CLOCK.0;
        // Not in the C driver, which takes any year: the clock has two digits for it, 2000 to 2099.
        ((*rtc).range_min, (*rtc).range_max) = (946_684_800, 4_102_444_799);
        to_result(bindings::__devm_rtc_register_device(__this_module.get(), rtc))?;
        Ok(rtc)
    }
}

// ---- Sleep. The kernel crate of 7.4 gives a driver no callbacks for it, so the C structure is
// filled in by hand and hung on the driver in `probe`.

/// The one chip of the tablet, for the two callbacks below; null while no driver is bound.
static SUPPLIES: AtomicPtr<Supplies> = AtomicPtr::new(ptr::null_mut());

unsafe extern "C" fn suspend(_dev: *mut bindings::device) -> c_int {
    // SAFETY: Set while the driver is bound; the device's lock, which the caller holds, keeps
    // it bound during this call.
    match unsafe { SUPPLIES.load(Relaxed).as_ref() } {
        Some(supplies) => errno(supplies.sleep()),
        None => 0,
    }
}

unsafe extern "C" fn resume(_dev: *mut bindings::device) -> c_int {
    // SAFETY: As in `suspend`.
    if let Some(supplies) = unsafe { SUPPLIES.load(Relaxed).as_ref() } {
        supplies.wake_up();
    }
    0
}

static SLEEP: Table<bindings::dev_pm_ops> = Table(bindings::dev_pm_ops {
    suspend: Some(suspend),
    resume: Some(resume),
    // SAFETY: All-zero is a set of no callbacks.
    ..unsafe { zeroed() }
});

/// One number of a device tree node.
fn number(node: *mut bindings::fwnode_handle, name: &CStr) -> Result<u32> {
    let mut value = 0;
    // SAFETY: `node` is a live node, `value` room for one number.
    to_result(unsafe { bindings::fwnode_property_read_u32_array(node, name.as_ptr(), &mut value, 1) })?;
    Ok(value)
}

/// What the device tree says of the battery: the sample resistor in the chip's node, and the
/// battery that node points to (the C driver's names, which it reads from a `charger` child).
fn board(dev: &device::Device<Bound>, charger: *mut bindings::fwnode_handle) -> Result<gauge::Board> {
    let res_div = if number(charger, c"rockchip,resistor-sense-micro-ohms")? == 20000 { 2 } else { 1 };
    // SAFETY: `charger` is a live node.
    let battery = from_err_ptr(unsafe { bindings::fwnode_find_reference(charger, c"monitored-battery".as_ptr(), 0) })?;
    let read = |name: &CStr| number(battery, name).map(|n| n as i32);
    let board = (|| {
        Ok::<_, Error>(gauge::Board {
            design_uah: read(c"charge-full-design-microamp-hours")?,
            res_div,
            min_uv: read(c"voltage-min-design-microvolt")?,
            max_uv: read(c"voltage-max-design-microvolt")?,
            // Only a voltage the chip can charge to counts; without one the limit is refused.
            charge_uv: read(c"constant-charge-voltage-max-microvolt").ok().filter(|&uv| gauge::with_charge_voltage(0, uv).is_some()).unwrap_or(0),
        })
    })();
    // SAFETY: The reference found above is given back.
    unsafe { bindings::fwnode_handle_put(battery) };
    let board = board?;
    if board.design_uah <= 0 || board.min_uv <= 0 || board.max_uv <= 0 {
        dev_err!(dev, "the battery's description lacks its capacity or voltages\n");
        return Err(EINVAL);
    }
    Ok(board)
}

kernel::module_i2c_driver! {
    type: Rk817,
    name: "rk817_rs",
    authors: ["Supernote Linux port"],
    description: "Battery gauge and charger of the RK817 power chip",
    license: "GPL v2",
}

kernel::of_device_table!(OF_TABLE, <Rk817 as i2c::Driver>::IdInfo, [(of::DeviceId::new(c"nomad,rk817-gauge"), ())]);

struct Rk817;

/// The chip with its work item and its two power supplies.
#[pin_data(PinnedDrop)]
struct Supplies {
    #[pin]
    chip: Chip,
    #[pin]
    work_of: Opaque<bindings::work_struct>,
    battery: *mut bindings::power_supply,
    charger: *mut bindings::power_supply,
    /// The chip's node, held for the supplies.
    node: *mut bindings::device_node,
    /// The chip's device, for telling the kernel of a key press.
    dev: *mut bindings::device,
    /// The chip's interrupt line once it is requested, else 0; with it come the key and the clock.
    irq: u32,
    key: *mut bindings::input_dev,
    rtc: *mut bindings::rtc_device,
    /// What the power key was last reported as.
    down: AtomicBool,
}

// SAFETY: The supplies and the node may be used from any thread.
unsafe impl Send for Supplies {}
// SAFETY: As above.
unsafe impl Sync for Supplies {}

impl Supplies {
    /// Tells programs that the battery's files have something new.
    fn changed(&self) {
        for supply in [self.battery, self.charger] {
            if !supply.is_null() {
                // SAFETY: Registered in `probe` and not unregistered before the reader has ended.
                unsafe { bindings::power_supply_changed(supply) };
            }
        }
    }

    /// The system goes to sleep: the chip is left alone from here on, and only the key and the
    /// alarm may wake it.
    fn sleep(&self) -> Result {
        let chip = &self.chip;
        // In deep sleep the firmware may pull the chip's sleep pin. What the chip does then is
        // set in this field, which this driver does not manage (see the top of the file):
        // anything but "nothing" would switch rails by settings left by Android, or the tablet off.
        let mut cfg = [0];
        chip.read(sys::SYS_CFG3, &mut cfg)?;
        // SAFETY: A plain number, written by the sleep code before it calls the drivers.
        let kind = unsafe { bindings::pm_suspend_target_state };
        if kind == PM_SUSPEND_MEM && cfg[0] & sys::SLPPIN_MASK != 0 {
            pr_err!("rk817_rs: the chip's sleep pin has a function ({:#x}): no deep sleep\n", cfg[0]);
            return Err(EBUSY);
        }
        chip.state.lock().paused = true;
        drop(chip.looking.lock()); // a look that is under way ends first
        let result = (|| {
            // Nobody watches the level while the tablet sleeps, so a limit is kept by charging
            // to the lowest voltage for that time (the same write as in `refresh`); the first
            // look after waking decides anew.
            let mut state = chip.state.lock();
            if state.limit < 100 && chip.board.charge_uv != 0 && !state.holding {
                chip.charge_to(gauge::HOLD_UV)?;
                state.holding = true;
            }
            drop(state);
            // A charger plugged in or pulled must not wake the tablet: it would then stay awake.
            // Pulled in the light sleep it must: `sleepd` then sends the tablet to the deep one.
            // (The C drivers leave these two lines open; the value is regmap-irq's for a line
            // that is switched off.)
            if self.irq != 0 {
                let masks = if kind == PM_SUSPEND_TO_IDLE { system::MASK_ASLEEP_LIGHT } else { system::MASK_ASLEEP };
                chip.write(sys::INT_MSK1, &[masks[1]])?;
            }
            Ok(())
        })();
        if result.is_err() {
            self.wake_up(); // the sleep is called off, and nobody else tells us
        }
        result
    }

    /// Awake again: the charger's plug speaks again, and the reader looks at once.
    fn wake_up(&self) {
        if self.irq != 0 {
            if let Err(e) = self.chip.write(sys::INT_MSK1, &[system::MASK_AWAKE[1]]) {
                pr_err!("rk817_rs: the charger's plug stays unheard: {:?}\n", e);
            }
        }
        self.chip.state.lock().paused = false;
        self.chip.wake.notify_all();
    }
}

#[pinned_drop]
impl PinnedDrop for Supplies {
    fn drop(self: Pin<&mut Self>) {
        // The device's lock is held here as it is around the sleep callbacks, so none is running.
        SUPPLIES.store(ptr::null_mut(), Relaxed);
        if self.irq != 0 {
            // SAFETY: Requested in `probe` with this pointer; afterwards the handler does not run.
            unsafe { bindings::free_irq(self.irq, ptr::from_ref(&*self).cast_mut().cast()) };
            // Nothing listens any more: every event quiet, as regmap-irq leaves an unused chip.
            let _ = self.chip.mask([0xff; 3]);
        }
        self.chip.release();
        // SAFETY: The work item was set up in `probe`; after this the reader does not run. The
        // supplies go before the chip that their callbacks use, and the node last.
        unsafe {
            bindings::cancel_work_sync(self.work_of.get());
            for supply in [self.battery, self.charger] {
                if !supply.is_null() {
                    bindings::power_supply_unregister(supply);
                }
            }
            bindings::of_node_put(self.node);
        }
    }
}

struct Rk817Data(Pin<KBox<Supplies>>);

impl i2c::Driver for Rk817 {
    type IdInfo = ();
    type Data<'bound> = Rk817Data;
    const OF_ID_TABLE: Option<of::IdTable<Self::IdInfo>> = Some(&OF_TABLE);

    fn probe<'bound>(
        idev: &'bound i2c::I2cClient<Core<'_>>,
        _info: Option<&'bound Self::IdInfo>,
    ) -> impl PinInit<Self::Data<'bound>, Error> + 'bound {
        let bound: &'bound i2c::I2cClient<Bound> = idev;
        let dev: &'bound device::Device<Bound> = bound.as_ref();
        // A transparent wrapper around the C structure, whose address the kernel crate does
        // not hand out to modules.
        let raw_dev = ptr::from_ref(dev).cast_mut().cast::<bindings::device>();

        let mut name = [0; 2];
        transfer(bound, &[reg::ID], &mut name)?;
        if u16::from_be_bytes(name) & 0xfff0 != 0x8170 {
            dev_err!(dev, "not an RK817: {:#x}\n", u16::from_be_bytes(name));
            return Err(ENODEV);
        }
        // SAFETY: `raw_dev` is the bound device; its node is live while it is bound.
        let node = unsafe { bindings::of_node_get((*raw_dev).of_node) };
        if node.is_null() {
            return Err(ENODEV);
        }
        // SAFETY: `node` is live: this function holds it (and gives it back if it fails below).
        let fwnode = unsafe { &raw mut (*node).fwnode };
        let board = board(dev, fwnode).inspect_err(|_| unsafe { bindings::of_node_put(node) })?;

        let supplies = KBox::pin_init(
            try_pin_init!(Supplies {
                chip <- pin_init!(Chip {
                    client: bound.into(),
                    board,
                    state <- new_mutex!(State { reading: gauge::Reading::default(), limit: 100, holding: false, stop: false, paused: false }),
                    wake <- new_condvar!(),
                    looking <- new_mutex!(()),
                }),
                // SAFETY: `slot` is the place for a work item; `reader` matches its signature.
                work_of <- Opaque::ffi_init(|slot| unsafe {
                    bindings::init_work_with_key(slot, Some(reader), false, c"rk817_rs".as_ptr(), static_lock_class!().as_ptr())
                }),
                battery: ptr::null_mut(),
                charger: ptr::null_mut(),
                node,
                dev: raw_dev,
                irq: 0,
                key: ptr::null_mut(),
                rtc: ptr::null_mut(),
                down: AtomicBool::new(false),
            }? Error),
            GFP_KERNEL,
        )
        .inspect_err(|_| unsafe { bindings::of_node_put(node) })?;
        let mut supplies = supplies;

        // The first look, so that the files have something to show from the start. A chip
        // that was left charging to the low voltage (a crash while the level was held) counts
        // as held, and is let go at the first look unless a limit asks for it again.
        let first = supplies.chip.look()?;
        let reading = gauge::reading(&first, &supplies.chip.board);
        {
            let mut state = supplies.chip.state.lock();
            state.reading = reading;
            state.holding = board.charge_uv > gauge::HOLD_UV && reading.charge_volt_uv == gauge::HOLD_UV;
        }
        dev_info!(
            dev,
            "battery at {} %, {} of {} mAh, {} mV, {} mA, charger {}\n",
            reading.level,
            reading.now_uah / 1000,
            reading.full_uah / 1000,
            reading.volt_uv / 1000,
            reading.cur_ua / 1000,
            if reading.plugged { "in" } else { "out" }
        );

        let chip: *const Chip = &supplies.chip;
        // SAFETY: All-zero is a configuration with nothing in it.
        let config = bindings::power_supply_config { fwnode, drv_data: chip.cast_mut().cast(), ..unsafe { zeroed() } };
        // SAFETY: The descriptions are static, `config` is only read during the call, and the
        // supplies are unregistered in `Supplies::drop` before the chip goes. Only the two
        // pointers are written, which nothing else reads yet.
        unsafe {
            let slots = Pin::get_unchecked_mut(supplies.as_mut());
            slots.battery = from_err_ptr(bindings::power_supply_register(raw_dev, &BATTERY.0, &config))?;
            slots.charger = from_err_ptr(bindings::power_supply_register(raw_dev, &CHARGER.0, &config))?;
        }

        // clk-rk808.c, rk817_clkout2_enable.
        supplies.chip.update(sys::SYS_CFG1, sys::CLK32K_OUT2, sys::CLK32K_OUT2)?;
        // SAFETY: The callback is static and uses nothing but the device, which outlives its
        // registration: the kernel takes that back when the driver is unbound.
        to_result(unsafe {
            bindings::devm_register_sys_off_handler(
                raw_dev,
                bindings::sys_off_mode_SYS_OFF_MODE_POWER_OFF_PREPARE,
                bindings::SYS_OFF_PRIO_HIGH as c_int,
                Some(power_off),
                ptr::null_mut(),
            )
        })?;

        // The interrupt line, and with it the power key and the clock. A device tree without
        // the line gives the gauge alone, as before.
        match transfer::irq(bound) {
            Err(_) => dev_info!(dev, "no interrupt line described: no power key, no clock\n"),
            Ok(irq) => {
                let chip = &supplies.chip;
                // rk8xx-core.c, rk817_pre_init_reg (lines 286-288): the line is low when
                // something happened; warn at 105 degrees, off at 140. Both are what Android's
                // driver sets too, so on this tablet neither is a change.
                chip.update(sys::GPIO_INT_CFG, sys::INT_POL, 0)?;
                chip.update(sys::SYS_CFG1, sys::HOT_MASK, sys::HOT_105_OFF_140)?;
                // regmap-irq with rk817_irq_chip (init_ack_masked): every event quiet, and what
                // happened before now forgotten.
                chip.mask([0xff; 3])?;
                let mut six = [0; 6];
                chip.read(sys::INT_STS0, &mut six)?;
                for i in [0, 2, 4] {
                    if six[i] != 0 {
                        chip.write(sys::INT_STS0 + i as u8, &[six[i]])?;
                    }
                }
                let key = register_key(raw_dev)?;
                let rtc = register_clock(raw_dev, bound)?;
                // SAFETY: Only these fields are written, which nothing else reads before the
                // line is requested. The handler gets the `Supplies`, which are freed only
                // after `free_irq` in their `drop`.
                unsafe {
                    let slots = Pin::get_unchecked_mut(supplies.as_mut());
                    (slots.key, slots.rtc) = (key, rtc);
                    to_result(bindings::request_threaded_irq(
                        irq,
                        None,
                        Some(interrupt),
                        bindings::IRQF_ONESHOT as usize,
                        c"rk817_rs".as_ptr(),
                        ptr::from_mut(slots).cast(),
                    ))?;
                    slots.irq = irq;
                }
                // The lines the C drivers ask for: rk805-pwrkey the key's two, rtc-rk808 the
                // alarm, rk817_charger the plug's two (rk8xx-core.c:36-62).
                supplies.chip.mask(system::MASK_AWAKE)?;
            }
        }

        let slots: *const Supplies = &*supplies;
        SUPPLIES.store(slots.cast_mut(), Relaxed);
        // SAFETY: The work item is initialised. `raw_dev` is bound to this driver, whose C
        // structure is the module's own; the callbacks are static and look at `SUPPLIES`.
        unsafe {
            (*(*raw_dev).driver).pm = &SLEEP.0;
            bindings::queue_work_on(bindings::wq_misc_consts_WORK_CPU_UNBOUND as c_int, bindings::system_dfl_wq, supplies.work_of.get());
        }
        Ok(Rk817Data(supplies))
    }

    fn shutdown<'bound>(_idev: &'bound i2c::I2cClient<Core<'_>>, this: Pin<&Self::Data<'bound>>) {
        this.0.chip.release();
    }
}
