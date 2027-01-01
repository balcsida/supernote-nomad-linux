// SPDX-License-Identifier: Apache-2.0
//! The end of a shutdown, when everything else has stopped, and the start of a tablet that is off and
//! is plugged in: the battery's level for as long as the charger is in; then the picture that stays on
//! the screen while the tablet is off.

use std::io::Read as _;
use std::process::Command;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use std::{fs, thread};
use ui::panel::PAGE;
use ui::{Align, Image, Rect, BLACK, BODY, HEAD, WHITE};

/// Below the power button, which is in the top edge on the right.
const BUTTON: Rect = Rect::new(1052, 48, 200, 200);
const TEXT: Rect = Rect::new(152, 860, 1100, 320);
/// How often to look at the charger and the battery.
const LOOK: Duration = Duration::from_secs(1);
/// The power key held this long starts the tablet.
const LONG: Duration = Duration::from_secs(1);

/// One file of the power chip's battery or charger.
fn supply(file: &str) -> Option<String> {
    Some(fs::read_to_string(format!("/sys/class/power_supply/rk817-{file}")).ok()?.trim().to_string())
}

/// The battery's level in percent and its state, while a charger is plugged in.
pub fn charging() -> Option<(String, String)> {
    (supply("charger/online")? == "1").then(|| Some((supply("battery/capacity")?, supply("battery/status")?)))?
}

fn page(head: &str, big: &str, text: &str) -> Image {
    let mut image = Image::new(PAGE.0, PAGE.1);
    let mut c = image.canvas();
    c.fill(Rect::new(0, 0, PAGE.0, PAGE.1), WHITE);
    c.icon(BUTTON, "arrow-up", 200, BLACK);
    c.label(Rect::new(TEXT.x, BUTTON.y + BUTTON.h + 24, TEXT.w, 80), "Long press to power on", BODY, BLACK, Align::Right);
    c.text(head, TEXT.x, TEXT.y, HEAD, BLACK);
    c.text(big, TEXT.x, TEXT.y + 66, crate::BIG, BLACK);
    c.text(text, TEXT.x, TEXT.y + 66 + crate::BIG.cap() + 64, BODY, BLACK);
    image
}

fn off(level: Option<&str>) -> Image {
    page("Supernote Nomad", "Powered off", &level.map_or(String::new(), |level| format!("The battery was at {level}% at shutdown.")))
}

fn charge(level: &str, state: &str) -> Image {
    // The words of Settings, Battery.
    let state = match state {
        "Charging" | "Full" => state,
        _ => "Plugged in, not charging",
    };
    page(state, &format!("{level}%"), "Unplug the charger to power off.")
}

/// Says when the power key goes down (true) and up.
fn listen(key: Sender<bool>) {
    for entry in fs::read_dir("/sys/class/input").into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("event") || !fs::read_to_string(entry.path().join("device/name")).is_ok_and(|label| label.contains("pwrkey")) {
            continue;
        }
        let Ok(mut device) = fs::File::open(format!("/dev/input/{name}")) else { continue };
        let key = key.clone();
        thread::spawn(move || {
            // struct input_event of a 64-bit kernel: 16 bytes of time, type, code, value.
            let mut event = [0u8; 24];
            while device.read_exact(&mut event).is_ok() {
                if event[16..20] == [1, 0, 116, 0] && key.send(event[20] != 0).is_err() {
                    return;
                }
            }
        });
    }
}

/// Shows what `look` finds, whenever that is something new, until it finds nothing: the charger is
/// pulled. True: the power key was held before that.
fn wait(keys: &Receiver<bool>, mut look: impl FnMut() -> Option<(String, String)>, mut show: impl FnMut(&str, &str)) -> bool {
    let (mut shown, mut down) = (None, None::<Instant>);
    while let Some(now) = look() {
        if shown.as_ref() != Some(&now) {
            show(&now.0, &now.1);
            shown = Some(now);
        }
        match keys.recv_timeout(down.map_or(LOOK, |down| LONG.saturating_sub(down.elapsed()))) {
            Ok(pressed) => down = pressed.then(Instant::now),
            Err(RecvTimeoutError::Timeout) if down.is_some_and(|down| down.elapsed() >= LONG) => return true,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => thread::sleep(LOOK), // no power key
        }
    }
    false
}

/// True if the tablet is to start again instead of going off.
pub fn run() -> bool {
    let (sender, keys) = mpsc::channel();
    listen(sender);
    let again = wait(&keys, charging, |level, state| {
        crate::show(&charge(level, state));
        // udev, which runs this otherwise, has stopped.
        let _ = Command::new("/usr/local/bin/charging-light").status();
    });
    if !again {
        crate::show(&off(supply("battery/capacity").as_deref()));
    }
    again
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(image: &Image, rect: Rect) -> bool {
        (rect.y..rect.y + rect.h).any(|y| (rect.x..rect.x + rect.w).any(|x| image.pixels()[(y * PAGE.0 + x) as usize] == BLACK))
    }

    #[test]
    fn the_pictures_point_at_the_button() {
        let battery = Rect::new(TEXT.x, 1040, TEXT.w, 100);
        let (known, unknown) = (off(Some("83")), off(None));
        assert!(ink(&known, BUTTON) && ink(&known, battery));
        assert!(ink(&unknown, BUTTON) && !ink(&unknown, battery), "no number that nobody read");
        for (name, mut image) in [("off", known), ("charging", charge("83", "Charging")), ("held", charge("80", "Not charging"))] {
            assert!(ink(&image, BUTTON));
            if let Ok(folder) = std::env::var("BOOTMENU_SHOTS") {
                fs::write(format!("{folder}/{name}.ppm"), image.canvas().ppm()).unwrap();
            }
        }
    }

    /// Runs `wait` on what the battery says one look after the other; returns what was shown, and its answer.
    fn run(keys: &Receiver<bool>, looks: &[&str]) -> (Vec<String>, bool) {
        let (mut looks, mut shown) = (looks.iter(), Vec::new());
        let again = wait(keys, || looks.next().map(|level| (level.to_string(), "Charging".into())), |level, _| shown.push(level.to_string()));
        (shown, again)
    }

    #[test]
    fn the_level_is_shown_when_it_changes_until_the_charger_is_pulled() {
        let (_sender, keys) = mpsc::channel();
        assert_eq!(run(&keys, &[]), (vec![], false), "no charger: off at once");
        assert_eq!(run(&keys, &["83", "83", "84"]), (vec!["83".to_string(), "84".into()], false));
    }

    #[test]
    fn only_a_long_press_starts_the_tablet() {
        let (sender, keys) = mpsc::channel();
        // Pressed and let go: on with the looks.
        sender.send(true).unwrap();
        sender.send(false).unwrap();
        assert!(!run(&keys, &["83", "83", "83"]).1);
        // Pressed and held.
        sender.send(true).unwrap();
        assert!(run(&keys, &["83"; 9]).1);
        // Without a power key it still ends with the charger.
        drop(sender);
        assert!(!run(&keys, &["83", "83"]).1);
    }
}
