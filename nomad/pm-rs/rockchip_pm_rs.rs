// SPDX-License-Identifier: GPL-2.0
//! Tells the tablet's firmware how to sleep, for the deep sleep ("deep" in
//! /sys/power/mem_sleep) in which the firmware switches the processor off.
//!
//! Rockchip's firmware (BL31, a part of the boot loader that stays in memory) takes these
//! settings by calls of its own; without them it does not know that a pin may wake the tablet.
//! This is Rockchip's driver drivers/soc/rockchip/rockchip_pm_config.c (in Rockchip's kernels,
//! and in the PineNote's) with the calls of drivers/firmware/rockchip_sip.c that it uses, written
//! again in Rust. The C driver reads its numbers from a device tree node "rockchip-suspend";
//! here they are module parameters whose defaults are the numbers of the tablet's own Android,
//! so that the device tree has no node the boot loader might look at.
//!
//! The supplies that stay on in the sleep ("regulator-on-in-mem") are set here too, with the two
//! registers that the kernel's rk808-regulator driver has for it: no driver here looks after the
//! power chip's supplies otherwise (see pmic-rs). The firmware puts the chip to sleep with the
//! processor, and as the chip starts, its core logic and the supplies of the power controller go
//! off then: a tablet that nothing wakes, not even its power key.
//!
//! Left out, each for a reason of its own:
//! - "virtual power off", "pwm-regulator-config", "apios-suspend": the tablet's Android sets none;
//! - the "power-ctrl" pins: none either; the call that ends their (empty) list is made.
//!
//! `ultra=1` asks for the firmware's deepest sleep instead ("ultra", a kind of its own in Android's
//! /sys/power/mem_sleep): the power controller goes off too and only the memory and the switch
//! that wakes the tablet keep their supplies. Waking up is then a start of the processor from its
//! very first step, by the boot loader's own first stage: it needs the stock boot loader, and a
//! processor supply that stays on (the device tree's `vdd_cpu`).
//!
//! Loading it changes nothing by itself: the light sleep ("s2idle") never asks the firmware.
//! init loads it at every start, unless /cache/mainline/light-sleep exists.

use core::{
    ffi::{
        c_int,
        c_void, //
    },
    mem::zeroed,
    ptr,
};
use kernel::{
    bindings,
    error::to_result,
    prelude::*,
    types::Opaque, //
};

mod trace;

module! {
    type: RockchipPm,
    name: "rockchip_pm_rs",
    authors: ["Supernote Linux port"],
    description: "Sleep settings for Rockchip's firmware",
    license: "GPL v2",
    params: {
        sleep_mode: u32 {
            default: 0x4e6,
            description: "What goes off in deep sleep (rockchip,sleep-mode-config; bits in dt-bindings/suspend/rockchip-rk3568.h of Rockchip's kernel)",
        },
        wakeup: u32 {
            default: 0x10,
            description: "What may wake the tablet (rockchip,wakeup-config; 0x10 is the pins)",
        },
        debug: u32 {
            default: 0,
            description: "The firmware reports each sleep on the serial port (rockchip,sleep-debug-en), whose clock Linux has stopped by then",
        },
        ultra: u32 {
            default: 0,
            description: "1: the firmware's deepest sleep, in which the power controller goes off too",
        },
        rails: u32 {
            default: 0,
            description: "Supplies that stay on in deep sleep: RK817_POWER_SLP_EN 0 (low byte: 1 logic, 2 GPU, 4 memory, 8 3.3 V, 0x10 LDO 9, 0x20 boost) and 1 (high byte: LDO 1 to 8). 0: as the tablet's Android has it, 0x2505, or 0x14 for ultra",
        },
        trace: u32 {
            default: 0,
            description: "1: note in the power chip's clock how far waking up gets (see trace.rs)",
        },
    },
}

