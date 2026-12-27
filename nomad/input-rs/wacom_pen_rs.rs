// SPDX-License-Identifier: GPL-2.0
//! Driver for Wacom EMR pen digitisers on I2C (W9013 and relatives), as in the Supernote Nomad.
//!
//! A Rust take on the kernel's C driver drivers/input/touchscreen/wacom_i2c.c. The report
//! layout is in `pen.rs`, in safe Rust; this file is the kernel side, against the C functions
//! where the kernel has no Rust interface yet (see `transfer.rs`).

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
    sync::aref::ARef,
    time::{
        delay::fsleep,
        Delta, //
    }, //
};

mod pen;
mod transfer;
use transfer::transfer;

const NAME: &CStr = c"Wacom I2C Digitizer";

/// Wacom's EMR pens count in hundredths of a millimetre,
const UNITS_PER_MM: i32 = 100;
/// and tilt in hundredths of a degree; the input layer wants units per radian.
const TILT_UNITS_PER_RADIAN: i32 = 5730;

/// What the interrupt thread works with; lives in a `KBox` so that its address is fixed.
struct Digitiser {
    client: ARef<i2c::I2cClient>,
    input: *mut bindings::input_dev,
    pen: pen::Pen,
}

/// Asks the digitiser for its ranges. It needs a moment after its reset is released, and does
/// not answer at all until then.
fn query(client: &i2c::I2cClient) -> Result<pen::Features> {
    let mut answer = [0; pen::REPORT_SIZE];
    for _ in 0..25 {
        if transfer(client, &pen::QUERY, &mut answer).is_ok() {
            if let Some(features) = pen::Features::new(&answer) {
                return Ok(features);
            }
        }
        fsleep(Delta::from_millis(20));
    }
    Err(ENODEV)
}

/// Creates and registers the input device; it is removed with the I2C device.
fn register_input(dev: *mut bindings::device, features: &pen::Features) -> Result<*mut bindings::input_dev> {
    // SAFETY: `dev` is the bound device; the input device is set up before it is registered.
    unsafe {
        let input = bindings::devm_input_allocate_device(dev);
        if input.is_null() {
            return Err(ENOMEM);
        }
        (*input).name = NAME.as_ptr();
        (*input).id.bustype = bindings::BUS_I2C as u16;
        (*input).id.vendor = 0x56a;
        (*input).id.version = features.firmware;
        // The pen writes where it points: a tablet in a screen.
        (*input).propbit[0] |= 1 << bindings::INPUT_PROP_DIRECT;
        for key in [
            bindings::BTN_TOOL_PEN,
            bindings::BTN_TOOL_RUBBER,
            bindings::BTN_TOUCH,
            bindings::BTN_STYLUS,
            bindings::BTN_STYLUS2,
        ] {
            bindings::input_set_capability(input, bindings::EV_KEY, key);
        }
        for (axis, max) in [
            (bindings::ABS_X, features.x_max),
            (bindings::ABS_Y, features.y_max),
            (bindings::ABS_PRESSURE, features.pressure_max),
        ] {
            bindings::input_set_abs_params(input, axis, 0, max.into(), 0, 0);
        }
        // Desktop software (libinput) turns away a tablet that does not say how big it is.
        // `input_set_abs_params` has made the table these two lines write to.
        (*(*input).absinfo.add(bindings::ABS_X as usize)).resolution = UNITS_PER_MM;
        (*(*input).absinfo.add(bindings::ABS_Y as usize)).resolution = UNITS_PER_MM;
        for axis in [bindings::ABS_TILT_X, bindings::ABS_TILT_Y] {
            let max = i32::from(features.tilt_max);
            bindings::input_set_abs_params(input, axis, -max, max, 0, 0);
            (*(*input).absinfo.add(axis as usize)).resolution = TILT_UNITS_PER_RADIAN;
        }
        to_result(bindings::input_register_device(input))?;
        Ok(input)
    }
}

