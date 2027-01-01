// SPDX-License-Identifier: Apache-2.0
//! Puts the Supernote Nomad to sleep: after a short press of the power key, when the cover is
//! closed, and after the minutes of no use chosen as `auto_sleep` in Settings' file; with
//! `awake_plugged=on` there these minutes do not pass while a charger is plugged in.
//!
//!     sleepd [--mem]
//!
//! It reads the power key (any input device with KEY_POWER) and the cover's sensor (any with the
//! switch SW_LID), and needs neither the desktop nor anything else running. To sleep it writes
//! storage out (`sync`) and then `freeze` to /sys/power/state: the light sleep, in which Linux
//! itself idles. With `--mem` it writes `mem`, the kind chosen in /sys/power/mem_sleep, and
//! afterwards takes the USB connection off and on again: after the deep sleep the computer sees
//! the tablet but gets no answer; and starts Bluetooth anew if it was on. While a charger is
//! plugged in it is the light sleep with `--mem` too: there is no battery to save then. The
//! picture for a sleeping tablet is the screen driver's business: it shows it when the kernel
//! announces the sleep, and the page again after it.
//!
//! The program in front hears of it as a key press, KEY_SLEEP just before and KEY_WAKEUP after, on the
//! keyboard strip-swipe makes: KOReader then keeps the place in the book, and puts its clock right.
//!
//! What it does when:
//! - the key, cover open: let go within a second and a half, the tablet sleeps; held for longer,
//!   the power menu comes up (`settings power`). The press that wakes the tablet, and any within
//!   a second after, only wakes;
//! - the cover closes: sleep. Opening it wakes (the kernel does that) and it stays awake;
//! - the key inside a closed cover: the kernel wakes the tablet, and two seconds later it sleeps
//!   again unless the cover has opened. If a sleep fails with the cover closed it is tried again,
//!   after twice as long each time (up to four minutes);
//! - the charger is pulled out of a sleeping tablet: the power chip's driver wakes it from the
//!   light sleep, and two seconds later it sleeps again, now deep. The key pressed before that
//!   keeps it awake;
//! - the charger is plugged into a sleeping tablet: the driver wakes it and it stays awake, unless
//!   the cover is closed;
//! - the cover's state when this starts decides nothing: only a cover seen closing sends the
//!   tablet to sleep (a tablet started inside its cover stays awake);
//! - a key pressed, or the cover moved, while the tablet is on its way to sleep calls the sleep
//!   off (the kernel's /sys/power/wakeup_count does that) and counts as the waking press.
//!
//! While the file /tmp/awake exists it only says that it would sleep now: for trying it out.
//! `/tmp/sleepd` exists once this has run: Settings offers its choice of minutes only then.
//!
//! Build (no dependencies) and test:
//!
//!     rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld sleepd.rs
//!     rustc --edition 2021 --test sleepd.rs && ./sleepd

use std::{
    ffi::{c_int, c_ulong},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::Path,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// A press held this long is no wish to sleep but one for the power menu.
const LONG_MS: u64 = 1500;
/// After a sleep, a key going down within this time belongs to the waking.
const QUIET_MS: u64 = 1000;
/// Woken inside a closed cover, or by the charger being pulled, the tablet sleeps again after
/// this; twice as long after each sleep that failed, up to 2^7 times.
const AGAIN_MS: u64 = 2000;
/// What the program in front gets to save its things after KEY_SLEEP.
// shortcut: a time, not an answer. A program that needs longer ends its work after the waking.
const SAVE_MS: u64 = 150;
/// What the power chip's driver gets after a light sleep to see whether the charger is still there.
// shortcut: a time, not an answer; its look takes a few milliseconds.
const LOOK_MS: u64 = 200;
/// How often to look for new input devices and at Settings' file.
const SCAN_MS: u64 = 5000;

/// What happens to the tablet, as far as sleep cares.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Input {
    /// The power key went down (true) or up.
    Key(bool),
    /// The cover closed (true) or opened.
    Lid(bool),
    /// Anything else was touched, moved or pressed.
    Used,
    /// A sleep is over (true), or did not happen.
    Slept(bool),
    /// A sleep is over because the charger was pulled.
    Pulled,
    /// Time has passed.
    Tick,
}

