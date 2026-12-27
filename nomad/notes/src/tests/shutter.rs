// SPDX-License-Identifier: Apache-2.0
//! The shutter over the notebook (`top`), on a made-up tablet: fingers and the pen come as
//! the window sends them, and `screen` is the picture the compositor would show.
//!
//! NOTES_SHOTS leaves `shutter-upright.ppm` and `shutter-lying.ppm`.

use super::*;
use crate::top::Top;
use std::os::unix::fs::PermissionsExt as _;
use ui::shutter::{Shutter, Tablet, HEIGHT};

/// What `settings status` says on the made-up tablet.
const SETTINGS: &str = "#!/bin/sh\n[ \"$1\" = status ] && { echo 'wifi=Cafe Corner 2'; echo 'last_ok=1798204800'; echo 'zone=3600'; }\n";

struct Desk {
    app: App,
    top: Top,
    screen: Vec<u32>,
    /// The width of the window that `screen` is the picture of.
    width: i32,
}

impl Desk {
    /// A notebook with a few lines on its page, on a tablet with Wi-Fi and a turn sensor.
    fn new(folder: &PathBuf) -> Self {
        for part in ["bin", "state", "tmp", "sys/class/net/wlan0", "sys/class/power_supply/rk817-battery"] {
            fs::create_dir_all(folder.join(part)).unwrap();
        }
        fs::write(folder.join("bin/settings"), SETTINGS).unwrap();
        fs::set_permissions(folder.join("bin/settings"), fs::Permissions::from_mode(0o755)).unwrap();
        for (file, text) in [("tmp/autorotate", ""), ("sys/class/net/wlan0/operstate", "up\n"), ("sys/class/power_supply/rk817-battery/capacity", "73\n"), ("sys/class/power_supply/rk817-battery/status", "Charging\n")] {
            fs::write(folder.join(file), text).unwrap();
        }
        let tablet = Tablet { root: folder.clone(), state: folder.join("state"), path: Some(folder.join("bin").into()), sway: false, clock: || (1_798_205_520, 3600) };
        let mut app = app(folder);
        for y in [760, 880, 1000, 1120] {
            pen(&mut app, &(0..40).map(|step| (200 + step * 24, y + (step % 5) * 6)).collect::<Vec<_>>());
        }
        let screen = app.canvas.pixels.clone();
        Self { app, top: Top::new(Shutter::new(tablet, "notes")), screen, width: PAGE.0 }
    }

    /// As the window does after everything it is told: the part of the screen that changed.
    fn show(&mut self) -> Option<(i32, i32, i32, i32)> {
        // A window of another shape has a new picture, with nothing on it.
        if std::mem::replace(&mut self.width, self.app.canvas.width) != self.width {
            self.screen = vec![0; self.app.canvas.pixels.len()];
        }
        self.top.lay(&mut self.app, &mut self.screen)
    }

    /// A finger down at the first place, along the others and up, 40 ms from one to the next.
    fn finger(&mut self, path: &[Point]) {
        self.top.down(&mut self.app, 1, path[0]);
        for &at in &path[1..] {
            self.app.now += 40;
            self.top.motion(&mut self.app, 1, at);
        }
        self.top.up(&mut self.app, 1);
        self.app.now += 1000;
        self.show();
    }

    /// A finger pulls the shutter down from the top edge.
    fn pull(&mut self) {
        let middle = self.app.canvas.width / 2;
        self.finger(&[(middle, 16), (middle + 6, 120), (middle + 6, 330)]);
        assert!(self.top.shutter.open());
    }

    fn shot(&self, name: &str) {
        let Some(folder) = env::var_os("NOTES_SHOTS") else { return };
        let mut file = format!("P6 {} {} 255\n", self.app.canvas.width, self.app.canvas.height).into_bytes();
        file.extend(self.screen.iter().flat_map(|pixel| [*pixel as u8; 3]));
        fs::write(PathBuf::from(folder).join(format!("{name}.ppm")), file).unwrap();
    }
}