/// The firmware's call for sleep settings (SIP_SUSPEND_MODE), and what can be set with it.
const SIP_SUSPEND_MODE: usize = 0x8200_0003;
const SUSPEND_MODE_CONFIG: usize = 0x01;
const WKUP_SOURCE_CONFIG: usize = 0x02;
const GPIO_POWER_CONFIG: usize = 0x04;
const SUSPEND_DEBUG_ENABLE: usize = 0x05;
const LINUX_PM_STATE: usize = 0x09;
/// Ends the list of "power-ctrl" pins.
const PM_INVALID_GPIO: usize = 0xffff;
/// `PM_SUSPEND_MEM` of linux/suspend.h, the same number in Rockchip's kernel.
const PM_SUSPEND_MEM: usize = 3;
/// `PM_SUSPEND_MEM_ULTRA`, which only the tablet's Android kernel has.
const PM_SUSPEND_MEM_ULTRA: usize = 5;

/// One setting; the firmware's answer is 0 if it took it (sip_smc_set_suspend_mode).
fn set(what: usize, first: usize, second: usize) -> isize {
    // SAFETY: Plain numbers in and out; the call comes back.
    let mut answer: bindings::arm_smccc_res = unsafe { zeroed() };
    // SAFETY: `answer` has room for the four numbers; the firmware is reached this way, which
    // `init` has checked.
    unsafe { bindings::__arm_smccc_smc(SIP_SUSPEND_MODE, what, first, second, 0, 0, 0, 0, &mut answer, ptr::null_mut()) };
    answer.a0 as isize
}

/// RK817_POWER_SLP_EN_REG(0) of the power chip, which is at 0x20 on bus 0.
const CHIP: u16 = 0x20;
const SLEEP_ENABLE: u8 = 0xb5;
/// Memory, core logic, and LDO 1 and 3 (the power controller's own): no sleep ends without them.
const VITAL: u32 = 0x0505;
/// The same for ultra: memory, and LDO 9, which feeds the switch that wakes the tablet
/// ("sleep_sta_ctl" in the vendor tree).
const VITAL_ULTRA: u32 = 0x0014;
/// RK817_LDO_ON_VSEL_REG(8) + 1: the voltage of LDO 9 in a sleep, in steps of 25 mV from 0.6 V.
const LDO9_ASLEEP: u8 = 0xdd;
const LDO9_3V3: u8 = 0x6c;

/// Says which supplies stay on in the sleep, and reads it back.
fn keep(rails: u32, ultra: bool) -> Result {
    let (vital, stock) = if ultra { (VITAL_ULTRA, 0x0014) } else { (VITAL, 0x2505) };
    let rails = if rails == 0 { stock } else { rails };
    if rails & vital != vital || rails > 0xffff {
        return Err(EINVAL);
    }
    // SAFETY: The adapter is held until it is put; `data` has room for the byte asked for.
    unsafe {
        let bus = bindings::i2c_get_adapter(0);
        if bus.is_null() {
            return Err(EPROBE_DEFER);
        }
        let byte = |register: u8, way: u32, value: u8| {
            let mut data: bindings::i2c_smbus_data = zeroed();
            data.byte = value;
            let kind = bindings::I2C_SMBUS_BYTE_DATA as c_int;
            to_result(bindings::i2c_smbus_xfer(bus, CHIP, 0, way as _, register, kind, &mut data)).map(|()| data.byte)
        };
        let result = (|| {
            let list = [(SLEEP_ENABLE, rails as u8), (SLEEP_ENABLE + 1, (rails >> 8) as u8), (LDO9_ASLEEP, LDO9_3V3)];
            for &(register, value) in &list[..if ultra { 3 } else { 2 }] {
                let was = byte(register, bindings::I2C_SMBUS_READ, 0)?;
                byte(register, bindings::I2C_SMBUS_WRITE, value)?;
                let is = byte(register, bindings::I2C_SMBUS_READ, 0)?;
                pr_info!("rockchip_pm_rs: supplies kept, register {:#x}: {:#x}, was {:#x}\n", register, is, was);
                if is != value {
                    return Err(EIO);
                }
            }
            Ok(())
        })();
        bindings::i2c_put_adapter(bus);
        result
    }
}