/// When to sleep. Times are milliseconds on one clock that does not run while asleep.
#[derive(Default, Debug)]
struct Policy {
    closed: bool,
    /// When the key went down, if letting it go may send the tablet to sleep.
    pressed: Option<u64>,
    /// Until when a key going down belongs to the waking.
    quiet: u64,
    /// When to sleep again because the cover is still closed, or nobody asked for the waking.
    again: Option<u64>,
    /// Awake only because the charger was pulled.
    pulled: bool,
    /// Sleeps in a row that failed.
    failed: u32,
    /// When the tablet was last used.
    used: u64,
}

impl Policy {
    /// Takes `input` at the time `now`; `auto` is the time without use after which to sleep.
    /// True: sleep now, and report back with `Input::Slept`.
    fn step(&mut self, now: u64, input: Input, auto: Option<u64>) -> bool {
        match input {
            Input::Key(true) => {
                self.used = now;
                self.pressed = (!self.closed && !self.pulled && now >= self.quiet).then_some(now);
                if !self.closed {
                    (self.pulled, self.again) = (false, None);
                }
            }
            Input::Key(false) => {
                self.used = now;
                return self.pressed.take().is_some_and(|down| now - down < LONG_MS);
            }
            Input::Lid(closed) => {
                (self.closed, self.pressed, self.again, self.pulled, self.used) = (closed, None, None, false, now);
                return closed;
            }
            Input::Used => self.used = now,
            Input::Slept(_) | Input::Pulled => {
                self.failed = if input == Input::Slept(false) { self.failed + 1 } else { 0 };
                self.pulled = input == Input::Pulled || self.pulled && self.failed > 0;
                (self.pressed, self.quiet, self.used) = (None, now + QUIET_MS, now);
                self.again = (self.closed || self.pulled).then(|| now + (AGAIN_MS << self.failed.min(7)));
            }
            Input::Tick => {
                if self.again.is_some_and(|at| now >= at) || auto.is_some_and(|auto| now - self.used >= auto) {
                    self.again = None;
                    return true;
                }
            }
        }
        false
    }

    /// Whether the key is held for long by `now`. Says so once: letting go then does nothing.
    fn held(&mut self, now: u64) -> bool {
        self.pressed.take_if(|down| now - *down >= LONG_MS).is_some()
    }

    /// When the next `Tick` or `held` is due, if any is.
    fn due(&self, auto: Option<u64>) -> Option<u64> {
        [self.again, self.pressed.map(|down| down + LONG_MS), auto.map(|auto| self.used + auto)].into_iter().flatten().min()
    }
}

/// `auto_sleep=never|MINUTES` of Settings' file, the last such line, as milliseconds.
fn auto_sleep(settings: &str) -> Option<u64> {
    let minutes: u64 = settings.lines().filter_map(|line| line.trim().strip_prefix("auto_sleep=")).last()?.trim().parse().ok()?;
    (minutes > 0).then(|| minutes.saturating_mul(60_000))
}

/// Whether the tablet is to stay awake now: `awake_plugged=on` in Settings' file, and a charger is
/// plugged in.
fn stays_awake(settings: &str, plugged: bool) -> bool {
    plugged && settings.lines().any(|line| line.trim() == "awake_plugged=on")
}

/// Whether a charger is plugged in.
fn plugged() -> bool {
    fs::read_to_string("/sys/class/power_supply/rk817-charger/online").is_ok_and(|online| online.trim() == "1")
}

const EV_KEY: u16 = 1;
const EV_SW: u16 = 5;
const KEY_POWER: u16 = 116;
const SW_LID: u16 = 0;
const KEY_SLEEP: u16 = 142;
const KEY_WAKEUP: u16 = 143;
/// One event as the kernel hands it out: the time (16 bytes), type, code, value.
const EVENT: usize = 24;