#[test]
fn a_tap_on_a_button_at_the_top_edge_is_a_tap_and_a_pull_is_not() {
    let folder = folder("shutter-bar");
    let mut desk = Desk::new(&folder);
    // The bar's buttons reach the top edge, and fingers were measured to land 27 pixels from
    // it: such a finger may be pulling the shutter, so the button answers when it leaves.
    desk.top.down(&mut desk.app, 1, (ERASER.0, 27));
    assert!(desk.app.tool == Tool::Pen(1) && desk.show().is_none());
    desk.top.up(&mut desk.app, 1);
    assert_eq!(desk.app.tool, Tool::Eraser);
    // Lower on the button nothing waits: it answers when the finger lands, as ever.
    desk.top.down(&mut desk.app, 1, PEN[0]);
    assert_eq!(desk.app.tool, Tool::Pen(0));
    desk.top.up(&mut desk.app, 1);
    // A second finger lets the first one through at once.
    desk.top.down(&mut desk.app, 1, (ERASER.0, 20));
    desk.top.down(&mut desk.app, 2, (800, 1000));
    assert_eq!(desk.app.tool, Tool::Eraser);
    desk.top.up(&mut desk.app, 1);
    desk.top.up(&mut desk.app, 2);
    desk.finger(&[PEN[1]]);
    // A short way down from the edge is no pull: it is the tap it began as.
    desk.finger(&[(LASSO.0, 20), (LASSO.0, 70), (LASSO.0, 120)]);
    assert!(desk.app.tool == Tool::Lasso && !desk.top.shutter.open());
    desk.finger(&[PEN[1]]);

    // A pull that begins on a button opens the shutter and presses nothing.
    let page = desk.app.canvas.pixels.clone();
    desk.finger(&[(LASSO.0, 20), (LASSO.0 + 10, 150), (LASSO.0 + 10, 330)]);
    assert!(desk.top.shutter.open() && desk.app.tool == Tool::Pen(1) && desk.app.canvas.pixels == page);
    let below = (HEIGHT * PAGE.0) as usize;
    assert!(desk.screen[below..] == page[below..] && desk.screen[..below] != page[..below]);
    // Under it the notebook hears no finger: no page is turned, no button pressed.
    desk.finger(&[(900, 1000), (500, 1020)]);
    desk.finger(&[(ERASER.0, 65)]);
    assert!(desk.top.shutter.open() && desk.app.book.page == 0 && desk.app.tool == Tool::Pen(1));
    // A swipe up puts it away, and the page is there to the pixel.
    desk.finger(&[(700, 420), (700, 300), (700, 90)]);
    assert!(!desk.top.shutter.open() && desk.screen == page && desk.show().is_none());

    // The notebook's own touches are as they were: a swipe turns the page, and two quick
    // taps of two fingers put the buttons away.
    desk.finger(&[(900, 1000), (500, 1020)]);
    assert_eq!(desk.app.book.page, 1);
    for _ in 0..2 {
        desk.top.down(&mut desk.app, 1, (500, 1000));
        desk.app.now += 30;
        desk.top.down(&mut desk.app, 2, (800, 1000));
        desk.app.now += 80;
        desk.top.up(&mut desk.app, 1);
        desk.top.up(&mut desk.app, 2);
        desk.app.now += 150;
        desk.show();
    }
    assert_eq!(desk.app.ink_request()[0], 0);
    // Without the bar the page reaches the top edge: a swipe across it that begins there
    // turns the page, and the shutter still comes from there.
    desk.app.now += 1000;
    desk.finger(&[(500, 30), (700, 40), (900, 50)]);
    assert!(desk.app.book.page == 0 && !desk.top.shutter.open());
    desk.pull();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_pen_never_pulls_the_shutter_and_never_writes_through_it() {
    let folder = folder("shutter-pen");
    let mut desk = Desk::new(&folder);
    let written = strokes(&desk.app).len();
    // The pen hovers along the top edge and down from it: nothing on the screen changes.
    desk.top.shutter.near(true);
    desk.app.pen_near(true);
    for at in [(700, 10), (700, 40), (704, 200), (704, 420)] {
        desk.app.now += 5;
        desk.top.shutter.pen_at(at);
        desk.app.pen_move(at, at);
        assert!(desk.show().is_none() && !desk.top.shutter.open());
    }
    // Its tip comes down at the top edge of the page and writes down from there: that is
    // writing. The hand that holds it rests at the top edge and slides down: that is nothing.
    desk.top.shutter.pen_at((300, BAR + 4));
    desk.app.pen_move((300, BAR + 4), (300, BAR + 4));
    desk.top.pen_down(&mut desk.app, false);
    desk.top.down(&mut desk.app, 1, (900, 20));
    for y in (BAR + 24..BAR + 400).step_by(20) {
        desk.app.now += 5;
        desk.app.pen_move((300, y), (300, y));
        desk.top.motion(&mut desk.app, 1, (900, y));
    }
    desk.top.up(&mut desk.app, 1);
    desk.top.pen_up(&mut desk.app);
    assert!(!desk.top.shutter.open() && strokes(&desk.app).len() == written + 1 && !desk.top.ink_due());
    // With the pen at the screen a finger on a button is heard at once, as before.
    desk.top.down(&mut desk.app, 1, (UNDO.0, 27));
    desk.top.up(&mut desk.app, 1);
    desk.top.shutter.near(false);
    desk.app.pen_near(false);
    desk.app.now += 1000;
    // Just after the pen has left, a finger from the top edge is still the hand.
    desk.finger(&[(700, 16), (706, 120), (706, 330)]);
    assert!(!desk.top.shutter.open());

    // Later a finger pulls the shutter. The driver is told to draw no ink by itself, at once.
    let mut desk = Desk::new(&folder);
    let written = strokes(&desk.app).len();
    assert_eq!(desk.top.ink_request(&desk.app)[4], 5);
    desk.pull();
    assert!(desk.top.ink_due() && desk.top.ink_request(&desk.app)[4] == 0 && !desk.top.ink_due());
    // The pen's tip on the page beside the shutter puts the shutter away and writes nothing,
    // however far it goes before it lifts; the driver may draw ink again only then.
    let page = desk.app.canvas.pixels.clone();
    desk.top.shutter.near(true);
    desk.app.pen_near(true);
    desk.top.shutter.pen_at((400, 1200));
    desk.app.pen_move((400, 1200), (400, 1200));
    desk.top.pen_down(&mut desk.app, false);
    for x in (420..900).step_by(20) {
        desk.app.now += 5;
        desk.app.pen_move((x, 1200), (x, 1200));
    }
    desk.show();
    assert!(!desk.top.shutter.open() && desk.top.ink_request(&desk.app)[4] == 0 && desk.screen == page);
    desk.top.pen_up(&mut desk.app);
    assert!(desk.show().is_none() && strokes(&desk.app).len() == written && desk.top.ink_due());
    assert_eq!(desk.top.ink_request(&desk.app)[4], 5);
    // Then it writes as ever.
    desk.app.pen_move((400, 1200), (400, 1200));
    desk.top.pen_down(&mut desk.app, false);
    desk.app.pen_move((600, 1210), (600, 1210));
    desk.top.pen_up(&mut desk.app);
    assert_eq!(strokes(&desk.app).len(), written + 1);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_shutter_comes_from_the_top_whichever_way_the_screen_is_turned() {
    let folder = folder("shutter-turns");
    let mut desk = Desk::new(&folder);
    // Upright, lying, and the two that are those upside down: the window's top is the top.
    for (turns, name) in [(1, "upright"), (0, "lying"), (3, ""), (2, "")] {
        let (width, height) = if turns % 2 == 1 { PAGE } else { PANEL };
        desk.app.turned(turns);
        desk.app.resize(width, height);
        desk.show();
        let page = desk.app.canvas.pixels.clone();
        assert!(desk.screen == page);
        desk.pull();
        // What only a program can say comes a moment later, and is one more change inside
        // the shutter the first time; after that it is known, and there from the start.
        let first = desk.screen.clone();
        desk.top.shutter.settle();
        let filled = desk.top.shutter.tick().then(|| desk.show()).flatten();
        assert_eq!(filled.is_some_and(|part| part.3 <= HEIGHT) && desk.screen != first, turns == 1, "{filled:?}");
        assert!(filled.is_some() || desk.screen == first);
        let below = (HEIGHT * width) as usize;
        assert!(desk.screen[below..] == page[below..] && desk.screen[..below] != page[..below]);
        if !name.is_empty() {
            desk.shot(&format!("shutter-{name}"));
        }
        // The mark at its foot puts it away.
        desk.finger(&[(width / 2, HEIGHT - 50)]);
        assert!(!desk.top.shutter.open() && desk.screen == page);
    }
    // The screen is turned while the shutter is open: it lies over the page's new shape.
    desk.pull();
    desk.app.turned(1);
    desk.app.resize(PAGE.0, PAGE.1);
    assert_eq!(desk.show(), Some((0, 0, PAGE.0, PAGE.1)));
    desk.finger(&[(700, 1500)]);
    assert!(!desk.top.shutter.open() && desk.screen == desk.app.canvas.pixels && settled(&mut desk.app));
    fs::remove_dir_all(folder).unwrap();
}
