// SPDX-License-Identifier: GPL-2.0
//! Touch driver for Cypress/Parade TrueTouch controllers on I2C that speak the "PIP" protocol.
//!
//! On the Supernote Nomad these are the main touchscreen and the two side strips. A Rust take
//! on the kernel's C driver drivers/input/touchscreen/cyttsp5.c, for the same device-tree
//! nodes; load one of the two.
//!
//! The protocol is in `pip.rs`, in safe Rust. This file is the kernel side: the kernel has no
//! Rust interface for I2C transfers, GPIOs, input devices or an I2C device's interrupt yet, so
//! those are the C functions, called directly.

use core::{
    ffi::{
        c_int,
        c_void, //
    },
    ptr,
};
use kernel::{
    bindings,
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
    regulator::{
        Enabled,
        Regulator, //
    },
    sync::aref::ARef,
    time::{
        delay::fsleep,
        Delta, //
    }, //
};

mod pip;
mod transfer;
use transfer::transfer;

const NAME: &CStr = c"truetouch";

/// What the interrupt thread works with; lives in a `KBox` so that its address is fixed.
struct Controller {
    client: ARef<i2c::I2cClient>,
    input: *mut bindings::input_dev,
    /// Positions along the sensor's own x and y.
    size: (u16, u16),
    orientation: pip::Orientation,
    message: [u8; pip::MAX_MESSAGE],
}

/// Reads the controller's pending message into `message`; that also lets go of its interrupt
/// line. The message says itself how long it is.
///
/// Plain reads, as in the driver of the controller's makers. The kernel's C driver names the
/// input register (3) before each read; on the Nomad's touchscreen that write cancels an
/// answer the controller is still preparing, and held the bus for a second during its start.
fn read_message(client: &i2c::I2cClient, message: &mut [u8; pip::MAX_MESSAGE]) -> Result {
    // The length first, then the same message again in full.
    transfer(client, &[], &mut message[..2])?;
    let length = pip::length([message[0], message[1]]);
    if length <= 2 {
        return Ok(());
    }
    transfer(client, &[], message.get_mut(..length).ok_or(EPROTO)?)?;
    // A different message may have come up in between.
    if pip::length([message[0], message[1]]) != length {
        return Err(EAGAIN);
    }
    Ok(())
}