/// The interrupt thread: the digitiser has a report.
unsafe extern "C" fn interrupt(_irq: c_int, data: *mut c_void) -> bindings::irqreturn_t {
    // SAFETY: `data` is the `Digitiser` given to `request_threaded_irq`, which stays where it
    // is until `free_irq`; the kernel runs this handler one call at a time, and nothing else
    // uses the `Digitiser` while the interrupt is registered.
    let digitiser = unsafe { &mut *data.cast::<Digitiser>() };
    let mut data = [0; pen::REPORT_SIZE];
    if transfer(&digitiser.client, &[], &mut data).is_ok() {
        let report = digitiser.pen.report(&data);
        let input = digitiser.input;
        // SAFETY: `input` is the registered input device (see `Digitiser`).
        unsafe {
            let key = |code: u32, down: bool| bindings::input_event(input, bindings::EV_KEY, code, down.into());
            let abs = |code: u32, value: i32| bindings::input_event(input, bindings::EV_ABS, code, value);
            key(bindings::BTN_TOUCH, report.touching);
            let (tool, other) = match report.tool {
                pen::Tool::Pen => (bindings::BTN_TOOL_PEN, bindings::BTN_TOOL_RUBBER),
                pen::Tool::Rubber => (bindings::BTN_TOOL_RUBBER, bindings::BTN_TOOL_PEN),
            };
            key(other, false);
            key(tool, report.near);
            key(bindings::BTN_STYLUS, report.button);
            key(bindings::BTN_STYLUS2, report.button2);
            abs(bindings::ABS_X, report.x.into());
            abs(bindings::ABS_Y, report.y.into());
            abs(bindings::ABS_PRESSURE, report.pressure.into());
            abs(bindings::ABS_TILT_X, report.tilt_x.into());
            abs(bindings::ABS_TILT_Y, report.tilt_y.into());
            bindings::input_event(input, bindings::EV_SYN, bindings::SYN_REPORT, 0);
        }
    }
    bindings::irqreturn::IRQ_HANDLED
}

kernel::module_i2c_driver! {
    type: WacomPen,
    name: "wacom_pen_rs",
    authors: ["Supernote Linux port"],
    description: "Wacom EMR pen digitiser on I2C",
    license: "GPL v2",
}

kernel::of_device_table!(
    OF_TABLE,
    <WacomPen as i2c::Driver>::IdInfo,
    [(of::DeviceId::new(c"wacom,w9013"), ())]
);

struct WacomPen;

struct WacomPenData {
    irq: u32,
    digitiser: KBox<Digitiser>,
}

// SAFETY: The input device in `Digitiser` lives as long as the I2C device is bound and may be
// used from any thread.
unsafe impl Send for WacomPenData {}

impl Drop for WacomPenData {
    fn drop(&mut self) {
        // SAFETY: Registered in `probe` with this pointer. Afterwards the handler does not
        // run any more, so the `Digitiser` can go.
        unsafe { bindings::free_irq(self.irq, ptr::from_mut(&mut *self.digitiser).cast()) };
    }
}

impl i2c::Driver for WacomPen {
    type IdInfo = ();
    type Data<'bound> = WacomPenData;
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

        // Let go of the reset line, if the board has one, and keep it that way.
        // SAFETY: `raw_dev` is the bound device.
        from_err_ptr(unsafe {
            bindings::devm_gpiod_get_optional(raw_dev, c"reset".as_ptr(), bindings::gpiod_flags_GPIOD_OUT_LOW)
        })?;

        let features = query(bound).inspect_err(|_| dev_err!(dev, "digitiser does not answer\n"))?;
        dev_info!(
            dev,
            "{} x {} positions, {} pressure levels, tilt {}, firmware {:#x}\n",
            features.x_max,
            features.y_max,
            features.pressure_max,
            features.tilt_max,
            features.firmware
        );
        let input = register_input(raw_dev, &features)?;
        let mut digitiser = KBox::new(Digitiser { client: bound.into(), input, pen: pen::Pen::default() }, GFP_KERNEL)?;

        // SAFETY: The handler gets the `Digitiser`, which is freed only after `free_irq` in
        // `WacomPenData::drop`.
        to_result(unsafe {
            bindings::request_threaded_irq(
                irq,
                None,
                Some(interrupt),
                bindings::IRQF_ONESHOT as usize,
                NAME.as_ptr(),
                ptr::from_mut(&mut *digitiser).cast(),
            )
        })?;
        Ok(WacomPenData { irq, digitiser })
    }
}
