//! Run as root on the tablet, under Android or under our Linux: restarts it into the recovery partition ONCE. It
//! asks the kernel directly, so only the boot-mode register is set, which the boot loader clears when it reads it,
//! and nobody writes "boot-recovery" to misc. If what is in recovery dies, the next (forced) restart is Android.
//! Android's own tools cannot do this: their `reboot recovery` goes through init, which writes misc.
//!
//!     rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld reboot-recovery.rs

use std::{fs, io, os::fd::AsRawFd, path::Path, process::Command, process::ExitCode, thread::sleep, time::Duration};

extern "C" {
    fn sync();
    fn syncfs(fd: i32) -> i32;
    fn syscall(number: i64, ...) -> i64;
}

const SYS_REBOOT: i64 = 142; // arm64
const MAGIC1: u64 = 0xfee1_dead;
const MAGIC2: u64 = 672_274_793;
const RESTART2: u64 = 0xa1b2_c3d4; // restart with a word for the boot loader

fn android(tool: &str) -> io::Result<()> {
    let status = Command::new(tool).status()?;
    status.success().then_some(()).ok_or_else(|| io::Error::other(format!("{tool}: {status}")))
}

/// Comes back only if something went wrong.
fn restart() -> io::Result<()> {
    // This goes past Android's own shutdown, so its storage is put in order here. The sync of everything comes
    // BEFORE `stop`: after it the service behind Android's FUSE mounts is dead, and a global sync can wait for
    // them forever (seen once). After `stop` only the data partition is synced, by itself.
    // SAFETY: No arguments, cannot fail.
    unsafe { sync() };
    if Path::new("/system/bin/stop").exists() {
        android("/system/bin/stop")?;
        sleep(Duration::from_secs(3));
        let data = fs::File::open("/data")?;
        // SAFETY: The descriptor is open until the end of this block.
        if unsafe { syncfs(data.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    fs::write("/proc/sysrq-trigger", "u")?; // every file system read-only
    sleep(Duration::from_secs(3));
    // SAFETY: The kernel only reads the word, which ends in a zero byte.
    unsafe { syscall(SYS_REBOOT, MAGIC1, MAGIC2, RESTART2, c"recovery".as_ptr()) };
    Err(io::Error::last_os_error())
}

fn main() -> ExitCode {
    if let Err(e) = restart() {
        eprintln!("reboot-recovery: not restarted: {e}");
        let _ = android("/system/bin/start");
    }
    ExitCode::FAILURE
}
