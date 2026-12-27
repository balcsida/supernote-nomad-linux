// SPDX-License-Identifier: Apache-2.0
//! The bare panel, for before there is a desktop: a picture goes to the frame buffer, and a finger or
//! the pen is read as the kernel reports it. [`run`] runs an [`App`] that way, one that otherwise has
//! a window: its first start's Wi-Fi page is the same page as in Settings.
//!
//! shortcut: the Nomad's screen and pen only (sizes below), held upright; read the sizes from the devices when
//! another tablet runs this. No side strips and no real keyboard; add them when a page here needs one.

use crate::{App, Image, Rect};
use std::io::{self, Read as _, Seek as _, Write as _};
use std::ops::Range;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Instant;
use std::{fs, thread};

/// The picture as the reader holds the tablet, and the panel it is shown on, which lies on its side.
pub const PAGE: (i32, i32) = (1404, 1872);
const PANEL: (i32, i32) = (1872, 1404);
/// How far the pen's own numbers go across and down the panel.
const PEN: (i32, i32) = (15819, 11864);

/// A finger, or the pen's tip, on the glass; places are the page's.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Touch {
    Down((i32, i32)),
    Up((i32, i32)),
}

/// The page's point for a point of the panel: the page's top is the panel's left edge.
fn upright((x, y): (i32, i32)) -> (i32, i32) {
    (PANEL.1 - 1 - y, x)
}

/// These lines of the panel as the frame buffer wants them: the page turned, four bytes a pixel.
fn turned(page: &[u32], lines: Range<i32>) -> Vec<u8> {
    let mut panel = Vec::with_capacity((lines.len() as i32 * PANEL.0 * 4) as usize);
    for y in lines {
        for x in 0..PANEL.0 {
            let (px, py) = upright((x, y));
            panel.extend_from_slice(&page[(py * PAGE.0 + px) as usize].to_le_bytes());
        }
    }
    panel
}

/// Shows `part` of a picture the size of [`PAGE`]; as whole lines of the panel, which are columns of the page.
pub fn show(image: &Image, part: Rect) -> io::Result<()> {
    let lines = PANEL.1 - part.x - part.w..PANEL.1 - part.x;
    let mut screen = fs::OpenOptions::new().write(true).open("/dev/fb0")?;
    screen.seek(io::SeekFrom::Start((lines.start * PANEL.0 * 4) as u64))?;
    screen.write_all(&turned(image.pixels(), lines))
}

/// Follows one device's reports and says when a finger or the pen comes down and leaves.
#[derive(Default)]
struct Follow {
    pen: bool,
    at: (Option<i32>, Option<i32>),
    down: bool,
    was_down: bool,
}

impl Follow {
    /// One report line of the kernel: its type, code and value.
    fn feed(&mut self, kind: u16, code: u16, value: i32) -> Option<Touch> {
        match (kind, code) {
            // A finger's place (the first finger's will do), or the pen's.
            (3, 0x35) | (3, 0) => self.at.0 = Some(value),
            (3, 0x36) | (3, 1) => self.at.1 = Some(value),
            // BTN_TOUCH: a finger on the glass, or the pen's tip pressed (not: the pen hovering).
            (1, 0x14a) => self.down = value != 0,
            // The end of a report.
            (0, 0) if self.down != self.was_down => {
                let (x, y) = (self.at.0?, self.at.1?);
                self.was_down = self.down;
                let at = upright(if self.pen { (x * PANEL.0 / PEN.0, y * PANEL.1 / PEN.1) } else { (x, y) });
                return Some(if self.down { Touch::Down(at) } else { Touch::Up(at) });
            }
            _ => {}
        }
        None
    }
}

/// Reads the touchscreen and the pen, each in its own thread, and sends what they do.
pub fn listen(touches: &Sender<Touch>) {
    for entry in fs::read_dir("/sys/class/input").into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let label = fs::read_to_string(entry.path().join("device/name")).unwrap_or_default();
        let pen = label.contains("Digitizer");
        if !name.starts_with("event") || !(pen || label.trim() == "Nomad touchscreen") {
            continue;
        }
        let Ok(mut device) = fs::File::open(format!("/dev/input/{name}")) else { continue };
        let touches = touches.clone();
        thread::spawn(move || {
            let (mut follow, mut report) = (Follow { pen, ..Follow::default() }, [0u8; 24]);
            // struct input_event of a 64-bit kernel: 16 bytes of time, type, code, value.
            while device.read_exact(&mut report).is_ok() {
                let (kind, code) = (u16::from_le_bytes([report[16], report[17]]), u16::from_le_bytes([report[18], report[19]]));
                let value = i32::from_le_bytes([report[20], report[21], report[22], report[23]]);
                if follow.feed(kind, code, value).is_some_and(|touch| touches.send(touch).is_err()) {
                    return;
                }
            }
        });
    }
}

/// Runs `app` on the whole panel until it is done; an error if there is no screen, or nothing to touch it with.
pub fn run(app: &mut impl App) -> io::Result<()> {
    let (sender, touches) = mpsc::channel();
    listen(&sender);
    drop(sender);
    drive(app, &touches, show)
}

