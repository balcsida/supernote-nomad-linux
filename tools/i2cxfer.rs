//! Development helper for the test system, which has no i2c-tools: one I2C transaction on a
//! device no driver is bound to. Sends the given bytes, then reads COUNT bytes, prints them.
//!
//!     i2cxfer /dev/i2c-3 09 "04 00 33 02 05 00" 19
//!
//!     rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld i2cxfer.rs

use std::{env, fs::OpenOptions, os::fd::AsRawFd, process::ExitCode};

#[repr(C)]
struct Msg {
    addr: u16,
    flags: u16,
    len: u16,
    buf: *mut u8,
}

#[repr(C)]
struct Rdwr {
    msgs: *mut Msg,
    nmsgs: u32,
}

const I2C_RDWR: u64 = 0x0707;
const I2C_M_RD: u16 = 1;

extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let parsed = (|| {
        let [_, bus, addr, out, count] = args.as_slice() else { return None };
        let addr = u16::from_str_radix(addr, 16).ok()?;
        let out: Option<Vec<u8>> = out.split_whitespace().map(|b| u8::from_str_radix(b, 16).ok()).collect();
        Some((bus, addr, out?, count.parse::<u16>().ok()?))
    })();
    let Some((bus, addr, mut out, count)) = parsed else {
        eprintln!("usage: i2cxfer /dev/i2c-N ADDR-HEX \"BYTES HEX\" READ-COUNT");
        return ExitCode::from(2);
    };
    let file = match OpenOptions::new().read(true).write(true).open(bus) {
        Ok(file) => file,
        Err(e) => {
            eprintln!("{bus}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut data = vec![0u8; count.into()];
    let mut msgs = Vec::new();
    if !out.is_empty() {
        msgs.push(Msg { addr, flags: 0, len: out.len() as u16, buf: out.as_mut_ptr() });
    }
    if count > 0 {
        msgs.push(Msg { addr, flags: I2C_M_RD, len: count, buf: data.as_mut_ptr() });
    }
    let mut rdwr = Rdwr { msgs: msgs.as_mut_ptr(), nmsgs: msgs.len() as u32 };
    // SAFETY: The structures match <linux/i2c-dev.h>, and the buffers outlive the call.
    if unsafe { ioctl(file.as_raw_fd(), I2C_RDWR, &mut rdwr as *mut Rdwr) } < 0 {
        eprintln!("transfer failed: {}", std::io::Error::last_os_error());
        return ExitCode::FAILURE;
    }
    println!("{}", data.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join("-"));
    ExitCode::SUCCESS
}
