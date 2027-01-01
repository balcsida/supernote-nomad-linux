// SPDX-License-Identifier: Apache-2.0
//! The question at power-on: Linux or Android.
//!
//!     bootmenu DEFAULT SECONDS     prints `linux` or `android`
//!
//! Draws two boxes on the screen and waits for a finger or the pen on one of them; after
//! SECONDS without, it is DEFAULT. 0 seconds ask nothing and only say what starts. Runs from
//! the first program of the Linux system, before there is a desktop (`ui::panel`). Whoever
//! calls it starts what was chosen.
//!
//!     bootmenu off                 the picture for a tablet that is switched off
//!
//! The screen keeps its last picture without power, so the last thing of a shutdown is one that says
//! how to switch the tablet on again. It is drawn once the desktop is gone (/etc/inittab).

use std::{env, fs};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use ui::panel::{self, Touch, PAGE};
use ui::{Align, Face, Image, Rect, Type, BLACK, BODY, HEAD, WHITE};

const LINUX: Rect = Rect::new(152, 620, 1100, 320);
const ANDROID: Rect = Rect::new(152, 1040, 1100, 320);
const BIG: Type = Type { face: Face::Bold, px: 96 };
/// Below the power button, which is in the top edge on the right.
const BUTTON: Rect = Rect::new(1052, 48, 200, 200);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Os {
    Linux,
    Android,
}

impl Os {
    fn name(self) -> &'static str {
        if self == Os::Linux { "linux" } else { "android" }
    }
}

fn chosen(at: (i32, i32)) -> Option<Os> {
    if LINUX.contains(at) { Some(Os::Linux) } else if ANDROID.contains(at) { Some(Os::Android) } else { None }
}

/// The picture: the question while `picked` is none, then what is being started.
fn picture(default: Os, seconds: u64, picked: Option<Os>) -> Image {
    let mut image = Image::new(PAGE.0, PAGE.1);
    let mut c = image.canvas();
    c.fill(Rect::new(0, 0, PAGE.0, PAGE.1), WHITE);
    c.text("Supernote Nomad", LINUX.x, 384, HEAD, BLACK);
    c.text(if picked.is_some() { "Starting" } else { "Start which system?" }, LINUX.x, 450, BIG, BLACK);
    for (os, rect, label, about) in [(Os::Linux, LINUX, "Linux", "Notes, files and settings"), (Os::Android, ANDROID, "Android", "The Supernote software")] {
        let (ink, about) = match picked {
            Some(picked) if picked == os => {
                c.round(rect, 28, BLACK);
                (WHITE, "One moment…")
            }
            Some(_) => continue,
            None => {
                // The one that starts by itself has the heavy frame.
                c.ring(rect, 28, if os == default { 12 } else { 4 }, BLACK);
                c.icon(Rect::new(rect.x + rect.w - 160, rect.y, 96, rect.h), "caret-right", 72, BLACK);
                (BLACK, about)
            }
        };
        c.text(label, rect.x + 72, rect.y + 96, BIG, ink);
        c.text(about, rect.x + 72, rect.y + 96 + BIG.cap() + 48, BODY, ink);
    }
    if picked.is_none() {
        let label = if default == Os::Linux { "Linux" } else { "Android" };
        c.text(&format!("{label} starts by itself in {seconds} seconds."), LINUX.x, 1440, BODY, BLACK);
    }
    image
}

/// What stays on the screen while the tablet is off. `level` is the battery's, in percent, if it is known.
fn off(level: Option<&str>) -> Image {
    let mut image = Image::new(PAGE.0, PAGE.1);
    let mut c = image.canvas();
    c.fill(Rect::new(0, 0, PAGE.0, PAGE.1), WHITE);
    c.icon(BUTTON, "arrow-up", 200, BLACK);
    c.label(Rect::new(LINUX.x, BUTTON.y + BUTTON.h + 24, LINUX.w, 80), "Long press to power on", BODY, BLACK, Align::Right);
    c.text("Supernote Nomad", LINUX.x, 860, HEAD, BLACK);
    c.text("Powered off", LINUX.x, 926, BIG, BLACK);
    if let Some(level) = level {
        c.text(&format!("The battery was at {level}% at shutdown."), LINUX.x, 926 + BIG.cap() + 64, BODY, BLACK);
    }
    image
}

