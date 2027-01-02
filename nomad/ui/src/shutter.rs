// SPDX-License-Identifier: Apache-2.0
//! The shutter: a panel a finger pulls down from the top edge of the screen, in every program.
//! It shows the day and time, the battery, Wi-Fi and the last sync, and holds one row of things
//! to switch: Wi-Fi, turning with the tablet, a refresh of the screen, the way to Settings.
//!
//! It is drawn by the program in front itself, into its own window ([`Stage`] does that for
//! every [`App`]; the notes program, which has a window of its own, uses [`Shutter`] directly):
//! it comes in one change of the screen and goes in one, and what was under it comes back to the
//! pixel, because the program's own picture is kept while it lies over it.
//!
//! - Only a finger pulls it: one that comes down within [`RIM`] of the top edge and goes
//!   [`PULL`] down, nearly straight. Until that is known the program is not told of the finger;
//!   if it was a tap or another swipe after all, the program hears of it late and whole
//!   ([`Finger::Late`]). The pen never pulls it, and no finger does while the pen is at the
//!   screen: that is the hand that holds the pen.
//! - It closes by a swipe up, a tap beside it, the mark at its foot, or Esc on a real keyboard.
//! - What files say (the clock, the battery, whether Wi-Fi is on) is read when it opens and
//!   drawn at once; what only a program can say is asked of `settings status` on a thread and
//!   drawn when it is heard, if it differs. While it is open the minute ticks; closed, it reads
//!   and asks nothing.
//!
//! Files and programs it uses:
//!
//! ```text
//! $NOMAD_ROOT/sys/class/power_supply/rk817-battery/capacity, status
//! $NOMAD_ROOT/sys/class/net/wlan0, …/operstate    Wi-Fi is on, and has joined a network
//! $NOMAD_ROOT/tmp/autorotate                      the turn sensor is read (see `autorotate`)
//! $NOMAD_STATE/settings.txt                       `auto_rotate=on`
//! settings status                 `wifi=NAME`, `last_ok=SECONDS`, `zone=SECONDS` (see `settings`)
//! settings set NAME VALUE         keeps a setting
//! settings wifi on|off            switches Wi-Fi, and waits until it is done
//! ebc-refresh                     the whole panel drawn anew
//! settings                        started with `swaymsg exec -- settings` if SWAYSOCK is set
//! ```

