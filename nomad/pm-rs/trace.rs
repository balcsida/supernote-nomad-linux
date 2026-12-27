// SPDX-License-Identifier: GPL-2.0
//! How far the tablet gets when it wakes from the deep sleep, for when it does not get all the way.
//!
//! A tablet that hangs there has to be restarted with a long press, which takes the memory's power
//! and any log with it. The clock in the power chip runs on, and with it the time its alarm is set
//! to: so each step of waking up sets the alarm to a day that has long passed (as Linux does on
//! PCs with /sys/power/pm_trace). After the restart, in Linux or in Android:
//!
//!     grep alrm_date /proc/driver/rtc
//!
//! - the alarm that `sleep-test` set (today): the firmware never came back to Linux;
//! - 2016-01-01: it did, and Linux stopped before its devices could be woken;
//! - 2016-01-02: the first round of devices (those needed for interrupts) is through;
//! - 2016-01-03: all devices are awake;
//! - 2016-01-04: the whole system is awake, as it should be.
//!
//! These are registers that Linux' own driver for this clock writes too (drivers/rtc/rtc-rk808.c).
//! The first two steps come before that chip's bus works again, so the transfer is done here, by
//! hand, with the bus controller's registers (drivers/i2c/busses/i2c-rk3x.c). Only a deep sleep
//! leaves marks: the light one never passes the first step.

use core::{
    ffi::{
        c_int,
        c_void, //
    },
    mem::zeroed,
    ptr,
    sync::atomic::{
        AtomicBool,
        AtomicPtr,
        AtomicU32,
        Ordering::Relaxed, //
    },
};
use kernel::{
    bindings,
    error::to_result,
    prelude::*,
    time::{
        delay::udelay,
        Delta, //
    },
};

/// The bus the power chip is on (i2c0), and the clock unit that has the bus' gates.
const BUS: u64 = 0xfdd4_0000;
const CLOCKS: u64 = 0xfdd0_0000;
/// RK3568_PMU_CLKGATE_CON(1): bits 0 and 1 gate the bus' two clocks; the upper half says which
/// bits are meant.
const GATES: usize = 0x184;
const GATES_OPEN: u32 = 0b11 << 16;

const CON: usize = 0x00;
const CLKDIV: usize = 0x04;
const MTXCNT: usize = 0x10;
const IEN: usize = 0x18;
const IPD: usize = 0x1c;
const TXDATA: usize = 0x100;
const CON_TUNING: u32 = 0xff00;
const CON_ENABLE: u32 = 1 << 0;
const CON_START: u32 = 1 << 3;
const CON_STOP: u32 = 1 << 4;
const SENT: u32 = 1 << 2;
const STARTED: u32 = 1 << 4;
const STOPPED: u32 = 1 << 5;
const REFUSED: u32 = 1 << 6;
const ALL: u32 = 0x7f;

/// The power chip's address, and RK817_ALARM_SECONDS_REG, the first of six: seconds, minutes,
/// hours, day, month, year.
const CHIP: u8 = 0x20;
const ALARM: u8 = 0x07;

/// I2C_LOCK_ROOT_ADAPTER of linux/i2c.h.
const WHOLE_BUS: u32 = 1;

static REGISTERS: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static GATE: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
/// The bus' speed and tuning, as they were before the sleep.
static SPEED: AtomicU32 = AtomicU32::new(0);
static TUNING: AtomicU32 = AtomicU32::new(0);
/// A deep sleep is ending: the later steps are to leave their marks.
static WAKING: AtomicBool = AtomicBool::new(false);

/// The bytes on the bus for `stage`, as the controller wants them: the address, the first
/// register, and the alarm at 2016-01-`stage`. (The C driver shifts dates of later years.)
const fn message(stage: u8) -> [u32; 2] {
    [u32::from_le_bytes([CHIP << 1, ALARM, 0, 0]), u32::from_le_bytes([0, stage, 0x01, 0x16])]
}

