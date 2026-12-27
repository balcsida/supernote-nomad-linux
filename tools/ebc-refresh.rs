//! Asks the rockchip_ebc screen driver (the C one) for a full refresh of the panel, which
//! clears the shadows that partial updates leave behind.
//!
//!     ebc-refresh [/dev/dri/card0]
//!
//!     rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld ebc-refresh.rs

use std::{env, fs::OpenOptions, io, os::fd::AsRawFd, process::ExitCode};

/// DRM_IOCTL_ROCKCHIP_EBC_GLOBAL_REFRESH = _IOWR('d', 0x40, struct { bool trigger_global_refresh; })
const GLOBAL_REFRESH: u64 = 0xc001_6440;

extern "C" {
    fn ioctl(fd: i32, request: u64, ...) -> i32;
}

fn main() -> ExitCode {
    let path = env::args().nth(1).unwrap_or_else(|| "/dev/dri/card0".into());
    let refreshed = OpenOptions::new().read(true).write(true).open(&path).and_then(|card| {
        let mut trigger = true;
        // SAFETY: The request reads and writes the one byte `trigger` points to.
        match unsafe { ioctl(card.as_raw_fd(), GLOBAL_REFRESH, &mut trigger as *mut bool) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    });
    match refreshed {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{path}: {e}");
            ExitCode::FAILURE
        }
    }
}
