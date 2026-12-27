// SPDX-License-Identifier: GPL-2.0
//! I2C transfers and the device's interrupt number for Rust drivers; the kernel crate has
//! the I2C device type but not yet these.

use core::{
    ffi::c_int,
    ptr, //
};
use kernel::{
    bindings,
    i2c,
    prelude::*, //
};

fn raw(client: &i2c::I2cClient) -> *mut bindings::i2c_client {
    // `I2cClient` is a transparent wrapper around the C structure, whose address the kernel
    // crate does not hand out to modules.
    ptr::from_ref(client).cast_mut().cast()
}

/// One transaction with `client`: sends `out`, then reads `into`; either may be empty.
pub(crate) fn transfer(client: &i2c::I2cClient, out: &[u8], into: &mut [u8]) -> Result {
    // SAFETY: A reference to the client keeps the C structure alive, and its bus outlives it.
    let (address, adapter) = unsafe { ((*raw(client)).addr, (*raw(client)).adapter) };
    let mut messages = [
        bindings::i2c_msg { addr: address, flags: 0, len: out.len() as u16, buf: out.as_ptr().cast_mut() },
        bindings::i2c_msg {
            addr: address,
            flags: bindings::I2C_M_RD as u16,
            len: into.len() as u16,
            buf: into.as_mut_ptr(),
        },
    ];
    let used = match (out.is_empty(), into.is_empty()) {
        (false, false) => &mut messages[..],
        (false, true) => &mut messages[..1],
        (true, false) => &mut messages[1..],
        (true, true) => return Ok(()),
    };
    // SAFETY: The buffers outlive the call, and the C side only reads the one of `out`.
    let done = unsafe { bindings::i2c_transfer(adapter, used.as_mut_ptr(), used.len() as c_int) };
    match done {
        error if error < 0 => Err(Error::from_errno(error)),
        done if done as usize == used.len() => Ok(()),
        _ => Err(EIO),
    }
}

/// The interrupt the device tree gives `client`; its trigger type is set up already.
pub(crate) fn irq(client: &i2c::I2cClient) -> Result<u32> {
    // SAFETY: As in `transfer`.
    u32::try_from(unsafe { (*raw(client)).irq }).ok().filter(|&irq| irq > 0).ok_or(ENODEV)
}