// Chip 0x20 written to, register 7; 00:00:00 on day 3 of month 1 of 16.
const _: () = assert!(message(3)[0] == 0x0000_0740 && message(3)[1] == 0x1601_0300);

fn read(register: usize) -> u32 {
    // SAFETY: `REGISTERS` is mapped before anything here is called, until all of it is off again.
    unsafe { bindings::readl(REGISTERS.load(Relaxed).byte_add(register)) }
}

fn write(register: usize, value: u32) {
    // SAFETY: As for `read`.
    unsafe { bindings::writel(value, REGISTERS.load(Relaxed).byte_add(register)) }
}

/// Waits for `what` for at most 10 ms: a trace must never be what hangs.
fn wait(what: u32) -> bool {
    for _ in 0..2000 {
        let pending = read(IPD);
        if pending & what != 0 {
            write(IPD, what);
            return true;
        }
        if pending & REFUSED != 0 {
            return false;
        }
        udelay(Delta::from_micros(5));
    }
    false
}

/// Sets the mark. Nobody else may use the bus meanwhile.
fn mark(stage: u8) -> bool {
    // SAFETY: Mapped like `REGISTERS`; opening gates that are open does nothing.
    unsafe { bindings::writel(GATES_OPEN, GATE.load(Relaxed)) };
    let tuning = TUNING.load(Relaxed);
    write(IEN, 0);
    write(CLKDIV, SPEED.load(Relaxed));
    write(IPD, ALL);
    write(CON, tuning | CON_ENABLE | CON_START);
    let mut good = wait(STARTED);
    if good {
        write(CON, tuning | CON_ENABLE);
        for (at, word) in message(stage).into_iter().enumerate() {
            write(TXDATA + 4 * at, word);
        }
        write(MTXCNT, 8);
        good = wait(SENT);
    }
    write(CON, tuning | CON_ENABLE | CON_STOP);
    let stopped = wait(STOPPED);
    write(IPD, ALL);
    write(CON, tuning);
    good && stopped
}

/// The same while the system runs, with the bus' other users kept off it.
fn mark_locked(stage: u8) -> bool {
    // SAFETY: The adapter is held until it is put; its lock operations are set by the i2c core.
    unsafe {
        let bus = bindings::i2c_get_adapter(0);
        if bus.is_null() {
            return false;
        }
        let lock = &*(*bus).lock_ops;
        if let Some(take) = lock.lock_bus {
            take(bus, WHOLE_BUS);
        }
        remember();
        let good = mark(stage);
        if let Some(give) = lock.unlock_bus {
            give(bus, WHOLE_BUS);
        }
        bindings::i2c_put_adapter(bus);
        good
    }
}

/// Keeps how the bus' own driver has set it up; the registers only answer with their clock on.
fn remember() {
    // SAFETY: As in `mark`.
    unsafe { bindings::writel(GATES_OPEN, GATE.load(Relaxed)) };
    SPEED.store(read(CLKDIV), Relaxed);
    TUNING.store(read(CON) & CON_TUNING, Relaxed);
}

/// The last thing Linux does before it calls the firmware.
unsafe extern "C" fn falling_asleep(_data: *mut c_void) -> c_int {
    remember();
    0
}

/// The first thing it does when the firmware has come back.
unsafe extern "C" fn back(_data: *mut c_void) {
    WAKING.store(true, Relaxed);
    mark(1);
}

unsafe extern "C" fn first_round(_dev: *mut bindings::device) -> c_int {
    if WAKING.load(Relaxed) {
        mark(2); // interrupts are off for all drivers: nobody uses the bus yet
    }
    0
}

unsafe extern "C" fn devices(_dev: *mut bindings::device) -> c_int {
    if WAKING.load(Relaxed) {
        mark_locked(3);
    }
    0
}

/// Everything is awake.
pub(crate) fn awake() {
    if WAKING.swap(false, Relaxed) {
        let good = mark_locked(4);
        pr_info!("rockchip_pm_rs: awake again, mark set: {}\n", good);
    }
}