use crate::{
    kit::{self, MARGIN, RADIUS, RULE},
    strips, when, Align, App, Canvas, Image, Key, Pen, Rect, Swipe, BLACK, BODY, SMALL, TITLE, WHITE,
};
use std::{
    ffi::OsString,
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{channel, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

/// A finger that comes down this near the top edge may be pulling the shutter: half a
/// centimetre at the panel's 300 dots an inch.
pub const RIM: i32 = 60;
/// It has pulled it when it has gone this far down and less than half as far sideways: a
/// centimetre and a half, as far as any swipe ([`crate::swipe`]).
pub const PULL: i32 = 180;
/// How high the shutter is, on the upright screen and on the lying one.
pub const HEIGHT: i32 = 528;
/// Fingers come down higher than they aim (measured on the Nomad: about 40 pixels): what
/// answers a finger in the shutter reaches that much higher than it is drawn.
const HIGH: i32 = 40;
/// The heights of its parts: the day and time, the line of Wi-Fi and sync, the row to switch.
const TOP: i32 = 116;
const LINE: i32 = 76;
const CELL: i32 = 220;
const GAP: i32 = 24;

/// Where the tablet's files and programs are; tests make one up.
#[derive(Clone)]
pub struct Tablet {
    /// Put before `/sys/…` and `/tmp/…`.
    pub root: PathBuf,
    /// The folder of the kept settings.
    pub state: PathBuf,
    /// Where programs are looked for, if not where this program's own PATH says.
    pub path: Option<OsString>,
    /// Programs are started through sway.
    pub sway: bool,
    /// Seconds since 1970 now, and how far the zone this program was started in is ahead of UTC.
    pub clock: fn() -> (i64, i64),
}

impl Tablet {
    pub fn real() -> Self {
        let folder = |name: &str, default: &str| std::env::var_os(name).map_or(default.into(), PathBuf::from);
        Self {
            root: folder("NOMAD_ROOT", "/"),
            state: folder("NOMAD_STATE", "/cache/mainline/settings"),
            path: None,
            sway: std::env::var_os("SWAYSOCK").is_some(),
            clock: || {
                let now = when::now();
                (now, when::offset(now))
            },
        }
    }

    fn file(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command.stdin(Stdio::null());
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        command
    }

    /// Runs `settings` with these words and waits for it; what it said, if it went well.
    fn settings(&self, words: &[&str]) -> Option<String> {
        let output = self.command("settings").args(words).stderr(Stdio::null()).output().inspect_err(|e| eprintln!("shutter: settings: {e}")).ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

/// The battery's level in percent and whether it is charging, as the power chip's driver says;
/// nothing without the driver.
fn battery(tablet: &Tablet) -> Option<(u64, bool)> {
    let read = |file: &str| fs::read_to_string(tablet.file("sys/class/power_supply/rk817-battery").join(file)).ok();
    let level = read("capacity")?.trim().parse::<u64>().ok()?.min(100);
    Some((level, read("status").is_some_and(|status| status.trim() == "Charging")))
}

/// The picture of a battery at this level: a bar for each quarter it holds.
pub fn battery_icon(level: u64, charging: bool) -> &'static str {
    match level {
        _ if charging => "battery-charging",
        88.. => "battery-full",
        63.. => "battery-high",
        38.. => "battery-medium",
        13.. => "battery-low",
        _ => "battery-empty",
    }
}

/// What the shutter shows, as last read or heard.
#[derive(Clone, Debug, Default, PartialEq)]
struct Facts {
    /// Local seconds, at the start of the minute.
    now: i64,
    battery: Option<(u64, bool)>,
    /// Wi-Fi's device is there (it is on), and it has joined a network.
    radio: bool,
    joined: bool,
    /// Whether the screen turns with the tablet; nothing where the sensor is not read.
    turning: Option<bool>,
    /// Heard: the network Wi-Fi has joined ("" for none), and when the last sync went well in
    /// seconds since 1970 (0 for never). `None` is what nobody has answered yet.
    network: Option<String>,
    synced: Option<i64>,
    /// Wi-Fi is being switched: on, or off.
    switching: Option<bool>,
}

/// What a helper thread answers.
enum Heard {
    /// What `settings status` said.
    Status(String),
    /// Wi-Fi has been switched, or could not be.
    Switched,
}

/// What a tap on a place of the shutter does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Close,
    Wifi,
    Turn,
    Refresh,
    Settings,
}

/// What became of a finger's coming down, moving or leaving: see [`Shutter::down`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Finger {
    /// Not the shutter's: the program hears of it as ever.
    Pass,
    /// The shutter's, or not decided yet: the program does not hear of it.
    Mine,
    /// The program's after all. It was not told when finger `id` came down at `from`: tell it
    /// that first, that the finger is at `to` now, and then of this.
    Late { id: i32, from: (i32, i32), to: (i32, i32) },
}

pub struct Shutter {
    tablet: Tablet,
    /// The name of the program in front: Settings is not offered the way to itself.
    program: String,
    open: bool,
    /// The window's picture has the shutter on it.
    covers: bool,
    /// What it shows is not what was last laid on the window's picture.
    changed: bool,
    /// A kept setting was changed from here, and the program has not been told.
    switched: bool,
    facts: Facts,
    /// How far the kept time zone is ahead of UTC, once heard.
    zone: Option<i64>,
    hits: Vec<(Rect, Hit)>,
    /// The finger that may be pulling it: which, where it came down, where it is.
    held: Option<(i32, (i32, i32), (i32, i32))>,
    /// The fingers on the glass that the program knows of.
    theirs: Vec<i32>,
    /// The fingers that are the shutter's: the one that pulled it (nowhere, it has done its
    /// work), and those that came down on it, with where and where they are now.
    mine: Vec<(i32, Option<((i32, i32), (i32, i32))>)>,
    /// The pen is at the screen, when it last left, where it is, and its tip is down on the shutter.
    near: bool,
    left: Option<Instant>,
    pen: (i32, i32),
    tip: bool,
    heard: (Sender<Heard>, Receiver<Heard>),
    /// Answers that are out, when `settings status` was last asked, and how often it is still
    /// to be asked again: Wi-Fi takes a while to join after it was switched on.
    out: usize,
    asked: Instant,
    looks: u8,
    /// How long after the shutter went the refresh of the screen is asked for.
    pub pause: Duration,
}

impl Shutter {
    pub fn new(tablet: Tablet, program: &str) -> Self {
        Self {
            tablet,
            program: program.into(),
            open: false,
            covers: false,
            changed: false,
            switched: false,
            facts: Facts::default(),
            zone: None,
            hits: Vec::new(),
            held: None,
            theirs: Vec::new(),
            mine: Vec::new(),
            near: false,
            left: None,
            pen: (0, 0),
            tip: false,
            heard: channel(),
            out: 0,
            asked: Instant::now(),
            looks: 0,
            pause: Duration::from_millis(150),
        }
    }

    pub fn open(&self) -> bool {
        self.open
    }

    /// The window's picture has the shutter on it, or is about to: whoever owns the window
    /// keeps the program's own picture apart and calls [`Shutter::lay`].
    pub fn shows(&self) -> bool {
        self.open || self.covers
    }

    /// The pen is the shutter's: it is open, or the tip that touched it is still down. The
    /// screen driver must not draw ink by itself meanwhile.
    pub fn takes_pen(&self) -> bool {
        self.open || self.tip
    }

    /// A kept setting was changed from here since this was last asked: a program that holds
    /// the settings reads them again ([`App::kept_changed`]).
    pub fn take_switched(&mut self) -> bool {
        std::mem::take(&mut self.switched)
    }

    /// Reads what files say: the clock, the battery, Wi-Fi's device, the turn sensor's switch.
    fn look(&mut self) {
        let (now, guess) = (self.tablet.clock)();
        let read = |path: &str| fs::read_to_string(self.tablet.file(path)).unwrap_or_default();
        self.facts.now = (now + self.zone.unwrap_or(guess)).div_euclid(60) * 60;
        self.facts.battery = battery(&self.tablet);
        self.facts.radio = self.tablet.file("sys/class/net/wlan0").exists();
        self.facts.joined = read("sys/class/net/wlan0/operstate").trim() == "up";
        // Only with the program that reads the tablet's sensor running (it leaves this file), as in Settings.
        let kept = fs::read_to_string(self.tablet.state.join("settings.txt")).unwrap_or_default();
        self.facts.turning = self.tablet.file("tmp/autorotate").exists().then(|| strips::kept(&kept, "auto_rotate") == Some("on"));
    }

    /// Asks `settings status` what only programs can say, on a thread of its own.
    fn ask(&mut self) {
        (self.out, self.asked) = (self.out + 1, Instant::now());
        let (tablet, heard) = (self.tablet.clone(), self.heard.0.clone());
        thread::spawn(move || _ = heard.send(Heard::Status(tablet.settings(&["status"]).unwrap_or_default())));
    }

    /// Takes the answers that have come in; `true` if there were any.
    fn hear(&mut self) -> bool {
        let mut any = false;
        while let Ok(heard) = self.heard.1.try_recv() {
            (self.out, any) = (self.out - 1, true);
            match heard {
                // A line that is not there (an older `settings`) leaves what was known.
                Heard::Status(said) => {
                    self.facts.network = strips::kept(&said, "wifi").map(String::from).or(self.facts.network.take());
                    self.facts.synced = strips::kept(&said, "last_ok").map(|last| last.parse().unwrap_or(0)).or(self.facts.synced);
                    self.zone = strips::kept(&said, "zone").and_then(|ahead| ahead.parse().ok()).or(self.zone);
                }
                // The program under the shutter looks again too: Settings' Wi-Fi page is another now.
                Heard::Switched => {
                    (self.facts.switching, self.looks, self.switched) = (None, 3, true);
                    self.ask();
                }
            }
        }
        any
    }

    /// Waits for every answer that is out, as time does on the tablet: for tests, here and in
    /// the programs.
    pub fn settle(&mut self) {
        while self.out > 0 {
            thread::sleep(Duration::from_millis(1));
            if self.hear() {
                self.look();
                self.changed = true;
            }
        }
    }

    fn pull(&mut self) {
        (self.open, self.covers, self.changed) = (true, true, true);
        self.hear();
        self.look();
        // A network heard of earlier is shown at once only while Wi-Fi still says it has one.
        if !self.facts.joined {
            self.facts.network = None;
        }
        self.ask();
    }

    fn close(&mut self) {
        (self.open, self.changed) = (false, true);
    }

    /// A key of a real keyboard; `true` if it is not the program's to hear: Esc closes the open
    /// shutter, and nothing is typed unseen under it.
    pub fn key(&mut self, key: Key) -> bool {
        let mine = self.open;
        if mine && key == Key::Escape {
            self.close();
        }
        mine
    }

    /// How long the window may sleep before [`Shutter::tick`] is due; for ever while it is closed.
    pub fn wait(&self) -> Option<Duration> {
        if !self.open {
            return None;
        }
        // shortcut: looks for an answer that is out every 20 ms (every 300 while Wi-Fi is being
        // switched, which takes seconds), because a window's loop cannot be woken from a
        // thread; wake it when it can be, as Settings would.
        if self.out > 0 {
            return Some(Duration::from_millis(if self.facts.switching.is_some() { 300 } else { 20 }));
        }
        let minute = Duration::from_secs(60 - (self.tablet.clock)().0.rem_euclid(60) as u64);
        Some(if self.looks > 0 { minute.min(Duration::from_secs(4).saturating_sub(self.asked.elapsed())) } else { minute })
    }

    /// Time has passed: takes in what was heard and reads the clock. `true` if the shutter now
    /// shows something else than was last laid on the window's picture.
    pub fn tick(&mut self) -> bool {
        if !self.open {
            return false;
        }
        let before = self.facts.clone();
        let heard = self.hear();
        let (now, guess) = (self.tablet.clock)();
        if heard || (now + self.zone.unwrap_or(guess)).div_euclid(60) * 60 != self.facts.now {
            self.look();
        }
        if self.looks > 0 && self.out == 0 && self.asked.elapsed() >= Duration::from_secs(4) {
            self.looks -= 1;
            self.ask();
        }
        self.changed |= self.facts != before;
        self.changed
    }

    /// The icon and the words for the battery: "73 %", "73 % · Charging"; nothing without one.
    fn power(&self) -> Option<(&'static str, String)> {
        let (level, charging) = self.facts.battery?;
        Some((battery_icon(level, charging), format!("{level} %{}", if charging { " · Charging" } else { "" })))
    }

    /// The icon and the words for Wi-Fi: the network's name, or how it stands.
    fn wifi(&self) -> (&'static str, String) {
        let facts = &self.facts;
        let words = match (facts.switching, facts.radio, facts.network.as_deref()) {
            (Some(true), ..) => "Turning on…",
            (Some(false), ..) => "Turning off…",
            (None, false, _) => "Off",
            (None, true, Some(name)) if !name.is_empty() => name,
            // On a network whose name nobody has said yet.
            (None, true, None) if facts.joined => "",
            (None, true, _) => "Not connected",
        };
        (if facts.switching.unwrap_or(facts.radio) { "wifi-high" } else { "wifi-slash" }, words.into())
    }

    /// The icon and the words for the last sync: "Synced 14:20", as short as it can be said now.
    fn sync(&self) -> (&'static str, String) {
        match self.facts.synced {
            None => ("cloud", String::new()),
            Some(then) if then > 0 => ("cloud-check", format!("Synced {}", when::short(then + self.zone.unwrap_or((self.tablet.clock)().1), self.facts.now))),
            Some(_) => ("cloud", "Not synced".into()),
        }
    }

    /// Draws the shutter over the top of `canvas` and notes where a tap means what.
    fn draw(&mut self, canvas: &mut Canvas) {
        let (width, facts) = (canvas.width(), &self.facts);
        canvas.fill(Rect::new(0, 0, width, HEIGHT), WHITE);
        canvas.fill(Rect::new(0, HEIGHT - kit::EDGE, width, kit::EDGE), BLACK);
        // The time, large; the day beside it, where the widest time ends; the battery at the right.
        let clock = when::clock(facts.now);
        let (day, time) = clock.split_once(" · ").unwrap_or(("", &clock));
        let widest = (0..10).map(|digit| TITLE.width(&format!("{digit}{digit}:{digit}{digit}"))).max().unwrap_or(0);
        canvas.label(Rect::new(MARGIN, 0, widest, TOP), time, TITLE, BLACK, Align::Left);
        canvas.label(Rect::new(MARGIN + widest + 36, 0, 360, TOP), day, BODY, BLACK, Align::Left);
        if let Some((icon, words)) = self.power() {
            let x = width - MARGIN - SMALL.width(&words);
            canvas.label(Rect::new(x, 0, width - MARGIN - x, TOP), &words, SMALL, BLACK, Align::Left);
            canvas.icon(Rect::new(x - 16 - 48, 0, 48, TOP), icon, 48, BLACK);
        }
        canvas.fill(Rect::new(MARGIN, TOP - RULE, width - 2 * MARGIN, RULE), BLACK);
        let half = (width - 2 * MARGIN) / 2;
        for (n, (icon, words)) in [self.wifi(), self.sync()].into_iter().enumerate() {
            let x = MARGIN + n as i32 * half;
            canvas.icon(Rect::new(x, TOP, 44, LINE), icon, 44, BLACK);
            canvas.label(Rect::new(x + 44 + 20, TOP, half - 44 - 20 - 32, LINE), &words, SMALL, BLACK, Align::Left);
        }

        // One row of things to switch, sharing the width; a switch where something is on or off.
        let mut cells = vec![("wifi-high", "Wi-Fi", Some(facts.switching.unwrap_or(facts.radio)), Hit::Wifi)];
        cells.extend(facts.turning.map(|on| ("device-rotate", "Auto-rotate", Some(on), Hit::Turn)));
        cells.push(("arrows-clockwise", "Refresh", None, Hit::Refresh));
        cells.extend((self.program != "settings").then_some(("gear", "Settings", None, Hit::Settings)));
        let (count, y) = (cells.len() as i32, TOP + LINE + 8);
        let each = (width - 2 * MARGIN - (count - 1) * GAP) / count;
        // The mark that puts it away, and under the row everything down to the edge with it.
        let foot = Rect::new(0, y + CELL, width, HEIGHT - y - CELL);
        canvas.icon(Rect::new(0, foot.y, width, foot.h - kit::EDGE), "caret-up", 48, BLACK);
        self.hits = vec![(foot, Hit::Close)];
        for (n, (icon, label, switch, hit)) in cells.into_iter().enumerate() {
            let cell = Rect::new(MARGIN + n as i32 * (each + GAP), y, each, CELL);
            canvas.ring(cell, RADIUS, kit::EDGE - 1, BLACK);
            let down = if switch.is_some() { 0 } else { 34 };
            canvas.icon(Rect::new(cell.x, cell.y + 20 + down, cell.w, 56), icon, 56, BLACK);
            canvas.label(Rect::new(cell.x + 12, cell.y + 84 + down, cell.w - 24, 48), label, SMALL, BLACK, Align::Centre);
            if let Some(on) = switch {
                kit::switch(canvas, Rect::new(cell.x + (cell.w - 108) / 2, cell.y + 142, 108, 60), on, BLACK, WHITE);
            }
            self.hits.push((Rect::new(cell.x - GAP / 2, cell.y - HIGH, cell.w + GAP, cell.h + HIGH), hit));
        }
    }

    /// Brings the window's picture `canvas` up to date from the program's own picture `under`:
    /// with the shutter over its top while it is open, without it once it has closed. Nothing
    /// is done unless the program drew (`drew`) or the shutter shows something new; `canvas`
    /// then counts as drawn on only where a pixel differs.
    pub fn lay(&mut self, canvas: &mut Canvas, under: &[u32], drew: bool) {
        if !(drew || std::mem::take(&mut self.changed)) {
            return;
        }
        self.changed = false;
        if self.open {
            let mut frame = Image { pixels: under.to_vec(), width: canvas.width(), height: canvas.height() };
            self.draw(&mut frame.canvas());
            canvas.update(frame.pixels());
        } else {
            canvas.update(under);
        }
        self.covers = self.open;
    }

    /// The pen is at the screen, with the hand that holds it, or a moment ago it was.
    fn hand(&self) -> bool {
        self.near || self.left.is_some_and(|left| left.elapsed() < Duration::from_millis(500))
    }

    /// A finger came down. [`Finger::Mine`] while the shutter is open, and for a lone finger
    /// at the top edge, which may be pulling it: [`Shutter::motion`] and [`Shutter::up`] say
    /// what became of it.
    pub fn down(&mut self, id: i32, at: (i32, i32)) -> Finger {
        if self.open {
            self.mine.push((id, Some((at, at))));
            return Finger::Mine;
        }
        // A second finger: whatever the two do, it is the program's.
        if let Some((held, from, to)) = self.held.take() {
            self.theirs.extend([held, id]);
            return Finger::Late { id: held, from, to };
        }
        if self.theirs.is_empty() && at.1 < RIM && !self.hand() {
            self.held = Some((id, at, at));
            return Finger::Mine;
        }
        self.theirs.push(id);
        Finger::Pass
    }

    /// A finger moved. The one that may be pulling the shutter opens it here, when it has gone
    /// far enough down.
    pub fn motion(&mut self, id: i32, at: (i32, i32)) -> Finger {
        if let Some((_, from, to)) = self.held.as_mut().filter(|held| held.0 == id) {
            *to = at;
            let (dx, dy) = (at.0 - from.0, at.1 - from.1);
            if dy >= PULL && dx.abs() * 2 <= dy && !self.hand() {
                self.held = None;
                self.mine.push((id, None));
                self.pull();
            }
            return Finger::Mine;
        }
        match self.mine.iter_mut().find(|finger| finger.0 == id) {
            Some((_, path)) => {
                if let Some((_, to)) = path {
                    *to = at;
                }
                Finger::Mine
            }
            None => Finger::Pass,
        }
    }

    /// A finger left the glass. On the open shutter that is a tap, or the swipe up that closes
    /// it; a finger from the top edge that did not pull it is the program's, late.
    pub fn up(&mut self, id: i32) -> Finger {
        if let Some((_, from, to)) = self.held.take_if(|held| held.0 == id) {
            return Finger::Late { id, from, to };
        }
        if let Some(place) = self.mine.iter().position(|finger| finger.0 == id) {
            // With the pen at the screen it is the hand that holds it.
            if let (Some((from, to)), true, false) = (self.mine.remove(place).1, self.open, self.hand()) {
                match crate::swipe(from, to) {
                    Some(Swipe::Up) => self.close(),
                    Some(_) => {}
                    None => self.tap(from),
                }
            }
            return Finger::Mine;
        }
        self.theirs.retain(|finger| *finger != id);
        Finger::Pass
    }

    /// The compositor took the fingers away.
    pub fn cancel(&mut self) {
        (self.held, self.theirs, self.mine) = (None, Vec::new(), Vec::new());
    }

    /// The pen has come to the screen, or has left it.
    pub fn near(&mut self, near: bool) {
        self.near = near;
        self.left = (!near).then(Instant::now);
    }

    /// The pen is at this place of the window.
    pub fn pen_at(&mut self, at: (i32, i32)) {
        self.pen = at;
    }

    /// The pen's tip came down: on the open shutter it is a finger's tap, and `true` says that
    /// the program must not hear of it. The tip never pulls the shutter.
    pub fn pen_down(&mut self) -> bool {
        self.tip = self.open;
        if self.open {
            self.tap(self.pen);
        }
        self.tip
    }

    /// The tip was lifted; `true` if it was the one that touched the shutter.
    pub fn pen_up(&mut self) -> bool {
        std::mem::take(&mut self.tip)
    }

    /// A tap on the open shutter, or beside it.
    fn tap(&mut self, at: (i32, i32)) {
        let hit = if at.1 >= HEIGHT { Some(Hit::Close) } else { self.hits.iter().rev().find(|(place, _)| place.contains(at)).map(|(_, hit)| *hit) };
        match hit {
            None => {}
            Some(Hit::Close) => self.close(),
            // One switching at a time.
            Some(Hit::Wifi) if self.facts.switching.is_some() => {}
            Some(Hit::Wifi) => {
                let on = !self.facts.radio;
                let word = if on { "on" } else { "off" };
                // Kept first, and waited for: a program that holds the settings reads them again
                // before it can write an old one back.
                self.tablet.settings(&["set", "wifi", word]);
                (self.facts.switching, self.switched, self.changed, self.out) = (Some(on), true, true, self.out + 1);
                let (tablet, heard) = (self.tablet.clone(), self.heard.0.clone());
                thread::spawn(move || {
                    tablet.settings(&["wifi", word]);
                    let _ = heard.send(Heard::Switched);
                });
            }
            Some(Hit::Turn) => {
                let on = self.facts.turning != Some(true);
                self.tablet.settings(&["set", "auto_rotate", if on { "on" } else { "off" }]);
                self.look();
                (self.switched, self.changed) = (true, true);
            }
            // The page under the shutter is what is to be clean: it goes first.
            Some(Hit::Refresh) => {
                self.close();
                let (tablet, pause) = (self.tablet.clone(), self.pause);
                // shortcut: asked for by the clock, 150 ms after the shutter went, which is to
                // be long enough for the picture without it to reach the panel; ask the screen
                // driver when it has that picture, once it can say.
                thread::spawn(move || {
                    thread::sleep(pause);
                    if let Err(e) = tablet.command("ebc-refresh").status() {
                        eprintln!("shutter: ebc-refresh: {e}");
                    }
                });
            }
            Some(Hit::Settings) => {
                self.close();
                // By way of the compositor where there is one, so that it is not this program's child.
                let started = match self.tablet.sway {
                    true => self.tablet.command("swaymsg").args(["exec", "--", "settings"]).stdout(Stdio::null()).status().map(drop),
                    false => self.tablet.command("settings").spawn().map(|mut child| drop(thread::spawn(move || child.wait()))),
                };
                if let Err(e) = started {
                    eprintln!("shutter: settings: {e}");
                }
            }
        }
    }
}

/// A program with the shutter over it: what a window does with fingers, the pen, drawing and
/// time, apart from the window so that it can be tried without a compositor. `canvas` is the
/// window's picture every time.
pub struct Stage<A: App + ?Sized> {
    pub shutter: Shutter,
    /// The program's own picture, while the shutter lies over the window's.
    under: Option<Image>,
    /// The finger on the glass: which one, where and when it came down, where it is now.
    finger: Option<(i32, (i32, i32), Instant, (i32, i32))>,
    pub app: Box<A>,
}

impl<A: App + ?Sized> Stage<A> {
    pub fn new(app: Box<A>, shutter: Shutter) -> Self {
        Self { shutter, under: None, finger: None, app }
    }

    /// Lets the program draw: on the window's picture, or, while the shutter lies over that,
    /// on a picture of its own, which is then shown around the shutter. That picture starts as
    /// what the window showed when the shutter came down; all white, for the program to draw
    /// everything, if the screen was turned since.
    pub fn with(&mut self, canvas: &mut Canvas, call: impl FnOnce(&mut A, &mut Canvas)) {
        if !self.shutter.shows() {
            return call(&mut self.app, canvas);
        }
        let (width, height) = (canvas.width(), canvas.height());
        let turned = self.under.take_if(|under| under.size() != (width, height)).is_some();
        let under = self.under.get_or_insert_with(|| if turned { Image::new(width, height) } else { Image { pixels: canvas.pixels().to_vec(), width, height } });
        let mut own = under.canvas();
        call(&mut self.app, &mut own);
        let drew = own.damage().is_some();
        self.shutter.lay(canvas, under.pixels(), drew);
        if !self.shutter.shows() {
            self.under = None;
        }
    }

    /// After the shutter was touched or has heard something: shows what that changed, and
    /// tells the program if a kept setting is another now.
    fn after(&mut self, canvas: &mut Canvas) {
        let switched = self.shutter.take_switched();
        self.with(canvas, |app, canvas| {
            if switched {
                app.kept_changed();
                app.draw(canvas);
            }
        });
    }

    /// A finger came down at this pixel.
    pub fn down(&mut self, canvas: &mut Canvas, id: i32, at: (i32, i32)) {
        // Only the first finger is followed to where it leaves.
        self.finger.get_or_insert((id, at, Instant::now(), at));
        let told = self.shutter.down(id, at);
        self.with(canvas, |app, canvas| {
            if let Finger::Late { from, .. } = told {
                app.touch(canvas, from);
            }
            if told != Finger::Mine {
                app.touch(canvas, at);
            }
        });
    }

    pub fn motion(&mut self, canvas: &mut Canvas, id: i32, at: (i32, i32)) {
        if let Some(finger) = self.finger.as_mut().filter(|finger| finger.0 == id) {
            finger.3 = at;
        }
        if self.shutter.motion(id, at) == Finger::Mine {
            self.after(canvas);
        }
    }

    pub fn up(&mut self, canvas: &mut Canvas, id: i32) {
        let finger = self.finger.take_if(|finger| finger.0 == id);
        let told = self.shutter.up(id);
        self.after(canvas);
        self.with(canvas, |app, canvas| {
            if let Finger::Late { from, .. } = told {
                app.touch(canvas, from);
            }
            if let (Some((_, from, since, to)), true) = (finger, told != Finger::Mine) {
                app.release(canvas, from, to, since.elapsed());
            }
        });
    }

    /// A key of a real keyboard.
    pub fn typed(&mut self, canvas: &mut Canvas, key: Key) {
        if self.shutter.key(key) {
            return self.after(canvas);
        }
        self.with(canvas, |app, canvas| app.typed(canvas, key));
    }

    /// The compositor took the fingers away.
    pub fn cancel(&mut self) {
        self.finger = None;
        self.shutter.cancel();
    }

    /// The pen did something: the program's to hear, unless its tip touched the open shutter.
    pub fn pen(&mut self, canvas: &mut Canvas, event: Pen) {
        let mine = match event {
            Pen::Move { x, y } => {
                self.shutter.pen_at((x as i32, y as i32));
                false
            }
            Pen::Down { x, y, .. } => {
                self.shutter.pen_at((x as i32, y as i32));
                self.shutter.pen_down()
            }
            Pen::Up => self.shutter.pen_up(),
            Pen::Device(_) => false,
        };
        if mine {
            return self.after(canvas);
        }
        self.with(canvas, |app, canvas| app.pen(canvas, event));
    }

    /// Where the program has the pen write; nowhere while the pen is the shutter's.
    pub fn ink(&self) -> Option<(Rect, i32)> {
        self.app.ink().filter(|_| !self.shutter.takes_pen())
    }

    /// Time has passed for the shutter (the program's own `tick` is the window's to call).
    pub fn tick(&mut self, canvas: &mut Canvas) {
        if self.shutter.tick() {
            self.after(canvas);
        }
    }
}

#[cfg(test)]
mod tests;
