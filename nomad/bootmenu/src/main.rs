// SPDX-License-Identifier: Apache-2.0
//! The question at power-on: Linux or Android.
//!
//!     bootmenu DEFAULT SECONDS     prints `linux` or `android`
//!
//! Draws two boxes on the screen and waits for a finger or the pen on one of them; after
//! SECONDS without, it is DEFAULT. Runs from the first program of the Linux system, before
//! there is a desktop: it writes the picture to the frame buffer and reads the touchscreen and
//! the pen as the kernel reports them. Whoever calls it starts what was chosen.
//!
//! shortcut: the Nomad's screen and pen only (sizes below), read the sizes from the devices when another tablet runs this.

use std::io::{Read as _, Write as _};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{env, fs, thread};
use ui::{Face, Image, Rect, Type, BLACK, BODY, HEAD, WHITE};

/// The picture as the reader holds the tablet, and the panel it is shown on, which lies on its side.
const PAGE: (i32, i32) = (1404, 1872);
const PANEL: (i32, i32) = (1872, 1404);
/// How far the pen's own numbers go across and down the panel.
const PEN: (i32, i32) = (15819, 11864);
const LINUX: Rect = Rect::new(152, 620, 1100, 320);
const ANDROID: Rect = Rect::new(152, 1040, 1100, 320);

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

/// The page's point for a point of the panel: the page's top is the panel's left edge.
fn upright((x, y): (i32, i32)) -> (i32, i32) {
    (PANEL.1 - 1 - y, x)
}

/// The picture as the frame buffer wants it: turned onto the panel, four bytes a pixel.
fn turned(page: &[u32]) -> Vec<u8> {
    let mut panel = Vec::with_capacity(page.len() * 4);
    for y in 0..PANEL.1 {
        for x in 0..PANEL.0 {
            let (px, py) = upright((x, y));
            panel.extend_from_slice(&page[(py * PAGE.0 + px) as usize].to_le_bytes());
        }
    }
    panel
}

fn chosen(at: (i32, i32)) -> Option<Os> {
    if LINUX.contains(at) { Some(Os::Linux) } else if ANDROID.contains(at) { Some(Os::Android) } else { None }
}

/// The picture: the question while `picked` is none, then what is being started.
fn picture(default: Os, seconds: u64, picked: Option<Os>) -> Image {
    const BIG: Type = Type { face: Face::Bold, px: 96 };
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

/// Follows one device's reports and says where on the page a finger or the pen came down.
#[derive(Default)]
struct Taps {
    pen: bool,
    at: (Option<i32>, Option<i32>),
    down: bool,
    was_down: bool,
}

impl Taps {
    /// One report line of the kernel: its type, code and value.
    fn feed(&mut self, kind: u16, code: u16, value: i32) -> Option<(i32, i32)> {
        match (kind, code) {
            // A finger's place (the first finger's will do), or the pen's.
            (3, 0x35) | (3, 0) => self.at.0 = Some(value),
            (3, 0x36) | (3, 1) => self.at.1 = Some(value),
            // BTN_TOUCH: a finger on the glass, or the pen's tip pressed (not: the pen hovering).
            (1, 0x14a) => self.down = value != 0,
            // The end of a report: a tap counts at the moment of coming down.
            (0, 0) => {
                let came_down = self.down && !self.was_down;
                self.was_down = self.down;
                if let (true, (Some(x), Some(y))) = (came_down, self.at) {
                    let on_panel = if self.pen { (x * PANEL.0 / PEN.0, y * PANEL.1 / PEN.1) } else { (x, y) };
                    return Some(upright(on_panel));
                }
            }
            _ => {}
        }
        None
    }
}

/// Reads the touchscreen and the pen, each in its own thread, and sends their taps.
fn listen(taps: &mpsc::Sender<(i32, i32)>) {
    for entry in fs::read_dir("/sys/class/input").into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let label = fs::read_to_string(entry.path().join("device/name")).unwrap_or_default();
        let pen = label.contains("Digitizer");
        if !name.starts_with("event") || !(pen || label.trim() == "Nomad touchscreen") {
            continue;
        }
        let Ok(mut device) = fs::File::open(format!("/dev/input/{name}")) else { continue };
        let taps = taps.clone();
        thread::spawn(move || {
            let (mut state, mut report) = (Taps { pen, ..Taps::default() }, [0u8; 24]);
            // struct input_event of a 64-bit kernel: 16 bytes of time, type, code, value.
            while device.read_exact(&mut report).is_ok() {
                let (kind, code) = (u16::from_le_bytes([report[16], report[17]]), u16::from_le_bytes([report[18], report[19]]));
                let value = i32::from_le_bytes([report[20], report[21], report[22], report[23]]);
                if let Some(at) = state.feed(kind, code, value) {
                    let _ = taps.send(at);
                }
            }
        });
    }
}

