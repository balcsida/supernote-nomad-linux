// SPDX-License-Identifier: Apache-2.0
//! The shutter on a made-up tablet: a folder of made-up files and made-up programs (`settings`,
//! `ebc-refresh`, `swaymsg`) that are the only ones it can reach, over a program that draws
//! stripes and writes down what it hears. Fingers and the pen come as a window would send them.
//!
//! For a look: `UI_SHOTS=/some/folder cargo test --release shutter`, then
//! `magick shutter-upright.ppm shutter-upright.png`.

use super::*;
use std::{
    os::unix::fs::PermissionsExt as _,
    path::Path,
    sync::atomic::{AtomicU32, Ordering},
};

/// Friday 25 December 2026, 14:32 where the made-up tablet is: an hour ahead of UTC.
const NOW: i64 = 1_798_205_520;
const HOUR: i64 = 3600;

/// `settings`: writes down what it was asked. `status` prints the tablet's file `status`, once
/// there is no file `hold`; `set` keeps a line; `wifi` puts the radio's device there or takes it away.
const SETTINGS: &str = r#"#!/bin/sh
R=${0%/*}/..
echo "settings $*" >> "$R/asked"
case "$1" in
status) while [ -e "$R/hold" ]; do /bin/sleep 0.01; done; /bin/cat "$R/status" ;;
set) echo "$2=$3" >> "$R/state/settings.txt" ;;
wifi) if [ "$2" = on ]; then /bin/mkdir "$R/sys/class/net/wlan0"; echo down > "$R/sys/class/net/wlan0/operstate"; echo wifi= > "$R/status"
      else /bin/rm -r "$R/sys/class/net/wlan0"; fi ;;
esac
"#;
const REFRESH: &str = "#!/bin/sh\necho ebc-refresh >> \"${0%/*}/../asked\"\n";
/// What sway does with `exec`: it hands the rest to the shell.
const SWAYMSG: &str = "#!/bin/sh\necho \"swaymsg $*\" >> \"${0%/*}/../asked\"\nshift 2\nexec /bin/sh -c \"$*\"\n";

static NUMBER: AtomicU32 = AtomicU32::new(0);

/// A made-up tablet: on a network called "Cafe Corner 2", at 73 %, synced twelve minutes ago.
fn made_up() -> (PathBuf, Tablet) {
    let root = std::env::temp_dir().join(format!("ui-shutter-{}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&root);
    for folder in ["bin", "state", "tmp", "sys/class/net/wlan0", "sys/class/power_supply/rk817-battery"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    for (name, script) in [("settings", SETTINGS), ("ebc-refresh", REFRESH), ("swaymsg", SWAYMSG)] {
        fs::write(root.join("bin").join(name), script).unwrap();
        fs::set_permissions(root.join("bin").join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(root.join("sys/class/net/wlan0/operstate"), "up\n").unwrap();
    fs::write(root.join("sys/class/power_supply/rk817-battery/capacity"), "73\n").unwrap();
    fs::write(root.join("sys/class/power_supply/rk817-battery/status"), "Discharging\n").unwrap();
    fs::write(root.join("status"), format!("wifi=Cafe Corner 2\nlast_ok={}\nzone={HOUR}\n", NOW - 12 * 60)).unwrap();
    let tablet = Tablet { state: root.join("state"), path: Some(root.join("bin").into()), sway: false, clock: || (NOW, HOUR), root: root.clone() };
    (root, tablet)
}

/// A program that draws stripes and writes down what it hears.
struct Stripes {
    heard: Vec<String>,
    step: i32,
}

impl App for Stripes {
    fn draw(&mut self, canvas: &mut Canvas) {
        let (width, height) = (canvas.width(), canvas.height());
        canvas.fill(Rect::new(0, 0, width, height), WHITE);
        (0..height).step_by(self.step as usize).for_each(|y| canvas.fill(Rect::new(40, y, width - 80, 6), BLACK));
    }

    fn touch(&mut self, _: &mut Canvas, at: (i32, i32)) {
        self.heard.push(format!("touch {at:?}"));
    }

    fn release(&mut self, _: &mut Canvas, from: (i32, i32), to: (i32, i32), _: Duration) {
        self.heard.push(format!("release {from:?} {to:?}"));
    }

    fn typed(&mut self, _: &mut Canvas, key: Key) {
        self.heard.push(format!("{key:?}"));
    }

    fn pen(&mut self, _: &mut Canvas, event: Pen) {
        self.heard.push(format!("{event:?}"));
    }

    fn ink(&self) -> Option<(Rect, i32)> {
        Some((Rect::new(0, 200, 1404, 1672), 5))
    }

    fn kept_changed(&mut self) {
        self.heard.push("kept".into());
    }
}

struct Desk {
    root: PathBuf,
    stage: Stage<Stripes>,
    screen: Image,
}

impl Desk {
    fn start(program: &str, width: i32, height: i32) -> Self {
        let (root, tablet) = made_up();
        let mut shutter = Shutter::new(tablet, program);
        shutter.pause = Duration::ZERO;
        let mut desk = Self { root, stage: Stage::new(Box::new(Stripes { heard: Vec::new(), step: 90 }), shutter), screen: Image::new(width, height) };
        desk.stage.with(&mut desk.screen.canvas(), |app, canvas| app.draw(canvas));
        desk
    }

    /// A finger comes down at the first place, goes through the others and leaves at the
    /// last. Returns the part of the screen that changed.
    fn finger(&mut self, path: &[(i32, i32)]) -> Option<Rect> {
        let mut canvas = self.screen.canvas();
        self.stage.down(&mut canvas, 1, path[0]);
        path[1..].iter().for_each(|at| self.stage.motion(&mut canvas, 1, *at));
        self.stage.up(&mut canvas, 1);
        canvas.damage()
    }

    /// A finger pulls the shutter down from the top edge.
    fn pull(&mut self) -> Option<Rect> {
        let middle = self.screen.size().0 / 2;
        self.finger(&[(middle, 12), (middle + 6, 120), (middle + 10, 260), (middle + 10, 400)])
    }

    /// A tap in the middle of what the shutter drew for `hit`.
    fn hit(&mut self, hit: Hit) -> Option<Rect> {
        let place = self.stage.shutter.hits.iter().find(|(_, drawn)| *drawn == hit).unwrap_or_else(|| panic!("no {hit:?} in the shutter")).0;
        self.finger(&[(place.x + place.w / 2, place.y + place.h / 2)])
    }

    /// Waits for what the shutter asked, and shows it.
    fn settle(&mut self) {
        self.stage.shutter.settle();
        self.stage.tick(&mut self.screen.canvas());
    }

    fn heard(&mut self) -> Vec<String> {
        std::mem::take(&mut self.stage.app.heard)
    }

    /// What the made-up programs wrote down, once that is `lines` lines.
    fn asked(&self, lines: usize) -> Vec<String> {
        for _ in 0..1000 {
            let text = fs::read_to_string(self.root.join("asked")).unwrap_or_default();
            if text.lines().count() >= lines {
                return text.lines().map(String::from).collect();
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the programs were not asked {lines} times");
    }

    fn shot(&mut self, name: &str) {
        let (width, height) = self.screen.size();
        // Only the four quick greys anywhere.
        assert!(self.screen.pixels().iter().all(|pixel| [0, 0x0055_5555, 0x00aa_aaaa, WHITE].contains(pixel)), "{name}");
        if let Some(folder) = std::env::var_os("UI_SHOTS") {
            fs::write(Path::new(&folder).join(format!("{name}-{}.ppm", if width > height { "lying" } else { "upright" })), self.screen.canvas().ppm()).unwrap();
        }
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn only_a_finger_from_the_top_edge_going_down_pulls_it() {
    let (root, tablet) = made_up();
    let mut shutter = Shutter::new(tablet, "home");
    // A tap at the very top is held back, and is the program's when the finger leaves: where it
    // came down and where it went.
    assert_eq!((shutter.down(1, (700, 20)), shutter.motion(1, (704, 26))), (Finger::Mine, Finger::Mine));
    assert_eq!(shutter.up(1), Finger::Late { id: 1, from: (700, 20), to: (704, 26) });
    // So are a swipe along the edge, one that goes down at a slant, and one that stops a hair short.
    for to in [(300, 40), (1100, 30), (850, 250), (700, 20 + PULL - 1)] {
        assert_eq!((shutter.down(2, (700, 20)), shutter.motion(2, to)), (Finger::Mine, Finger::Mine));
        assert_eq!(shutter.up(2), Finger::Late { id: 2, from: (700, 20), to });
        assert!(!shutter.open());
    }
    // A finger that comes down half a centimetre from the edge is not held back, however far it goes.
    assert_eq!((shutter.down(3, (700, RIM)), shutter.motion(3, (700, 900)), shutter.up(3)), (Finger::Pass, Finger::Pass, Finger::Pass));
    // Two fingers are the program's, the first one late; and a finger at the edge is nobody's
    // pull while another is on the glass.
    assert_eq!((shutter.down(4, (300, 10)), shutter.motion(4, (300, 90))), (Finger::Mine, Finger::Mine));
    assert_eq!(shutter.down(5, (900, 10)), Finger::Late { id: 4, from: (300, 10), to: (300, 90) });
    assert_eq!((shutter.motion(4, (300, 400)), shutter.motion(5, (900, 400)), shutter.up(4)), (Finger::Pass, Finger::Pass, Finger::Pass));
    assert_eq!((shutter.down(6, (600, 5)), shutter.motion(6, (600, 500)), shutter.up(6), shutter.up(5)), (Finger::Pass, Finger::Pass, Finger::Pass, Finger::Pass));
    // With the pen at the screen it is the hand that holds it, and for half a second after.
    shutter.near(true);
    assert_eq!((shutter.down(7, (700, 20)), shutter.up(7)), (Finger::Pass, Finger::Pass));
    shutter.near(false);
    assert_eq!((shutter.down(7, (700, 20)), shutter.up(7)), (Finger::Pass, Finger::Pass));
    // A hand that lay there before the pen came does not pull it either.
    shutter.left = Some(Instant::now() - Duration::from_secs(1));
    assert_eq!(shutter.down(7, (700, 20)), Finger::Mine);
    shutter.near(true);
    assert_eq!((shutter.motion(7, (700, 400)), shutter.open()), (Finger::Mine, false));
    shutter.near(false);
    shutter.left = Some(Instant::now() - Duration::from_secs(1));
    // Fingers the compositor took away are forgotten.
    shutter.cancel();
    assert_eq!(shutter.up(7), Finger::Pass);
    // Straight down from the edge, a centimetre and a half: it opens while the finger is still
    // on the glass, and that finger's leaving means nothing more.
    assert_eq!((shutter.down(8, (700, 59)), shutter.motion(8, (720, 150)), shutter.open()), (Finger::Mine, Finger::Mine, false));
    assert_eq!((shutter.motion(8, (760, 59 + PULL)), shutter.open()), (Finger::Mine, true));
    assert_eq!((shutter.motion(8, (760, 900)), shutter.up(8), shutter.open()), (Finger::Mine, Finger::Mine, true));
    shutter.settle();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn it_comes_in_one_change_and_what_was_under_it_comes_back_to_the_pixel() {
    for (width, height) in [(1404, 1872), (1872, 1404)] {
        let mut desk = Desk::start("home", width, height);
        let page = desk.screen.pixels().to_vec();
        // One change of the screen, of its top part and nothing else; the program hears nothing.
        assert_eq!(desk.pull(), Some(Rect::new(0, 0, width, HEIGHT)));
        assert!(desk.stage.shutter.open() && desk.heard().is_empty());
        let below = (HEIGHT * width) as usize;
        assert!(desk.screen.pixels()[below..] == page[below..] && desk.screen.pixels()[..below] != page[..below]);
        desk.settle();
        desk.shot("shutter");
        // A swipe up puts it away, in one change: the page is there again as it was.
        let changed = desk.finger(&[(width / 2, 700), (width / 2 + 20, 300)]).unwrap();
        assert!(!desk.stage.shutter.open() && !desk.stage.shutter.shows() && changed.y + changed.h <= HEIGHT);
        assert!(desk.screen.pixels() == page && desk.stage.under.is_none() && desk.heard().is_empty());
        // So does a tap beside it, which the program does not take for one of its own.
        desk.pull();
        desk.finger(&[(width / 2, HEIGHT + 300)]);
        assert!(!desk.stage.shutter.open() && desk.screen.pixels() == page && desk.heard().is_empty());
        // And the mark at its foot; also for a finger that came down a little higher than the
        // mark is drawn, and for one aimed just under the edge.
        for at in [(width / 2, HEIGHT - 50), (width / 2 - 300, HEIGHT - 90), (200, HEIGHT - 8)] {
            desk.pull();
            desk.finger(&[at]);
            assert!(!desk.stage.shutter.open() && desk.screen.pixels() == page, "{at:?}");
        }
        // A tap on its words, a swipe down or sideways on it: nothing.
        desk.pull();
        let open = desk.screen.pixels().to_vec();
        for path in [[(300, 60), (300, 60)], [(300, 100), (300, 480)], [(200, 300), (900, 320)]] {
            assert_eq!(desk.finger(&path), None);
        }
        assert!(desk.stage.shutter.open() && desk.screen.pixels() == open);
    }
}

#[test]
fn the_driver_draws_no_ink_under_the_open_shutter() {
    let mut desk = Desk::start("planner", 1404, 1872);
    let ink = desk.stage.app.ink();
    assert_eq!(desk.stage.ink(), ink);
    desk.pull();
    assert_eq!(desk.stage.ink(), None);
    desk.stage.typed(&mut desk.screen.canvas(), Key::Escape);
    assert_eq!(desk.stage.ink(), ink);
}

#[test]
fn a_tap_and_a_swipe_at_the_top_edge_reach_the_program_whole() {
    let mut desk = Desk::start("home", 1404, 1872);
    // Where fingers were measured to land on a bar at the top: within half a centimetre of the edge.
    desk.finger(&[(1300, 27)]);
    assert_eq!(desk.heard(), ["touch (1300, 27)", "release (1300, 27) (1300, 27)"]);
    desk.finger(&[(1100, 30), (700, 40), (300, 44)]);
    assert_eq!(desk.heard(), ["touch (1100, 30)", "release (1100, 30) (300, 44)"]);
    // Below the edge nothing is held back: the program hears of the finger when it comes down.
    let mut canvas = desk.screen.canvas();
    desk.stage.down(&mut canvas, 1, (700, 400));
    assert_eq!(desk.stage.app.heard, ["touch (700, 400)"]);
    desk.stage.motion(&mut canvas, 1, (700, 900));
    desk.stage.up(&mut canvas, 1);
    assert_eq!(desk.heard(), ["touch (700, 400)", "release (700, 400) (700, 900)"]);
    // The pull itself the program never hears of.
    desk.pull();
    assert!(desk.stage.shutter.open() && desk.heard().is_empty());
}

#[test]
fn a_key_is_the_program_s_but_for_the_open_shutter_which_esc_closes() {
    let mut desk = Desk::start("reader", 1404, 1872);
    let typed = |desk: &mut Desk, key| desk.stage.typed(&mut desk.screen.canvas(), key);
    typed(&mut desk, Key::PageDown);
    desk.pull();
    desk.heard();
    typed(&mut desk, Key::PageDown);
    assert!(desk.heard().is_empty() && desk.stage.shutter.open());
    typed(&mut desk, Key::Escape);
    assert!(desk.heard().is_empty() && !desk.stage.shutter.shows());
    typed(&mut desk, Key::Escape);
    assert_eq!(desk.heard(), ["Escape"]);
}

#[test]
fn the_pen_never_pulls_it_and_a_hovering_pen_changes_nothing() {
    let mut desk = Desk::start("home", 1404, 1872);
    let pen = |desk: &mut Desk, event: Pen| {
        let mut canvas = desk.screen.canvas();
        desk.stage.pen(&mut canvas, event);
        canvas.damage()
    };
    // The tip comes down at the very edge and writes downwards: the program's, all of it.
    desk.stage.shutter.near(true);
    pen(&mut desk, Pen::Move { x: 700.0, y: 4.0 });
    pen(&mut desk, Pen::Down { x: 700.0, y: 4.0, eraser: false });
    pen(&mut desk, Pen::Move { x: 705.0, y: 600.0 });
    pen(&mut desk, Pen::Up);
    assert!(!desk.stage.shutter.open() && desk.heard().len() == 4);
    // The hand that holds the pen slides down from the edge: not a pull, the program's to judge.
    assert_eq!(desk.pull(), None);
    assert!(!desk.stage.shutter.open() && desk.heard().len() == 2);
    desk.stage.shutter.near(false);
    desk.stage.shutter.left = None;

    desk.pull();
    desk.settle();
    let open = desk.screen.pixels().to_vec();
    // The pen comes near and hovers over the shutter and the page: not a pixel changes.
    desk.stage.shutter.near(true);
    for y in [30.0, 250.0, 500.0, 900.0] {
        assert_eq!(pen(&mut desk, Pen::Move { x: 400.0, y }), None);
    }
    assert!(desk.screen.pixels() == open && desk.stage.shutter.open());
    // Its hand on the glass does nothing to the shutter either.
    assert_eq!(desk.finger(&[(700, 1200)]), None);
    assert!(desk.stage.shutter.open());
    // The tip is a finger's tap on the open shutter: here beside it, which puts it away. The
    // program hears of neither the tip's coming down nor its lifting, so nothing is written.
    desk.heard();
    pen(&mut desk, Pen::Move { x: 700.0, y: 1200.0 });
    assert!(pen(&mut desk, Pen::Down { x: 700.0, y: 1200.0, eraser: false }).is_some());
    assert!(!desk.stage.shutter.open() && desk.stage.shutter.takes_pen());
    pen(&mut desk, Pen::Move { x: 720.0, y: 1300.0 });
    pen(&mut desk, Pen::Up);
    assert!(!desk.stage.shutter.takes_pen());
    assert!(desk.heard().iter().all(|event| event.starts_with("Move")));
}

#[test]
fn it_is_drawn_at_once_and_filled_in_when_the_program_answers() {
    let mut desk = Desk::start("home", 1404, 1872);
    fs::write(desk.root.join("hold"), "").unwrap();
    // Closed, it has read and asked nothing, and wants no time.
    assert!(desk.stage.shutter.wait().is_none() && !desk.stage.shutter.tick() && !desk.root.join("asked").exists());
    // What files say is there with the first picture: the day and time, the battery, that
    // Wi-Fi is on a network. Its name and the last sync wait for the program.
    desk.pull();
    let shutter = &desk.stage.shutter;
    assert_eq!(when::clock(shutter.facts.now), "Fri 25 Dec · 14:32");
    assert_eq!((shutter.power(), shutter.wifi(), shutter.sync()), (Some(("battery-high", "73 %".into())), ("wifi-high", String::new()), ("cloud", String::new())));
    assert_eq!(shutter.wait(), Some(Duration::from_millis(20)));
    let first = desk.screen.pixels().to_vec();
    fs::remove_file(desk.root.join("hold")).unwrap();
    desk.settle();
    let shutter = &desk.stage.shutter;
    assert_eq!((shutter.wifi(), shutter.sync()), (("wifi-high", "Cafe Corner 2".into()), ("cloud-check", "Synced 14:20".into())));
    assert!(desk.screen.pixels() != first);
    assert_eq!(desk.asked(1), ["settings status"]);
    // Nothing more is asked while it stays open and nothing was switched: it waits for the minute.
    assert_eq!(desk.stage.shutter.wait(), Some(Duration::from_secs(60)));
    assert!(!desk.stage.shutter.tick());

    // Put away, the tablet changes: at 9 %, charging, and Wi-Fi has lost its network.
    desk.hit(Hit::Close);
    fs::write(desk.root.join("sys/class/power_supply/rk817-battery/capacity"), "9\n").unwrap();
    fs::write(desk.root.join("sys/class/power_supply/rk817-battery/status"), "Charging\n").unwrap();
    fs::write(desk.root.join("sys/class/net/wlan0/operstate"), "dormant\n").unwrap();
    fs::write(desk.root.join("status"), "wifi=\nlast_ok=\n").unwrap();
    assert!(desk.stage.shutter.wait().is_none() && !desk.stage.shutter.tick());
    // The next pull shows that at once, not what was known before; the sync until it is heard.
    desk.pull();
    let shutter = &desk.stage.shutter;
    assert_eq!((shutter.power(), shutter.wifi(), shutter.sync()), (Some(("battery-charging", "9 % · Charging".into())), ("wifi-high", "Not connected".into()), ("cloud-check", "Synced 14:20".into())));
    desk.settle();
    assert_eq!((desk.stage.shutter.wifi(), desk.stage.shutter.sync()), (("wifi-high", "Not connected".into()), ("cloud", "Not synced".into())));
    assert_eq!(desk.asked(2).len(), 2);
    desk.shot("shutter-charging");
    // A tablet without the power chip's driver shows no battery; an older `settings` that
    // knows no `status` leaves what files say.
    desk.hit(Hit::Close);
    fs::remove_dir_all(desk.root.join("sys/class/power_supply")).unwrap();
    fs::write(desk.root.join("bin/settings"), "#!/bin/sh\nexit 2\n").unwrap();
    desk.pull();
    desk.settle();
    assert_eq!((desk.stage.shutter.power(), desk.stage.shutter.wifi()), (None, ("wifi-high", "Not connected".into())));
}

#[test]
fn the_minute_ticks_while_it_is_open_in_the_kept_time_zone() {
    let mut desk = Desk::start("home", 1872, 1404);
    // The settings keep a zone two hours ahead; this program was started in one an hour ahead.
    fs::write(desk.root.join("status"), format!("wifi=Cafe Corner 2\nlast_ok={}\nzone={}\n", NOW - 12 * 60, 2 * HOUR)).unwrap();
    desk.pull();
    assert_eq!(when::clock(desk.stage.shutter.facts.now), "Fri 25 Dec · 14:32");
    desk.settle();
    assert_eq!((when::clock(desk.stage.shutter.facts.now), desk.stage.shutter.sync().1.as_str()), ("Fri 25 Dec · 15:32".into(), "Synced 15:20"));
    // Half a minute on: half a minute to wait, nothing to draw.
    let shown = desk.screen.pixels().to_vec();
    desk.stage.shutter.tablet.clock = || (NOW + 30, HOUR);
    desk.stage.tick(&mut desk.screen.canvas());
    assert!(desk.stage.shutter.wait() == Some(Duration::from_secs(30)) && desk.screen.pixels() == shown);
    // The minute is over: the time is another, in the same line of the shutter and nowhere else.
    desk.stage.shutter.tablet.clock = || (NOW + 60, HOUR);
    let mut canvas = desk.screen.canvas();
    desk.stage.tick(&mut canvas);
    let changed = canvas.damage().unwrap();
    assert!(changed.y + changed.h < TOP && changed.x + changed.w < 400, "{changed:?}");
    assert_eq!(when::clock(desk.stage.shutter.facts.now), "Fri 25 Dec · 15:33");
    // The next opening knows the zone from the start.
    desk.hit(Hit::Close);
    desk.pull();
    assert_eq!(when::clock(desk.stage.shutter.facts.now), "Fri 25 Dec · 15:33");
    desk.settle();
}

#[test]
fn wifi_is_switched_from_it() {
    let mut desk = Desk::start("settings", 1404, 1872);
    desk.pull();
    desk.settle();
    // Off: kept first, so that the program in front reads its settings again, then switched.
    desk.hit(Hit::Wifi);
    assert_eq!(desk.stage.shutter.wifi(), ("wifi-slash", "Turning off…".into()));
    assert_eq!(desk.heard(), ["kept"]);
    // A second tap while it is being switched does nothing.
    desk.hit(Hit::Wifi);
    assert!(desk.heard().is_empty());
    desk.settle();
    assert_eq!(desk.stage.shutter.wifi(), ("wifi-slash", "Off".into()));
    // Done: the program looks again at what Wi-Fi is now.
    assert_eq!(desk.heard(), ["kept"]);
    assert_eq!(desk.asked(4)[1..], ["settings set wifi off", "settings wifi off", "settings status"]);
    assert_eq!(fs::read_to_string(desk.root.join("state/settings.txt")).unwrap(), "wifi=off\n");
    desk.shot("shutter-wifi-off");
    // On again: it says so until the radio is there, and then looks a few more times for the network.
    desk.hit(Hit::Wifi);
    assert_eq!(desk.stage.shutter.wifi(), ("wifi-high", "Turning on…".into()));
    desk.settle();
    assert_eq!(desk.stage.shutter.wifi(), ("wifi-high", "Not connected".into()));
    assert!(desk.stage.shutter.looks == 3 && desk.stage.shutter.wait().unwrap() <= Duration::from_secs(4));
    fs::write(desk.root.join("status"), "wifi=Cafe Corner 2\n").unwrap();
    desk.stage.shutter.asked = Instant::now() - Duration::from_secs(5);
    desk.stage.tick(&mut desk.screen.canvas());
    desk.settle();
    assert_eq!((desk.stage.shutter.wifi(), desk.stage.shutter.looks), (("wifi-high", "Cafe Corner 2".into()), 2));
    assert!(fs::read_to_string(desk.root.join("state/settings.txt")).unwrap().ends_with("wifi=on\n"));
}

#[test]
fn what_it_offers_to_switch() {
    // Without the program that reads the turn sensor: Wi-Fi, the refresh, the way to Settings.
    let mut desk = Desk::start("notes", 1404, 1872);
    desk.pull();
    let offered = |desk: &Desk| desk.stage.shutter.hits.iter().map(|(_, hit)| *hit).collect::<Vec<_>>();
    assert_eq!(offered(&desk), [Hit::Close, Hit::Wifi, Hit::Refresh, Hit::Settings]);
    // Each at least a centimetre wide and high, and reaching higher than it is drawn.
    assert!(desk.stage.shutter.hits[1..].iter().all(|(place, _)| place.w >= 2 * 118 && place.h >= CELL + HIGH));
    desk.hit(Hit::Close);
    // With it: turning with the tablet, off until chosen.
    fs::write(desk.root.join("tmp/autorotate"), "").unwrap();
    desk.pull();
    desk.settle();
    assert_eq!((offered(&desk), desk.stage.shutter.facts.turning), (vec![Hit::Close, Hit::Wifi, Hit::Turn, Hit::Refresh, Hit::Settings], Some(false)));
    desk.heard();
    let changed = desk.hit(Hit::Turn).unwrap();
    assert!(changed.y > TOP + LINE && changed.y + changed.h < TOP + LINE + CELL + 8 && changed.w < 120, "{changed:?}");
    assert_eq!((desk.stage.shutter.facts.turning, desk.heard()), (Some(true), vec!["kept".to_string()]));
    assert_eq!(fs::read_to_string(desk.root.join("state/settings.txt")).unwrap(), "auto_rotate=on\n");
    desk.shot("shutter-rotate");
    desk.hit(Hit::Turn);
    assert_eq!(desk.stage.shutter.facts.turning, Some(false));
    // A finger lands higher than it aims: 40 pixels over a cell is still that cell.
    let cell = desk.stage.shutter.hits[2].0;
    desk.finger(&[(cell.x + cell.w / 2, cell.y + 10)]);
    assert_eq!(desk.stage.shutter.facts.turning, Some(true));

    // The refresh puts the shutter away first, so that the page under it is what is drawn anew.
    let before = desk.asked(1).len();
    desk.hit(Hit::Refresh);
    assert!(!desk.stage.shutter.open() && !desk.stage.shutter.shows());
    assert_eq!(desk.asked(before + 1).last().unwrap(), "ebc-refresh");
    // The way to Settings: started, and the shutter is gone when one comes back.
    desk.pull();
    desk.hit(Hit::Settings);
    assert!(!desk.stage.shutter.open());
    assert!(desk.asked(before + 3).contains(&"settings ".to_string()));
    // Under sway it is the compositor that starts it.
    desk.stage.shutter.tablet.sway = true;
    desk.pull();
    desk.hit(Hit::Settings);
    assert!(desk.asked(before + 6).contains(&"swaymsg exec -- settings".to_string()));

    // Settings is not offered the way to itself.
    let mut desk = Desk::start("settings", 1872, 1404);
    desk.pull();
    assert_eq!(offered(&desk), [Hit::Close, Hit::Wifi, Hit::Refresh]);
    desk.settle();
}

#[test]
fn the_program_draws_beside_it_and_the_screen_may_turn_under_it() {
    let mut desk = Desk::start("home", 1404, 1872);
    desk.pull();
    desk.settle();
    let open = desk.screen.pixels().to_vec();
    // The program has something new to show while the shutter is open: it shows below the
    // shutter, and the shutter stays as it is.
    desk.stage.app.step = 50;
    let mut canvas = desk.screen.canvas();
    desk.stage.with(&mut canvas, |app, canvas| app.draw(canvas));
    let changed = canvas.damage().unwrap();
    let below = (HEIGHT * 1404) as usize;
    assert!(changed.y >= HEIGHT && desk.screen.pixels()[..below] == open[..below] && desk.screen.pixels()[below..] != open[below..]);
    // Put away, the whole of the new page is there.
    desk.hit(Hit::Close);
    let mut page = Image::new(1404, 1872);
    desk.stage.app.draw(&mut page.canvas());
    assert!(desk.screen.pixels() == page.pixels());

    // The screen is turned while the shutter is open: the window has a new picture, the
    // program draws all of it, and the shutter lies over that, as wide as the screen is now.
    desk.pull();
    desk.screen = Image::new(1872, 1404);
    desk.stage.with(&mut desk.screen.canvas(), |app, canvas| app.draw(canvas));
    assert!(desk.stage.shutter.open() && desk.stage.shutter.hits[0].0.w == 1872);
    desk.settle();
    desk.shot("shutter-turned");
    desk.hit(Hit::Close);
    let mut page = Image::new(1872, 1404);
    desk.stage.app.draw(&mut page.canvas());
    assert!(desk.screen.pixels() == page.pixels());
}