/// Reads messages for up to `milliseconds` until `wanted` picks one; errors of the bus count
/// as "nothing yet", the controller does not answer while it restarts.
fn wait_for<T>(
    client: &i2c::I2cClient,
    message: &mut [u8; pip::MAX_MESSAGE],
    milliseconds: i64,
    wanted: impl Fn(pip::Message<'_>) -> Option<T>,
) -> Result<T> {
    const STEP: i64 = 5;
    for _ in 0..milliseconds / STEP {
        if read_message(client, message).is_ok() {
            if let Some(found) = pip::Message::new(message).and_then(&wanted) {
                return Ok(found);
            }
        }
        fsleep(Delta::from_millis(STEP));
    }
    Err(ETIMEDOUT)
}

/// Sends `command`, again while the controller does not take it: for some 150 ms after a
/// reset it does not.
fn send(client: &i2c::I2cClient, command: &[u8]) -> Result {
    let mut sent = Err(ETIMEDOUT);
    for _ in 0..60 {
        sent = transfer(client, command, &mut []);
        if sent.is_ok() {
            break;
        }
        fsleep(Delta::from_millis(5));
    }
    sent
}

/// Asks the touch application what panel it has.
fn sysinfo(client: &i2c::I2cClient, message: &mut [u8; pip::MAX_MESSAGE], milliseconds: i64) -> Result<pip::Sysinfo> {
    send(client, &pip::GET_SYSINFO)?;
    wait_for(client, message, milliseconds, |m| match m {
        pip::Message::Response(response) => pip::Sysinfo::new(response),
        _ => None,
    })
}

/// Takes the controller from its reset to the running touch application and asks what panel
/// it has. Runs before the interrupt is requested, so it asks for messages itself.
fn start(client: &i2c::I2cClient, message: &mut [u8; pip::MAX_MESSAGE]) -> Result<pip::Sysinfo> {
    let started = |m: pip::Message<'_>| matches!(m, pip::Message::Reset).then_some(());
    // The controller announces itself after its reset, bootloader or application. Its makers'
    // driver then leaves it alone for 60 ms.
    if wait_for(client, message, 100, started).is_ok() {
        fsleep(Delta::from_millis(60));
    }
    // Older controllers wait in their bootloader to be told to go on, newer ones start their
    // application by themselves. Both give a HID descriptor, which says who is speaking.
    send(client, &pip::GET_HID_DESCRIPTOR)?;
    let in_bootloader = wait_for(client, message, 200, |m| match m {
        pip::Message::Other(descriptor) => pip::in_bootloader(descriptor),
        _ => None,
    })?;
    if in_bootloader {
        send(client, &pip::LAUNCH_APPLICATION)?;
        // The application announces itself as the bootloader did.
        wait_for(client, message, 500, started)?;
        fsleep(Delta::from_millis(60));
    }
    sysinfo(client, message, 3000)
}

/// Creates and registers the input device; it is removed with the I2C device.
fn register_input(
    dev: *mut bindings::device,
    panel: &pip::Sysinfo,
    orientation: pip::Orientation,
    mm: Option<(u16, u16)>,
) -> Result<*mut bindings::input_dev> {
    if panel.res_x == 0 || panel.res_y == 0 {
        return Err(ENODEV);
    }
    let (width, height) = orientation.size(panel.res_x, panel.res_y);
    // SAFETY: `dev` is the bound device; the input device is set up before it is registered.
    unsafe {
        let input = bindings::devm_input_allocate_device(dev);
        if input.is_null() {
            return Err(ENOMEM);
        }
        // A board with several of these controllers names them apart with "label". The text
        // is the firmware node's, which outlives the device; without the property the call
        // leaves `name` alone.
        let mut name = NAME.as_ptr();
        bindings::device_property_read_string(dev, c"label".as_ptr(), &mut name);
        (*input).name = name;
        (*input).id.bustype = bindings::BUS_I2C as u16;
        for (axis, max) in [
            (bindings::ABS_MT_POSITION_X, width as c_int - 1),
            (bindings::ABS_MT_POSITION_Y, height as c_int - 1),
            (bindings::ABS_MT_PRESSURE, panel.max_pressure as c_int),
        ] {
            bindings::input_set_abs_params(input, axis, 0, max, 0, 0);
        }
        // With the physical size, user space can tell the palm beside the pen from a finger
        // elsewhere on the glass. Positions per millimetre, rounded.
        if let Some((x_mm, y_mm)) = mm {
            let (x_mm, y_mm) = orientation.size(x_mm, y_mm);
            for (axis, positions, mm) in
                [(bindings::ABS_MT_POSITION_X, width, x_mm), (bindings::ABS_MT_POSITION_Y, height, y_mm)]
            {
                (*(*input).absinfo.add(axis as usize)).resolution = ((positions + mm / 2) / mm).into();
            }
        }
        // One slot per touch id; fingers a report does not mention count as lifted.
        to_result(bindings::input_mt_init_slots(
            input,
            pip::MAX_IDS as u32,
            bindings::INPUT_MT_DIRECT | bindings::INPUT_MT_DROP_UNUSED,
        ))?;
        to_result(bindings::input_register_device(input))?;
        Ok(input)
    }
}

/// Passes one touch report on as multitouch protocol B events.
fn report(controller: &Controller, touches: pip::Touches<'_>) {
    let input = controller.input;
    // SAFETY: `input` is the registered input device (see `Controller`).
    unsafe {
        let abs = |code: u32, value: c_int| bindings::input_event(input, bindings::EV_ABS, code, value);
        for touch in touches {
            abs(bindings::ABS_MT_SLOT, touch.id as c_int);
            bindings::input_mt_report_slot_state(input, bindings::MT_TOOL_FINGER, touch.down);
            if touch.down {
                let (x, y) = controller.orientation.apply((touch.x, touch.y), controller.size);
                abs(bindings::ABS_MT_POSITION_X, x.into());
                abs(bindings::ABS_MT_POSITION_Y, y.into());
                abs(bindings::ABS_MT_PRESSURE, touch.pressure.into());
            }
        }
        bindings::input_mt_sync_frame(input);
        bindings::input_event(input, bindings::EV_SYN, bindings::SYN_REPORT, 0);
    }
}

/// The interrupt thread: the controller has a message.
unsafe extern "C" fn interrupt(_irq: c_int, data: *mut c_void) -> bindings::irqreturn_t {
    // SAFETY: `data` is the `Controller` given to `request_threaded_irq`, which stays where
    // it is until `free_irq`; the kernel runs this handler one call at a time, and nothing
    // else uses the `Controller` while the interrupt is registered.
    let controller = unsafe { &mut *data.cast::<Controller>() };
    // An unreadable message is dropped: the next report carries all fingers again.
    if read_message(&controller.client, &mut controller.message).is_ok() {
        if let Some(pip::Message::Touches(touches)) = pip::Message::new(&controller.message) {
            report(controller, touches);
        }
    }
    bindings::irqreturn::IRQ_HANDLED
}

kernel::module_i2c_driver! {
    type: TrueTouch,
    name: "truetouch_rs",
    authors: ["Supernote Linux port"],
    description: "Cypress/Parade TrueTouch (PIP) touch controller",
    license: "GPL v2",
}

kernel::of_device_table!(
    OF_TABLE,
    <TrueTouch as i2c::Driver>::IdInfo,
    [(of::DeviceId::new(c"cypress,tt21000"), ())]
);

struct TrueTouch;

struct TrueTouchData {
    irq: u32,
    controller: KBox<Controller>,
    // Dropped (switched off) last.
    _vdd: Regulator<Enabled>,
    _vddio: Regulator<Enabled>,
}

// SAFETY: The input device in `Controller` lives as long as the I2C device is bound and may
// be used from any thread.
unsafe impl Send for TrueTouchData {}

impl Drop for TrueTouchData {
    fn drop(&mut self) {
        // SAFETY: Registered in `probe` with this pointer. Afterwards the handler does not
        // run any more, so the `Controller` can go.
        unsafe { bindings::free_irq(self.irq, ptr::from_mut(&mut *self.controller).cast()) };
    }
}

impl i2c::Driver for TrueTouch {
    type IdInfo = ();
    type Data<'bound> = TrueTouchData;
    const OF_ID_TABLE: Option<of::IdTable<Self::IdInfo>> = Some(&OF_TABLE);

    fn probe<'bound>(
        idev: &'bound i2c::I2cClient<Core<'_>>,
        _info: Option<&'bound Self::IdInfo>,
    ) -> impl PinInit<Self::Data<'bound>, Error> + 'bound {
        let bound: &'bound i2c::I2cClient<Bound> = idev;
        let dev: &'bound device::Device<Bound> = bound.as_ref();
        let irq = transfer::irq(bound)?;
        // A transparent wrapper around the C structure, whose address the kernel crate does
        // not hand out to modules.
        let raw_dev = ptr::from_ref(dev).cast_mut().cast::<bindings::device>();

        // The generic touchscreen properties; the rest of them (sizes, fuzz) is not needed,
        // the controller knows its panel.
        let property = |name| dev.fwnode().is_some_and(|node| node.property_read_bool(name));
        let orientation = pip::Orientation {
            invert_x: property(c"touchscreen-inverted-x"),
            invert_y: property(c"touchscreen-inverted-y"),
            swap: property(c"touchscreen-swapped-x-y"),
        };
        // Lengths of the sensor's own x and y in millimetres, like the positions above.
        let length = |name| {
            let mm = dev.fwnode()?.property_read::<u32>(name).optional()?;
            u16::try_from(mm).ok().filter(|&mm| mm > 0)
        };
        let mm = length(c"touchscreen-x-mm").zip(length(c"touchscreen-y-mm"));

        let vdd = Regulator::<Enabled>::get(dev, c"vdd")?;
        let vddio = Regulator::<Enabled>::get(dev, c"vddio")?;

        // SAFETY: `raw_dev` is the bound device.
        let reset = from_err_ptr(unsafe {
            bindings::devm_gpiod_get_optional(raw_dev, c"reset".as_ptr(), bindings::gpiod_flags_GPIOD_OUT_HIGH)
        })?;

        let mut controller =
            KBox::new(
            Controller {
                client: bound.into(),
                input: ptr::null_mut(),
                size: (0, 0),
                orientation,
                message: [0; pip::MAX_MESSAGE],
            },
            GFP_KERNEL,
        )?;
        let Controller { client, message, .. } = &mut *controller;
        // A reset pulse restarts the controller; its makers' driver holds the line for 7 ms.
        // SAFETY: `reset` is the GPIO from above; the calls accept a missing (null) one.
        unsafe {
            bindings::gpiod_set_value_cansleep(reset, 1);
            fsleep(Delta::from_millis(10));
            bindings::gpiod_set_value_cansleep(reset, 0);
        }
        fsleep(Delta::from_millis(20));
        let panel = start(client, message).inspect_err(|e| {
            dev_err!(dev, "controller did not start: {:?}\n", e);
        })?;
        dev_info!(
            dev,
            "{} x {} positions, {} touches\n",
            panel.res_x,
            panel.res_y,
            panel.max_touches
        );
        controller.size = (panel.res_x, panel.res_y);
        controller.input = register_input(raw_dev, &panel, orientation, mm)?;

        // SAFETY: The handler gets the `Controller`, which is freed only after `free_irq` in
        // `TrueTouchData::drop`.
        to_result(unsafe {
            bindings::request_threaded_irq(
                irq,
                None,
                Some(interrupt),
                bindings::IRQF_ONESHOT as usize,
                NAME.as_ptr(),
                ptr::from_mut(&mut *controller).cast(),
            )
        })?;
        Ok(TrueTouchData { irq, controller, _vdd: vdd, _vddio: vddio })
    }
}