fn input(event: &[u8]) -> Option<Input> {
    let kind = u16::from_ne_bytes([event[16], event[17]]);
    let code = u16::from_ne_bytes([event[18], event[19]]);
    let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
    match (kind, code, value) {
        (EV_KEY, KEY_POWER, 2) => None, // the key repeating
        (EV_KEY, KEY_POWER, _) => Some(Input::Key(value != 0)),
        (EV_SW, SW_LID, _) => Some(Input::Lid(value != 0)),
        _ => Some(Input::Used),
    }
}

fn event(kind: u16, code: u16, value: i32) -> [u8; EVENT] {
    let mut bytes = [0u8; EVENT];
    bytes[16..18].copy_from_slice(&kind.to_ne_bytes());
    bytes[18..20].copy_from_slice(&code.to_ne_bytes());
    bytes[20..24].copy_from_slice(&value.to_ne_bytes());
    bytes
}

/// Presses `key` on strip-swipe's keyboard. Without that keyboard there is no desktop to tell.
fn press(devices: &[(String, File)], key: u16) {
    let strips = |name: &str| fs::read_to_string(format!("/sys/class/input/{name}/device/name")).is_ok_and(|is| is.trim() == "Nomad strip keys");
    let Some((name, _)) = devices.iter().find(|(name, _)| strips(name)) else { return };
    let events = [event(EV_KEY, key, 1), event(0, 0, 0), event(EV_KEY, key, 0), event(0, 0, 0)].concat();
    if let Err(e) = OpenOptions::new().write(true).open(Path::new("/dev/input").join(name)).and_then(|mut keyboard| keyboard.write_all(&events)) {
        eprintln!("sleepd: the program in front was not told: {e}");
    }
}

extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn poll(fds: *mut PollFd, count: c_ulong, timeout: c_int) -> c_int;
    fn sync();
}

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}
const POLLIN: i16 = 1;
const O_NONBLOCK: i32 = 0o4000;

/// EVIOCGSW: the switches that are on now, a bit each.
const fn eviocgsw(len: usize) -> c_ulong {
    (2 << 30 | len << 16 | (b'E' as usize) << 8 | 0x1b) as c_ulong
}

/// Whether the cover's sensor says "closed" now, if `device` has such a sensor.
fn lid(device: &File) -> Option<bool> {
    let mut switches = [0u8; 8];
    // SAFETY: The kernel writes at most the 8 bytes the request names.
    (unsafe { ioctl(device.as_raw_fd(), eviocgsw(switches.len()), switches.as_mut_ptr()) } >= 0).then(|| switches[0] & 1 << SW_LID != 0)
}

/// Opens the input devices that have come since the last look.
fn scan(devices: &mut Vec<(String, File)>, policy: &mut Policy) {
    let Ok(folder) = fs::read_dir("/dev/input") else { return };
    for name in folder.flatten().filter_map(|entry| entry.file_name().into_string().ok()) {
        if !name.starts_with("event") || devices.iter().any(|(known, _)| *known == name) {
            continue;
        }
        if let Ok(device) = OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open(Path::new("/dev/input").join(&name)) {
            // Where the cover is now; that alone sends nothing to sleep.
            if let Some(closed) = lid(&device).filter(|_| sys(&name, "capabilities/sw").is_some_and(|sw| sw & 1 << SW_LID != 0)) {
                policy.closed = closed;
                eprintln!("sleepd: {name} is the cover's sensor, {}", if closed { "closed" } else { "open" });
            }
            if sys(&name, "capabilities/key").is_some_and(|keys| keys >> KEY_POWER & 1 != 0) {
                eprintln!("sleepd: {name} has the power key");
            }
            // The kernel reports a closed cover as an event to whoever opens the sensor first:
            // that is the state at the start too, not a cover seen closing.
            let mut waiting = [0u8; 64 * EVENT];
            while (&device).read(&mut waiting).is_ok_and(|n| n > 0) {}
            devices.push((name, device));
        }
    }
}

/// What an input device can do, from /sys: the low 128 bits of the list `file`.
fn sys(name: &str, file: &str) -> Option<u128> {
    let text = fs::read_to_string(format!("/sys/class/input/{name}/device/{file}")).ok()?;
    // Words of 64 bits in hexadecimal, the highest first.
    let mut words = text.split_whitespace().rev().map(|word| u64::from_str_radix(word, 16).unwrap_or(0) as u128);
    Some(words.next()? | words.next().unwrap_or(0) << 64)
}