fn show(image: &Image) {
    if let Err(e) = panel::show(image, Rect::new(0, 0, PAGE.0, PAGE.1)) {
        eprintln!("bootmenu: the screen: {e}");
    }
}

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if arguments.first().map(String::as_str) == Some("off") {
        let level = fs::read_to_string("/sys/class/power_supply/rk817-battery/capacity").ok();
        return show(&off(level.as_deref().map(str::trim)));
    }
    let default = if arguments.first().map(String::as_str) == Some("linux") { Os::Linux } else { Os::Android };
    let seconds = arguments.get(1).and_then(|seconds| seconds.parse().ok()).unwrap_or(10);
    // `sender` stays: without a touchscreen the time still runs.
    let (sender, touches) = mpsc::channel();
    panel::listen(&sender);
    if seconds > 0 {
        show(&picture(default, seconds, None));
    }
    let end = Instant::now() + Duration::from_secs(seconds);
    let picked = loop {
        match touches.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(Touch::Down(at)) => match chosen(at) {
                Some(os) => break os,
                None => continue,
            },
            Ok(Touch::Up(_)) => continue,
            Err(_) => break default,
        }
    };
    show(&picture(default, seconds, Some(picked)));
    println!("{}", picked.name());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_touch_on_a_box_chooses_it_and_beside_them_nothing() {
        for (rect, os) in [(LINUX, Os::Linux), (ANDROID, Os::Android)] {
            assert_eq!(chosen((rect.x + rect.w / 2, rect.y + rect.h / 2)), Some(os));
        }
        assert_eq!(chosen((30, 30)), None);
        assert_eq!(chosen((702, 990)), None, "between the boxes");
    }

    #[test]
    fn the_picture_asks_and_then_says_what_starts() {
        let ink = |image: &Image, rect: Rect| (rect.y..rect.y + rect.h).flat_map(|y| (rect.x..rect.x + rect.w).map(move |x| (x, y))).filter(|&(x, y)| image.pixels()[(y * PAGE.0 + x) as usize] == BLACK).count();
        let asking = picture(Os::Android, 10, None);
        // Both boxes are there, and the one that starts by itself has the heavier frame.
        assert!(ink(&asking, LINUX) > 1000 && ink(&asking, ANDROID) > ink(&asking, LINUX));
        let started = picture(Os::Android, 10, Some(Os::Linux));
        assert!(ink(&started, LINUX) > (LINUX.w * LINUX.h / 2) as usize && ink(&started, ANDROID) == 0);
        if let Ok(folder) = env::var("BOOTMENU_SHOTS") {
            let mut asking = asking;
            fs::write(format!("{folder}/asking.ppm"), asking.canvas().ppm()).unwrap();
        }
    }

    #[test]
    fn the_picture_of_a_tablet_that_is_off_points_at_the_button() {
        let ink = |image: &Image, rect: Rect| (rect.y..rect.y + rect.h).any(|y| (rect.x..rect.x + rect.w).any(|x| image.pixels()[(y * PAGE.0 + x) as usize] == BLACK));
        let (known, unknown) = (off(Some("83")), off(None));
        let battery = Rect::new(LINUX.x, 1040, LINUX.w, 100);
        assert!(ink(&known, BUTTON) && ink(&known, battery));
        assert!(ink(&unknown, BUTTON) && !ink(&unknown, battery), "no number that nobody read");
        if let Ok(folder) = env::var("BOOTMENU_SHOTS") {
            let mut known = known;
            fs::write(format!("{folder}/off.ppm"), known.canvas().ppm()).unwrap();
        }
    }
}