fn show(image: &Image) {
    if let Err(e) = fs::OpenOptions::new().write(true).open("/dev/fb0").and_then(|mut screen| screen.write_all(&turned(image.pixels()))) {
        eprintln!("bootmenu: the screen: {e}");
    }
}

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let default = if arguments.first().map(String::as_str) == Some("linux") { Os::Linux } else { Os::Android };
    let seconds = arguments.get(1).and_then(|seconds| seconds.parse().ok()).unwrap_or(10);
    let (sender, taps) = mpsc::channel();
    listen(&sender);
    show(&picture(default, seconds, None));
    let end = Instant::now() + Duration::from_secs(seconds);
    let picked = loop {
        match taps.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(at) => match chosen(at) {
                Some(os) => break os,
                None => continue,
            },
            Err(_) => break default,
        }
    };
    show(&picture(default, seconds, Some(picked)));
    println!("{}", picked.name());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(taps: &mut Taps, reports: &[(u16, u16, i32)]) -> Vec<(i32, i32)> {
        reports.iter().filter_map(|&(kind, code, value)| taps.feed(kind, code, value)).collect()
    }

    #[test]
    fn a_finger_on_a_box_chooses_it_and_beside_them_nothing() {
        // The panel's point for the middle of each box, as the touchscreen reports it.
        let panel = |(px, py): (i32, i32)| (py, PANEL.1 - 1 - px);
        for (rect, os) in [(LINUX, Os::Linux), (ANDROID, Os::Android)] {
            let (x, y) = panel((rect.x + rect.w / 2, rect.y + rect.h / 2));
            let mut finger = Taps::default();
            let at = tap(&mut finger, &[(3, 0x39, 5), (3, 0x35, x), (3, 0x36, y), (1, 0x14a, 1), (0, 0, 0), (3, 0x35, x + 3), (0, 0, 0), (3, 0x39, -1), (1, 0x14a, 0), (0, 0, 0)]);
            assert_eq!(at.len(), 1, "one tap, when the finger comes down");
            assert_eq!(chosen(at[0]), Some(os));
        }
        assert_eq!(chosen(upright((30, 30))), None);
        assert_eq!(chosen((702, 990)), None, "between the boxes");
    }

    #[test]
    fn the_pen_chooses_by_pressing_not_by_hovering() {
        let (px, py) = (ANDROID.x + 40, ANDROID.y + 40);
        let (x, y) = (py * PEN.0 / PANEL.0, (PANEL.1 - 1 - px) * PEN.1 / PANEL.1);
        let mut pen = Taps { pen: true, ..Taps::default() };
        // In reach, hovering over the box: BTN_TOOL_PEN, places, no BTN_TOUCH.
        assert_eq!(tap(&mut pen, &[(1, 0x140, 1), (3, 0, x), (3, 1, y), (0, 0, 0), (3, 0, x + 9), (0, 0, 0)]), []);
        let at = tap(&mut pen, &[(1, 0x14a, 1), (3, 0x18, 900), (0, 0, 0)]);
        assert_eq!(at.len(), 1);
        assert_eq!(chosen(at[0]), Some(Os::Android));
    }

    #[test]
    fn the_picture_is_turned_onto_the_panel() {
        let mut page = vec![WHITE; (PAGE.0 * PAGE.1) as usize];
        // The page's top left corner is the panel's bottom left; its top right the panel's top left.
        page[0] = 1;
        page[(PAGE.0 - 1) as usize] = 2;
        let panel = turned(&page);
        let pixel = |x: i32, y: i32| u32::from_le_bytes(panel[((y * PANEL.0 + x) * 4) as usize..][..4].try_into().unwrap());
        assert_eq!(panel.len(), (PANEL.0 * PANEL.1 * 4) as usize);
        assert_eq!((pixel(0, PANEL.1 - 1), pixel(0, 0)), (1, 2));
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
}