/// The kernel's count of events that would wake the tablet. Reading it waits while some driver
/// holds the tablet awake; `None` if that takes more than two seconds.
// shortcut: a read that never ends keeps its thread; they pile up, one per try, only while a
// driver holds the tablet awake for good, which none of this tablet's does.
fn wakeup_count() -> Option<String> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || send.send(fs::read_to_string("/sys/power/wakeup_count")));
    receive.recv_timeout(Duration::from_secs(2)).ok()?.ok()
}

/// Shows the power menu, unless it is there already. It gets a workspace of its own, and goes back to the
/// one before when it closes: a program it covered would otherwise have to ask for the whole screen
/// again, which KOReader does not. Without a desktop there is no menu.
fn power_menu() {
    const SHOW: &str = r#"sway="swaymsg -q -s /run/user/0/sway-ipc.0.$(pidof sway).sock"
$sway '[app_id="^power$"] focus' 2> /dev/null || $sway 'workspace power; exec settings power'"#;
    if !Command::new("sh").args(["-c", SHOW]).status().is_ok_and(|done| done.success()) {
        eprintln!("sleepd: no power menu");
    }
}

/// Sleeps, and comes back when the tablet is awake again, with what `Policy` is to hear of it.
fn sleep(state: &str, devices: &[(String, File)]) -> Input {
    if Path::new("/tmp/awake").exists() {
        eprintln!("sleepd: would sleep now, but /tmp/awake exists");
        return Input::Slept(false);
    }
    let Some(count) = wakeup_count() else {
        eprintln!("sleepd: something holds the tablet awake (see /sys/kernel/debug/wakeup_sources)");
        return Input::Slept(false);
    };
    let charging = plugged();
    let state = if charging { "freeze" } else { state };
    press(devices, KEY_SLEEP);
    thread::sleep(Duration::from_millis(SAVE_MS));
    let slept = suspend(state, &count);
    press(devices, KEY_WAKEUP);
    if slept && state == "mem" {
        thread::spawn(replug);
        thread::spawn(bluetooth_again);
    }
    if slept && charging {
        thread::sleep(Duration::from_millis(LOOK_MS));
        if !plugged() {
            return Input::Pulled;
        }
    }
    Input::Slept(slept)
}

/// Does what pulling the USB cable and putting it back does.
// shortcut: hides that the USB driver does not come back whole from the deep sleep; when that is
// mended in the kernel, this can go.
fn replug() {
    const CONTROLLER: &str = "/sys/kernel/config/usb_gadget/nomad/UDC";
    let Ok(name) = fs::read_to_string(CONTROLLER) else { return };
    let off = fs::write(CONTROLLER, "\n");
    thread::sleep(Duration::from_millis(300));
    if let Err(e) = off.and_then(|()| fs::write(CONTROLLER, name)) {
        eprintln!("sleepd: USB does not come back: {e}");
    }
}

/// The deep sleep takes the radio's supply, and with it what its driver had told it: Bluetooth
/// that was on is started anew.
fn bluetooth_again() {
    if !Path::new("/sys/class/bluetooth/hci0").exists() {
        return;
    }
    for way in [&["off"][..], &[]] {
        if !Command::new("bluetooth").args(way).status().is_ok_and(|done| done.success()) {
            eprintln!("sleepd: bluetooth {way:?} failed");
        }
    }
}

fn suspend(state: &str, count: &str) -> bool {
    // SAFETY: Takes and returns nothing. Android's storage is mounted for writing: everything
    // goes out before the tablet may be left lying asleep.
    unsafe { sync() };
    // The kernel takes the count back only if nothing has happened since it was read, and then
    // calls the sleep off if something does.
    if fs::write("/sys/power/wakeup_count", count).is_err() {
        eprintln!("sleepd: a key or the cover moved first, no sleep");
        return false;
    }
    match fs::write("/sys/power/state", state) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("sleepd: no sleep: {e}");
            false
        }
    }
}