fn drive(app: &mut impl App, touches: &Receiver<Touch>, mut show: impl FnMut(&Image, Rect) -> io::Result<()>) -> io::Result<()> {
    let mut image = Image::new(PAGE.0, PAGE.1);
    let mut down = ((0, 0), Instant::now());
    app.screen(1, "");
    app.draw(&mut image.canvas());
    show(&image, Rect::new(0, 0, PAGE.0, PAGE.1))?;
    while app.running() {
        let touch = match app.wait() {
            Some(wait) => touches.recv_timeout(wait),
            None => touches.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mut canvas = image.canvas();
        match touch {
            Ok(Touch::Down(at)) => {
                down = (at, Instant::now());
                app.touch(&mut canvas, at);
            }
            Ok(Touch::Up(at)) => app.release(&mut canvas, down.0, at, down.1.elapsed()),
            Err(RecvTimeoutError::Timeout) => app.tick(&mut canvas),
            Err(RecvTimeoutError::Disconnected) => return Err(io::Error::other("no touchscreen and no pen")),
        }
        if let Some(part) = canvas.damage() {
            show(&image, part)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Canvas, BLACK, WHITE};
    use std::time::Duration;

    fn feed(follow: &mut Follow, reports: &[(u16, u16, i32)]) -> Vec<Touch> {
        reports.iter().filter_map(|&(kind, code, value)| follow.feed(kind, code, value)).collect()
    }

    #[test]
    fn a_finger_comes_down_once_and_leaves_where_it_went() {
        // The panel's point for the page's (700, 780), as the touchscreen reports it.
        let (x, y) = (780, PANEL.1 - 1 - 700);
        let reports = [(3, 0x39, 5), (3, 0x35, x), (3, 0x36, y), (1, 0x14a, 1), (0, 0, 0), (3, 0x35, x + 3), (0, 0, 0), (3, 0x39, -1), (1, 0x14a, 0), (0, 0, 0)];
        assert_eq!(feed(&mut Follow::default(), &reports), [Touch::Down((700, 780)), Touch::Up((700, 783))]);
    }

    #[test]
    fn the_pen_touches_by_pressing_not_by_hovering() {
        let (x, y) = (PEN.0 / 2, PEN.1 / 4);
        let mut pen = Follow { pen: true, ..Follow::default() };
        // In reach, hovering: BTN_TOOL_PEN, places, no BTN_TOUCH.
        assert_eq!(feed(&mut pen, &[(1, 0x140, 1), (3, 0, x), (3, 1, y), (0, 0, 0), (3, 0, x + 9), (0, 0, 0)]), []);
        assert_eq!(feed(&mut pen, &[(3, 0, x), (1, 0x14a, 1), (3, 0x18, 900), (0, 0, 0)]), [Touch::Down((PANEL.1 - 1 - 351, 935))]);
    }

    #[test]
    fn the_picture_is_turned_onto_the_panel() {
        let mut page = vec![WHITE; (PAGE.0 * PAGE.1) as usize];
        // The page's top left corner is the panel's bottom left; its top right the panel's top left.
        page[0] = 1;
        page[(PAGE.0 - 1) as usize] = 2;
        let panel = turned(&page, 0..PANEL.1);
        let pixel = |x: i32, y: i32| u32::from_le_bytes(panel[((y * PANEL.0 + x) * 4) as usize..][..4].try_into().unwrap());
        assert_eq!(panel.len(), (PANEL.0 * PANEL.1 * 4) as usize);
        assert_eq!((pixel(0, PANEL.1 - 1), pixel(0, 0)), (1, 2));
        // A part of it is the same lines.
        assert!(turned(&page, 10..12) == panel[(10 * PANEL.0 * 4) as usize..(12 * PANEL.0 * 4) as usize]);
    }

    /// Marks where it is touched, counts its ticks, and is done when the finger leaves.
    #[derive(Default)]
    struct Marks(u32, Option<((i32, i32), (i32, i32))>);

    impl App for Marks {
        fn draw(&mut self, canvas: &mut Canvas) {
            canvas.fill(Rect::new(0, 0, PAGE.0, PAGE.1), WHITE);
        }
        fn touch(&mut self, canvas: &mut Canvas, (x, y): (i32, i32)) {
            canvas.fill(Rect::new(x, y, 10, 10), BLACK);
        }
        fn release(&mut self, _: &mut Canvas, from: (i32, i32), to: (i32, i32), _: Duration) {
            self.1 = Some((from, to));
        }
        fn wait(&self) -> Option<Duration> {
            (self.0 == 0).then_some(Duration::from_millis(1))
        }
        fn tick(&mut self, _: &mut Canvas) {
            self.0 += 1;
        }
        fn running(&self) -> bool {
            self.1.is_none()
        }
    }

    #[test]
    fn an_app_runs_until_it_is_done_and_shows_only_what_changed() {
        let ((sender, touches), mut app, mut shown) = (mpsc::channel(), Marks::default(), Vec::new());
        let hand = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            sender.send(Touch::Down((100, 200))).unwrap();
            sender.send(Touch::Up((104, 200))).unwrap();
        });
        drive(&mut app, &touches, |_, part| Ok(shown.push(part))).unwrap();
        hand.join().unwrap();
        assert_eq!((app.0, app.1), (1, Some(((100, 200), (104, 200)))));
        assert_eq!(shown, [Rect::new(0, 0, PAGE.0, PAGE.1), Rect::new(100, 200, 10, 10)]);
        // Nothing to touch it with: it does not wait for ever.
        assert!(drive(&mut Marks(1, None), &touches, |_, _| Ok(())).is_err());
    }
}