// include/linux/syscore_ops.h, which the kernel's Rust bindings leave out.
#[repr(C)]
struct SyscoreOps {
    suspend: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    resume: Option<unsafe extern "C" fn(*mut c_void)>,
    shutdown: Option<unsafe extern "C" fn(*mut c_void)>,
}
#[repr(C)]
struct Syscore {
    node: bindings::list_head,
    ops: *const SyscoreOps,
    data: *mut c_void,
}
extern "C" {
    fn register_syscore(syscore: *mut Syscore);
    fn unregister_syscore(syscore: *mut Syscore);
}

/// Tables of C callbacks: read-only, so they can be shared between threads.
struct Table<T>(T);
// SAFETY: Never written after the compiler created them.
unsafe impl<T> Sync for Table<T> {}

static STEPS: SyscoreOps = SyscoreOps { suspend: Some(falling_asleep), resume: Some(back), shutdown: None };
static ROUNDS: Table<bindings::dev_pm_ops> = Table(bindings::dev_pm_ops {
    resume_noirq: Some(first_round),
    resume: Some(devices),
    // SAFETY: Null is "no callback".
    ..unsafe { zeroed() }
});
static KIND: Table<bindings::device_type> = Table(bindings::device_type {
    pm: &ROUNDS.0,
    // SAFETY: As above, and "no name".
    ..unsafe { zeroed() }
});

/// The marks are set as long as this exists.
pub(crate) struct Trace {
    steps: KBox<Syscore>,
    /// Stands last in the kernel's list of devices, so a round that reaches it is through.
    last: *mut bindings::platform_device,
}

impl Trace {
    pub(crate) fn new() -> Result<Self> {
        // SAFETY: The registers of the bus and of its clocks, whose drivers share them; both stay
        // mapped for good (two pages), so no callback can ever find them gone.
        let (bus, clocks) = unsafe { (bindings::ioremap(BUS, 0x1000), bindings::ioremap(CLOCKS, 0x1000)) };
        if bus.is_null() || clocks.is_null() {
            return Err(ENOMEM);
        }
        REGISTERS.store(bus, Relaxed);
        // SAFETY: Inside the page.
        GATE.store(unsafe { clocks.byte_add(GATES) }, Relaxed);
        // SAFETY: An all-zero list node is filled in by `register_syscore`.
        let mut steps = KBox::new(Syscore { node: unsafe { zeroed() }, ops: &STEPS, data: ptr::null_mut() }, GFP_KERNEL)?;
        // SAFETY: The device is made here, given its type before it is known to anyone, and taken
        // back or put if that fails.
        let last = unsafe {
            let last = bindings::platform_device_alloc(c"nomad-wake-trace".as_ptr(), bindings::PLATFORM_DEVID_NONE);
            if last.is_null() {
                return Err(ENOMEM);
            }
            (*last).dev.type_ = &KIND.0;
            if let Err(e) = to_result(bindings::platform_device_add(last)) {
                bindings::platform_device_put(last);
                return Err(e);
            }
            last
        };
        // SAFETY: The entry stays in its box until `drop`. Registered, it is the last of a ring
        // whose next is the list's head: it is moved right behind the head, so that it is the last
        // to be asked before the sleep and the first after it.
        // shortcut: without the list's lock, which is private to the kernel: this module is loaded
        // by hand, when no other driver registers there. Do not load it at start-up like this.
        unsafe {
            register_syscore(&mut *steps);
            let node: *mut bindings::list_head = &mut steps.node;
            let (head, before) = ((*node).next, (*node).prev);
            if head != before {
                (*before).next = head;
                (*head).prev = before;
                let first = (*head).next;
                ((*node).prev, (*node).next) = (head, first);
                ((*first).prev, (*head).next) = (node, node);
            }
        }
        Ok(Self { steps, last })
    }

    /// Tries the way to the clock chip while nothing depends on it.
    pub(crate) fn works() -> bool {
        mark_locked(4)
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        // SAFETY: Both were registered in `new`.
        unsafe {
            unregister_syscore(&mut *self.steps);
            bindings::platform_device_unregister(self.last);
        }
    }
}