fn main() {
    let state = if std::env::args().any(|arg| arg == "--mem") { "mem" } else { "freeze" };
    let _ = fs::write("/tmp/sleepd", ""); // Settings offers "When not used" only while this runs
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let (mut policy, mut devices, mut auto) = (Policy::default(), Vec::new(), None);
    let mut scanned = None;
    loop {
        if scanned.map_or(true, |at| now() - at >= SCAN_MS) {
            scan(&mut devices, &mut policy);
            let settings = fs::read_to_string("/cache/mainline/settings/settings.txt").unwrap_or_default();
            auto = auto_sleep(&settings);
            // Counts as use, so the minutes start anew when the charger is pulled.
            if stays_awake(&settings, plugged()) {
                policy.step(now(), Input::Used, auto);
            }
            scanned = Some(now());
        }
        let wait = policy.due(auto).map_or(SCAN_MS, |at| at.saturating_sub(now()).min(SCAN_MS));
        let mut fds: Vec<PollFd> = devices.iter().map(|(_, device)| PollFd { fd: device.as_raw_fd(), events: POLLIN, revents: 0 }).collect();
        // SAFETY: `fds` holds as many entries as the count says.
        unsafe { poll(fds.as_mut_ptr(), fds.len() as c_ulong, wait as c_int + 1) };
        let mut to_sleep = false;
        let mut gone = Vec::new();
        for (at, fd) in fds.iter().enumerate().filter(|(_, fd)| fd.revents != 0) {
            let mut events = [0u8; 64 * EVENT];
            match devices[at].1.read(&mut events) {
                Ok(n) if n > 0 => {
                    for input in events[..n].chunks_exact(EVENT).filter_map(input) {
                        to_sleep |= policy.step(now(), input, auto);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                _ => gone.push(fd.fd), // the device was taken away
            }
        }
        devices.retain(|(_, device)| !gone.contains(&device.as_raw_fd()));
        to_sleep |= policy.step(now(), Input::Tick, auto);
        if policy.held(now()) {
            thread::spawn(power_menu);
        }
        if to_sleep {
            let over = sleep(state, &devices);
            policy.step(now(), over, auto);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `inputs` (time, what) and returns the times at which the tablet was sent to sleep;
    /// every sleep takes no time and works.
    fn run(policy: &mut Policy, inputs: &[(u64, Input)]) -> Vec<u64> {
        let mut slept = Vec::new();
        for &(at, input) in inputs {
            if policy.step(at, input, None) {
                slept.push(at);
                policy.step(at, Input::Slept(true), None);
            }
        }
        slept
    }

    #[test]
    fn a_short_press_sleeps_and_the_next_only_wakes() {
        let mut policy = Policy::default();
        // Press and let go: asleep at the release. The waking press arrives right after the
        // sleep (same clock: it does not run while asleep), then nothing more happens.
        let inputs = [(100, Input::Key(true)), (250, Input::Key(false)), (260, Input::Key(true)), (400, Input::Key(false)), (5000, Input::Tick)];
        assert_eq!(run(&mut policy, &inputs), [250]);
        // The same when the waking press is held for long, and when only its release is seen.
        let mut policy = Policy::default();
        let inputs = [(100, Input::Key(true)), (250, Input::Key(false)), (260, Input::Key(true)), (4000, Input::Key(false)), (4001, Input::Key(false))];
        assert_eq!(run(&mut policy, &inputs), [250]);
        // A press after the quiet second sleeps again; one press never sleeps twice.
        assert_eq!(run(&mut policy, &[(5000, Input::Key(true)), (5100, Input::Key(false)), (5101, Input::Key(false)), (5102, Input::Tick)]), [5100]);
    }

    #[test]
    fn a_long_press_does_not_sleep() {
        let mut policy = Policy::default();
        assert_eq!(run(&mut policy, &[(0, Input::Key(true)), (LONG_MS, Input::Key(false))]), []);
        assert_eq!(run(&mut policy, &[(2000, Input::Key(true)), (2000 + LONG_MS - 1, Input::Key(false))]), [2000 + LONG_MS - 1]);
    }

    #[test]
    fn a_key_held_for_long_brings_up_the_menu_once() {
        let mut policy = Policy::default();
        policy.step(2000, Input::Key(true), None);
        assert_eq!(policy.due(None), Some(2000 + LONG_MS));
        assert!(!policy.held(2000 + LONG_MS - 1) && policy.held(2000 + LONG_MS));
        assert!(!policy.held(9000) && policy.due(None).is_none());
        // Letting go afterwards sends nothing to sleep.
        assert!(!policy.step(9000, Input::Key(false), None));
        // Let go in time: no menu. Nor from the press that wakes the tablet, or inside the closed cover.
        assert_eq!(run(&mut policy, &[(10_000, Input::Key(true)), (10_100, Input::Key(false)), (10_110, Input::Key(true))]), [10_100]);
        assert!(!policy.held(20_000));
        let mut policy = Policy { closed: true, ..Policy::default() };
        policy.step(2000, Input::Key(true), None);
        assert!(!policy.held(9000));
    }

    #[test]
    fn the_cover_sleeps_and_wakes() {
        let mut policy = Policy::default();
        // Closing sleeps; opening (which wakes the tablet) leaves it awake for good.
        assert_eq!(run(&mut policy, &[(100, Input::Lid(true)), (110, Input::Lid(false)), (60_000, Input::Tick)]), [100]);
        assert_eq!((policy.closed, policy.again), (false, None));
    }

    #[test]
    fn a_key_inside_the_closed_cover_does_not_leave_it_awake() {
        let mut policy = Policy::default();
        // Asleep at 100 by the cover. The key wakes it (the kernel does): its press arrives at
        // 110. Two seconds after the waking it sleeps again, and again after the next press.
        let inputs = [
            (100, Input::Lid(true)),
            (110, Input::Key(true)),
            (300, Input::Key(false)),
            (100 + AGAIN_MS - 1, Input::Tick),
            (100 + AGAIN_MS, Input::Tick),
            (2200, Input::Key(true)),
            (2300, Input::Key(false)),
            (2100 + AGAIN_MS, Input::Tick),
        ];
        assert_eq!(run(&mut policy, &inputs), [100, 100 + AGAIN_MS, 2100 + AGAIN_MS]);
        // A press later than the quiet second, still inside the cover: nothing either.
        assert_eq!(run(&mut policy, &[(9000, Input::Key(true)), (9100, Input::Key(false))]), []);
        // The cover opens before the two seconds are over: awake for good.
        assert_eq!(run(&mut policy, &[(9200, Input::Lid(false)), (9300, Input::Lid(true)), (9400, Input::Lid(false)), (20_000, Input::Tick)]), [9300]);
    }

    #[test]
    fn the_cover_at_start_decides_nothing() {
        // As `scan` leaves it for a tablet started inside its cover.
        let mut policy = Policy { closed: true, ..Policy::default() };
        assert_eq!(policy.due(None), None);
        assert_eq!(run(&mut policy, &[(0, Input::Tick), (100, Input::Key(true)), (200, Input::Key(false)), (90_000, Input::Tick)]), []);
        // Opened and closed again, it sleeps.
        assert_eq!(run(&mut policy, &[(100_000, Input::Lid(false)), (101_000, Input::Lid(true))]), [101_000]);
    }

    #[test]
    fn a_sleep_that_fails_is_not_tried_for_ever() {
        let mut policy = Policy::default();
        // By the key, cover open: one try, then the tablet stays awake.
        assert!(!policy.step(0, Input::Key(true), None) && policy.step(100, Input::Key(false), None));
        policy.step(100, Input::Slept(false), None);
        assert_eq!(policy.due(None), None);
        assert!(!policy.step(600_000, Input::Tick, None));
        // By the cover: again after 4 s, 8 s, ... and never more than 256 s apart.
        let (mut policy, mut at) = (Policy::default(), 700_000);
        assert!(policy.step(at, Input::Lid(true), None));
        for failed in 1..12 {
            policy.step(at, Input::Slept(false), None);
            let wait = AGAIN_MS << failed.min(7);
            assert_eq!(policy.due(None), Some(at + wait));
            assert!(!policy.step(at + wait - 1, Input::Tick, None) && policy.step(at + wait, Input::Tick, None));
            at += wait;
        }
        // One that works starts the count again.
        policy.step(at, Input::Slept(true), None);
        assert_eq!(policy.due(None), Some(at + AGAIN_MS));
    }

    #[test]
    fn unused_for_the_chosen_minutes() {
        let auto = auto_sleep("wifi=on\nauto_sleep=5\n");
        assert_eq!(auto, Some(300_000));
        let mut policy = Policy::default();
        assert!(!policy.step(299_999, Input::Tick, auto));
        // The pen moved: the minutes start again.
        policy.step(299_999, Input::Used, auto);
        assert_eq!(policy.due(auto), Some(599_999));
        assert!(!policy.step(599_998, Input::Tick, auto) && policy.step(599_999, Input::Tick, auto));
        // After the sleep too, also after one that failed.
        policy.step(599_999, Input::Slept(false), auto);
        assert!(!policy.step(600_000, Input::Tick, auto));
        assert_eq!(policy.due(auto), Some(899_999));
        assert_eq!([auto_sleep(""), auto_sleep("auto_sleep=never"), auto_sleep("auto_sleep=0"), auto_sleep("auto_sleep=5\n auto_sleep = 9 \nauto_sleep=never")], [None; 4]);
        assert_eq!(auto_sleep("auto_sleep=never\nauto_sleep= 15"), Some(900_000));
    }

    #[test]
    fn awake_on_the_charger_only_if_chosen() {
        let on = "auto_sleep=5\nawake_plugged=on\n";
        assert!(stays_awake(on, true) && !stays_awake(on, false));
        assert!(!stays_awake("auto_sleep=5\n", true) && !stays_awake("awake_plugged=off\n", true));
    }

    #[test]
    fn the_charger_pulled_from_a_sleeping_tablet() {
        let asleep = || {
            let mut policy = Policy::default();
            assert!(!policy.step(0, Input::Key(true), None) && policy.step(100, Input::Key(false), None));
            assert!(!policy.step(200, Input::Pulled, None));
            policy
        };
        // It sleeps again by itself, also after a sleep that failed, and then only once.
        let mut policy = asleep();
        assert!(!policy.step(199 + AGAIN_MS, Input::Tick, None) && policy.step(200 + AGAIN_MS, Input::Tick, None));
        policy.step(3000, Input::Slept(false), None);
        assert_eq!(policy.due(None), Some(3000 + 2 * AGAIN_MS));
        assert!(policy.step(3000 + 2 * AGAIN_MS, Input::Tick, None));
        policy.step(8000, Input::Slept(true), None);
        assert_eq!(policy.due(None), None);
        // The key before that wakes: no sleep at its release, and none later.
        let mut policy = asleep();
        assert_eq!(run(&mut policy, &[(1500, Input::Key(true)), (1600, Input::Key(false)), (60_000, Input::Tick)]), []);
        // Inside a closed cover the key changes nothing; opening the cover does.
        let mut policy = Policy::default();
        assert!(policy.step(0, Input::Lid(true), None));
        policy.step(100, Input::Pulled, None);
        policy.step(200, Input::Key(true), None);
        assert_eq!(policy.due(None), Some(100 + AGAIN_MS));
        policy.step(300, Input::Lid(false), None);
        assert_eq!(policy.due(None), None);
    }

    #[test]
    fn events_as_the_kernel_writes_them() {
        assert_eq!(input(&event(EV_KEY, KEY_POWER, 1)), Some(Input::Key(true)));
        assert_eq!(input(&event(EV_KEY, KEY_POWER, 0)), Some(Input::Key(false)));
        assert_eq!(input(&event(EV_KEY, KEY_POWER, 2)), None);
        assert_eq!(input(&event(EV_SW, SW_LID, 1)), Some(Input::Lid(true)));
        assert_eq!(input(&event(EV_SW, SW_LID, 0)), Some(Input::Lid(false)));
        assert_eq!(input(&event(3, 0, 512)), Some(Input::Used));
        assert_eq!(eviocgsw(8), 0x8008_451b);
    }
}