/// Before every sleep, as the C driver's `pm_config_prepare`: which kind of sleep it is. The
/// firmware is only asked for the deep one, so that is what it is told.
// The C driver passes the kind chosen in /sys/power/mem_sleep. Rockchip's two other kinds do not
// exist there in this kernel: "ultra" is this module's parameter, "lite" is left out.
unsafe extern "C" fn sleep_event(_block: *mut bindings::notifier_block, event: usize, _data: *mut c_void) -> c_int {
    if event as u32 == bindings::PM_SUSPEND_PREPARE {
        let ultra = module_parameters::ultra.value() != 0;
        set(LINUX_PM_STATE, if ultra { PM_SUSPEND_MEM_ULTRA } else { PM_SUSPEND_MEM }, 0);
    }
    if event as u32 == bindings::PM_POST_SUSPEND {
        trace::awake();
    }
    0
}

struct RockchipPm {
    /// On the kernel's list from `init` to `drop`; in a box so that it stays where it is.
    sleep: KBox<Opaque<bindings::notifier_block>>,
    _trace: Option<trace::Trace>,
}

// SAFETY: The block is only handed to the kernel's list, which has its own lock.
unsafe impl Sync for RockchipPm {}
// SAFETY: As above.
unsafe impl Send for RockchipPm {}

impl kernel::Module for RockchipPm {
    fn init(_module: &'static ThisModule) -> Result<Self> {
        // SAFETY: Only reads how the kernel found the firmware at start-up.
        if unsafe { bindings::arm_smccc_1_1_get_conduit() } != bindings::arm_smccc_conduit_SMCCC_CONDUIT_SMC {
            pr_err!("rockchip_pm_rs: no firmware to call\n");
            return Err(ENODEV);
        }
        let (mode, wake, debug) = (
            module_parameters::sleep_mode.value() as usize,
            module_parameters::wakeup.value() as usize,
            module_parameters::debug.value() as usize,
        );
        let ultra = module_parameters::ultra.value() != 0;
        keep(module_parameters::rails.value(), ultra)?;
        // In the C driver's order (pm_config_probe).
        let answers = [
            set(SUSPEND_MODE_CONFIG, mode, 0),
            set(WKUP_SOURCE_CONFIG, wake, 0),
            set(GPIO_POWER_CONFIG, 0, PM_INVALID_GPIO),
            set(SUSPEND_DEBUG_ENABLE, debug, 0),
        ];
        pr_info!("rockchip_pm_rs: sleep mode {:#x}, ultra {}, wake by {:#x}: the firmware answers {:?}\n", mode, ultra, wake, answers);
        // The C driver does not look at the answers. Here a firmware that does not know what
        // may wake it must not be sent to sleep: whoever loads this learns of it.
        if answers[0] != 0 || answers[1] != 0 {
            return Err(ENXIO);
        }
        let trace = match module_parameters::trace.value() {
            0 => None,
            _ => Some(trace::Trace::new()?),
        };
        if trace.is_some() {
            pr_info!("rockchip_pm_rs: the clock takes the marks: {}\n", trace::Trace::works());
        }
        let sleep = KBox::new(
            Opaque::new(bindings::notifier_block { notifier_call: Some(sleep_event), next: ptr::null_mut(), priority: 0 }),
            GFP_KERNEL,
        )?;
        // SAFETY: The block stays in its box until `drop` has taken it off the list.
        to_result(unsafe { bindings::register_pm_notifier(sleep.get()) })?;
        Ok(Self { sleep, _trace: trace })
    }
}

impl Drop for RockchipPm {
    fn drop(&mut self) {
        // The firmware keeps what it was told: there is no call to take it back.
        // SAFETY: Put on the list in `init`.
        unsafe { bindings::unregister_pm_notifier(self.sleep.get()) };
    }
}
