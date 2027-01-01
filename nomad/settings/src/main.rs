// SPDX-License-Identifier: Apache-2.0
//! The Nomad's settings: Wi-Fi, Bluetooth, the screen, date and time, the cloud, storage, the battery, power.
//! A full-screen Wayland program for fingers and the pen's tip, made of `ui::kit`'s parts to
//! the rules in `ui/DESIGN.md`.
//!
//!     settings             the pages
//!     settings power       the power menu (`power`)
//!     settings get NAME    prints a kept setting (see `store`); `tz` is the time zone's rule
//!     settings send FILE...    opens it where these files are sent over Bluetooth
//!     settings sway        prints the lines for sway's configuration (how the screen is turned,
//!                          a keyboard's layout)
//!     settings apply       hands the kept screen settings to the screen driver and starts the
//!                          sync that runs by itself, if one is asked for; run at start
//!     settings sync        one sync with the cloud now, with the kept direction and folders:
//!                          prints one line for a person and ends with 0 if it went well
//!     settings status      prints what the shutter of every program shows (`ui::shutter`) and
//!                          only programs can say: `wifi=NETWORK`, `last_ok=SECONDS`, `zone=SECONDS`
//!     settings set NAME VALUE    keeps a setting, as a switch on a page does
//!     settings wifi on|off       switches Wi-Fi as the Wi-Fi page does, and waits until it is done
//!     settings bluetooth on|off  the same for Bluetooth; `list`, `search`, `pair ID` and the others
//!                                are what its page runs (`bluetooth`)
//!
//! What is kept is one text file in `$NOMAD_STATE`, or `/cache/mainline/settings/` if that is
//! not set. Everything else it touches goes through `system`. `PARITY.md` lists what the
//! Supernote's own settings offer and what of that is here.
//!
//! The screen has two panes: the list of pages at the left (`side`), always there, and the
//! page that is open beside it. A page is a list of `Item`s made by `load` from what is known;
//! `layout` gives each its box (two columns on the lying screen if one is too short, and only
//! a list longer than that is cut into sheets), `paint` draws them and `tapped` finds the one
//! under a finger. What a program said when it failed goes to this program's errors, not to the page.
//!
//! Nothing waits for the system before a page is drawn: what only a program can say (`Facts`)
//! is asked on a thread of its own (`ask_system`), all of a page's questions side by side, and the
//! page is drawn once more when the answers are in and differ from what it shows.
//!
//! shortcut: English only, one thing at a time (a second request while a program runs is refused).

mod bluetooth;
mod power;
mod store;
mod system;
mod wifi;
mod zones;

use std::{fs, io, path::Path, process::Child, sync::mpsc, thread, time::Duration};
use store::Store;
use system::{Job, Output, System, PANEL};
use ui::kit::{self, Look, Tail, MARGIN};
use ui::strips::{self, Does};
use ui::{Align, App, Canvas, Field, Image, Key, Keyboard, Pen, Rect, Strip, Swipe, BLACK, BODY, HEAD, LAYOUTS, SMALL, STRONG, TITLE, WHITE};

/// Heights: the keyboard, a field or a choice, a line of buttons, the foot of a list in sheets.
const KEYS: i32 = 620;
const FIELD: i32 = 104;
const BUTTON: i32 = 112;
const PAGER: i32 = 132;
/// The width of the list of pages at the left.
const SIDE: i32 = 440;
/// From the top of a field's or a choice's block to its frame, the room of its label; less
/// where the lying screen has to hold a form over the keyboard.
const LABEL: i32 = 88;
const TIGHT: i32 = 70;
/// White over a line of buttons.
const GAP: i32 = 36;
/// The widest a line of running text gets.
const COLUMN: i32 = 1276;

/// The screen driver's settings files. Its pause before greys is counted in frames of 12.8 ms:
/// the three offered are 1, 3 and 5 seconds.
const EBC: &str = "/sys/devices/platform/fdec0000.ebc";
const DELAYS: [u32; 3] = [78, 234, 391];
/// The cloud's folders at its top, as it and the Supernote name them.
const FOLDERS: [&str; 6] = ["Note", "Document", "EXPORT", "SCREENSHOT", "INBOX", "MyStyle"];
/// Where the number of the sync that runs by itself is written down.
const AUTO: &str = "/run/nomad-sync.pid";
/// The Wi-Fi radio's device: not there while Wi-Fi is off.
const WLAN: &str = "/sys/class/net/wlan0";
/// The Bluetooth radio, the same way.
const RADIO: &str = "/sys/class/bluetooth/hci0";
/// The days a week can start with, as the planner reads them.
const WEEKS: [(&str, &str); 3] = [("Monday", "monday"), ("Sunday", "sunday"), ("Saturday", "saturday")];
/// The power chip's battery and charger, as the kernel shows every power supply: a folder of
/// small files. Not there on a system without the chip's driver.
const BATTERY: &str = "/sys/class/power_supply/rk817-battery";
/// Left by `autorotate` while it runs and has found the tablet's acceleration sensor.
const TILT: &str = "/tmp/autorotate";
/// Left by `sleepd` while it runs: only then does anything read `auto_sleep`.
const SLEEPD: &str = "/tmp/sleepd";
/// The boot menu's switch: without this file Android starts, and nothing is asked.
const BOOT_MENU: &str = "/cache/mainline/boot-menu-on";
const CHARGER: &str = "/sys/class/power_supply/rk817-charger";
/// The names of what keeps the tablet awake: `upgrade` is among them while it runs, whoever started it.
const AWAKE: &str = "/sys/power/wake_lock";
/// What the packages of our own programs begin with.
const OURS: &str = "nomad-";
/// Left by `upgrade` when it has installed something; gone with the next start.
const UPGRADED: &str = "/run/upgraded";
/// What `upgrade` has done so far, a line for every package.
const UPGRADES: &str = "/var/log/upgrade.log";
/// How long the system's script for Bluetooth gets: the chip's firmware goes through a slow port.
const BLUETOOTH: Duration = Duration::from_secs(40);
const NO_CONNECTION: &str = "No connection. Turn on Wi-Fi and try again.";

#[derive(Clone, Debug, PartialEq)]
enum Page {
    Wifi,
    Network(String),
    Password(String),
    Hidden,
    Bluetooth,
    /// A paired device: its ID and its name.
    Paired(String, String),
    /// A device that wants a code typed, or (`true`) compared with the one it shows: its name and the code.
    Pairing(String, String, bool),
    /// The devices that the files which this program was started with can be sent to.
    Send,
    Display,
    /// What the swipes along the strips beside the screen do, and the choice for one of them
    /// in one program (`ui::strips`).
    Strips,
    Strip(&'static str, Strip),
    Time,
    Zones,
    ByHand,
    Cloud,
    Folders,
    Changes,
    Login,
    Code,
    /// The place in books, in step with KOReader's; its login, and which server.
    Reading,
    ReadingLogin,
    ReadingServer,
    Storage,
    Battery,
    Power,
    System,
    Updates,
    Licences,
}

impl Page {
    fn title(&self) -> String {
        match self {
            Page::Wifi => "Wi-Fi".into(),
            Page::Network(name) | Page::Password(name) => name.clone(),
            Page::Hidden => "Hidden network".into(),
            Page::Bluetooth => "Bluetooth".into(),
            Page::Paired(_, name) | Page::Pairing(name, ..) => name.clone(),
            Page::Send => "Send".into(),
            Page::Display => "Display".into(),
            Page::Strips => "Side strips".into(),
            Page::Strip(_, swipe) => swipe_words(*swipe).2.into(),
            Page::Time => "Date and time".into(),
            Page::Zones => "Time zone".into(),
            Page::ByHand => "Set the time".into(),
            Page::Cloud => "Cloud".into(),
            Page::Folders => "Folders".into(),
            Page::Changes => "What would change".into(),
            Page::Login => "Log in".into(),
            Page::Code => "Code".into(),
            Page::Reading => "KOReader sync".into(),
            Page::ReadingLogin => "Log in".into(),
            Page::ReadingServer => "Server".into(),
            Page::Storage => "Storage".into(),
            Page::Battery => "Battery".into(),
            Page::Power => "Power".into(),
            Page::System => "System".into(),
            Page::Updates => "Updates".into(),
            Page::Licences => "Licences".into(),
        }
    }

    /// The page that the arrow in the corner leads to; a page of the list at the left has none.
    fn back(&self) -> Option<Page> {
        Some(match self {
            Page::Network(_) | Page::Password(_) | Page::Hidden => Page::Wifi,
            Page::Paired(..) | Page::Pairing(..) => Page::Bluetooth,
            Page::Zones | Page::ByHand => Page::Time,
            Page::Login | Page::Folders | Page::Changes | Page::Reading => Page::Cloud,
            Page::Code => Page::Login,
            Page::ReadingLogin | Page::ReadingServer => Page::Reading,
            Page::Updates | Page::Licences => Page::System,
            Page::Strip(..) => Page::Strips,
            _ => return None,
        })
    }

    /// The page of the list at the left that this one belongs to.
    fn top(&self) -> Page {
        self.back().map_or_else(|| self.clone(), |page| page.top())
    }
}

/// What a touch does.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    Open(Page),
    WifiPower,
    Scan,
    Connect(String),
    JoinTyped,
    JoinHidden,
    Disconnect,
    Forget(String),
    ShowSecret,
    BluetoothPower,
    /// Looks for devices; and what is done with one, by its ID and name.
    Search,
    Pair(String, String),
    Reach(String, String),
    Release(String),
    Unpair(String, String),
    StopPairing,
    /// The other device shows the same code.
    Same,
    /// Takes files from other devices; and the one that is asked about, by the question's number and its name.
    Receive,
    Take(String, String),
    /// Sends the files to a device, by its ID and name.
    Send(String, String),
    /// The layout of a keyboard's keys.
    Layout(&'static str),
    /// The day a week starts with in the planner.
    Week(&'static str),
    Refresh,
    /// The screen driver's pause before greys, in frames, and its grey pattern.
    Delay(u32),
    Dither(u32),
    /// Turns the screen: `true` lays it down.
    Turn(bool),
    SleepPicture(&'static str),
    NetworkTime,
    Zone(String),
    SetTime,
    /// `true` restarts into Android.
    Restart(bool),
    Login,
    SendCode,
    Logout,
    /// The account of KOReader's progress sync: in, or out.
    Reading(bool),
    /// Keeps the server that was typed.
    Server,
    Direction(&'static str),
    Every(&'static str),
    /// Ticks one of the cloud's folders, or takes its tick away.
    Folder(&'static str),
    /// A sync; `true` only asks what it would change.
    Cloud(bool),
    /// What a swipe along a side strip does in a program from now on; and all of them as at first.
    Strip(&'static str, Strip, Does),
    UsualStrips,
    /// The level in percent at which charging stops from now on; 100 charges fully.
    ChargeLimit(u64),
    /// The screen turns with the tablet, or not: read by `autorotate`.
    AutoRotate(bool),
    /// After how many minutes without use the tablet sleeps, or "never": read by `sleepd`.
    AutoSleep(&'static str),
    /// No sleep for lack of use while a charger is plugged in: read by `sleepd`.
    AwakePlugged(bool),
    /// How many seconds the boot menu waits for an answer, "0" for no menu: read by the image's init.
    BootWait(&'static str),
    /// Documents are opened with KOReader, or with our reader: read by `home`.
    Koreader(bool),
    /// The first start: on to the download of the desktop.
    Download,
    /// The tablet's start opens what was opened last, or the home screen: read by `home`.
    OpenLast(bool),
    /// Asks the servers what is new, and installs all of it.
    CheckUpdates,
    Upgrade,
}

/// One thing on a page, from the top down.
enum Item {
    Row { icon: &'static str, label: String, value: String, tail: Tail<'static>, off: bool, act: Option<Act> },
    Heading(&'static str),
    /// A sentence in small type.
    Note(&'static str),
    /// The text field of this number, under its label.
    Field(&'static str, usize),
    /// Two or three to choose one from, under a label; the number is the one that holds.
    Choice(&'static str, Vec<(&'static str, Act)>, usize),
    /// Buttons side by side; `true` for the one the page is for.
    Buttons(Vec<(&'static str, Act, bool)>),
    /// An icon and a line where a list has nothing in it.
    Empty(&'static str, &'static str),
    /// How many steps are done, of how many: a bar.
    Progress(i32, i32),
    /// A code to type somewhere else, in a frame.
    Code(String),
}

/// How worn the storage chip says it is, from its two estimates ("0x01 0x02": tenths of its
/// life begun, 0x0b: past it); the worse one counts. `None` where it does not say.
fn wear(life_time: &str) -> Option<String> {
    let worst = life_time.split_whitespace().filter_map(|tenth| u8::from_str_radix(tenth.trim_start_matches("0x"), 16).ok()).max()?;
    match worst {
        0 => None,
        1 => Some("Under 10 % of its life used".into()),
        2..=10 => Some(format!("{} to {} % of its life used", (worst - 1) * 10, worst * 10)),
        _ => Some("Past its rated life".into()),
    }
}

/// What the power chip says of the battery: its level in percent, how it stands in plain
/// words, what it holds now against when it was new in percent, and the level at which
/// charging stops. Nothing for what its file does not say, or says without sense.
fn battery(sys: &System) -> (Option<u64>, &'static str, Option<u64>, Option<u64>) {
    let number = |file: &str| sys.read(&format!("{BATTERY}/{file}")).and_then(|text| text.parse::<u64>().ok());
    let plugged = sys.read(&format!("{CHARGER}/online")).as_deref() == Some("1");
    let state = match sys.read(&format!("{BATTERY}/status")).as_deref() {
        Some("Charging") => "Charging",
        Some("Full") => "Full",
        // What a limit that holds looks like: the charger is in and nothing flows.
        Some("Discharging" | "Not charging") if plugged => "Plugged in, not charging",
        Some("Discharging" | "Not charging") => "On battery",
        _ => "",
    };
    // A battery that holds more than when new is as good as new.
    let health = number("charge_full").zip(number("charge_full_design")).filter(|(now, new)| *now > 0 && *new > 0).map(|(now, new)| ((now * 100 + new / 2) / new).min(100));
    (number("capacity").map(|level| level.min(100)), state, health, number("charge_control_end_threshold"))
}

/// The picture of a battery at this level, a bar for each quarter it holds; an empty one
/// while the level is not known.
fn battery_icon(level: Option<u64>, charging: bool) -> &'static str {
    match level {
        _ if charging => "battery-charging",
        Some(88..) => "battery-full",
        Some(63..) => "battery-high",
        Some(38..) => "battery-medium",
        Some(13..) => "battery-low",
        _ => "battery-empty",
    }
}

/// A row that only says something.
fn info(label: &str, value: impl Into<String>) -> Item {
    Item::Row { icon: "", label: label.into(), value: value.into(), tail: Tail::None, off: false, act: None }
}

/// A row to touch.
fn tap(icon: &'static str, label: &str, value: impl Into<String>, tail: Tail<'static>, act: Act) -> Item {
    Item::Row { icon, label: label.into(), value: value.into(), tail, off: false, act: Some(act) }
}

/// A row that leads to another page.
fn go(icon: &'static str, label: &str, value: impl Into<String>, page: Page) -> Item {
    tap(icon, label, value, Tail::Go, Act::Open(page))
}

impl Item {
    fn height(&self, width: i32, tight: bool) -> i32 {
        match self {
            Item::Row { .. } => kit::ROW,
            Item::Heading(_) => kit::HEADING,
            Item::Note(text) => 28 + SMALL.wrap(text, (width - 2 * MARGIN).min(COLUMN)).len() as i32 * SMALL.line() + 12,
            Item::Field(..) | Item::Choice(..) => FIELD + if tight { TIGHT } else { LABEL },
            Item::Buttons(_) => self.parts(Rect::new(0, 0, width, 0)).last().map_or(0, |(last, _)| last.y + last.h),
            Item::Empty(..) => 400,
            Item::Progress(..) => 36,
            Item::Code(_) => 240,
        }
    }

    /// The frame of a field or a choice whose block is `place`.
    fn frame(place: Rect) -> Rect {
        Rect::new(place.x + MARGIN, place.y + place.h - FIELD, place.w - 2 * MARGIN, FIELD)
    }

    /// The parts of a choice or a line of buttons that answer to a finger, with what each does.
    fn parts(&self, place: Rect) -> Vec<(Rect, &Act)> {
        match self {
            Item::Choice(_, options, _) => {
                let (frame, count) = (Self::frame(place), options.len() as i32);
                options.iter().enumerate().map(|(n, (_, act))| (Rect::new(frame.x + frame.w * n as i32 / count, frame.y, frame.w * (n as i32 + 1) / count - frame.w * n as i32 / count, frame.h), act)).collect()
            }
            Item::Buttons(buttons) => {
                let (mut x, mut y, mut parts) = (place.x + MARGIN, place.y + GAP, Vec::new());
                for (label, act, _) in buttons {
                    // As wide as its word asks for, and no narrower than a finger likes. One
                    // that has no room beside the others begins a line of its own.
                    let wide = (STRONG.width(label) + 2 * 56).max(300);
                    if x > place.x + MARGIN && x + wide > place.x + place.w - MARGIN {
                        (x, y) = (place.x + MARGIN, y + BUTTON + 20);
                    }
                    parts.push((Rect::new(x, y, wide, BUTTON), act));
                    x += wide + 28;
                }
                parts
            }
            _ => Vec::new(),
        }
    }

    /// Every word of it, for `Settings::words`.
    #[cfg(test)]
    fn words(&self) -> Vec<&str> {
        match self {
            Item::Row { label, value, .. } => vec![label.as_str(), value.as_str()],
            Item::Heading(text) | Item::Note(text) | Item::Field(text, _) | Item::Empty(_, text) => vec![*text],
            Item::Choice(label, options, _) => [*label].into_iter().chain(options.iter().map(|option| option.0)).collect(),
            Item::Buttons(buttons) => buttons.iter().map(|button| button.0).collect(),
            Item::Code(code) => vec![code.as_str()],
            Item::Progress(..) => Vec::new(),
        }
    }
}

/// The program that is running in the background, for when it ends.
enum Doing {
    Join(String),
    WifiOn,
    /// `true` turns it on.
    Bluetooth(bool),
    Search,
    /// With the device's name, and whether its code was compared already.
    Pair(String, bool),
    Reach(String),
    /// How many lines of what it says were heard, and the name of the file that is on its way.
    Receive(usize, Option<String>),
    Send(String),
    Clock,
    /// With the account that was typed.
    Login(String),
    Logout,
    /// The account of KOReader's progress sync: in, or out.
    Reading(bool),
    /// A sync; `true` for one that only asks.
    Cloud(bool),
    CheckUpdates,
    Upgrade,
}

/// What only the system can say, as last heard. `None` is what nobody has answered yet: a
/// page shows nothing in its place.
#[derive(Clone, Default, PartialEq)]
struct Facts {
    /// What `iwctl station wlan0 show` says; empty with Wi-Fi off.
    station: Option<String>,
    /// The networks in the air, and the ones iwd knows.
    air: Option<Vec<wifi::Network>>,
    known: Option<Vec<String>>,
    /// The Bluetooth devices that are paired or in reach; none with Bluetooth off.
    devices: Option<Vec<bluetooth::Device>>,
    /// What `sncloud status` says.
    status: Option<String>,
    /// The clock now (see `clock`), and at the last sync that went well, with its second.
    now: Option<(String, String, String)>,
    last: Option<(u64, (String, String, String))>,
    /// Size and free room of the tablet's storage in kilobytes, and the bytes that notebooks,
    /// documents and the system's packages take.
    disk: Option<(u64, u64)>,
    used: Option<[u64; 3]>,
    /// What the power chip says of the battery (see `battery`).
    battery: Option<(Option<u64>, &'static str, Option<u64>, Option<u64>)>,
    /// The packages with a newer version (see `updates`); whether they are being installed now, and whether some
    /// were since the last start.
    updates: Option<Vec<(String, String)>>,
    upgrading: Option<bool>,
    upgraded: Option<bool>,
    /// How far they are (see `progress`).
    progress: Option<(i32, i32)>,
}

impl Facts {
    /// Takes over what `new` knows and keeps the rest.
    fn take(&mut self, new: Facts) {
        (self.station, self.air, self.known, self.status) = (new.station.or(self.station.take()), new.air.or(self.air.take()), new.known.or(self.known.take()), new.status.or(self.status.take()));
        (self.now, self.last, self.disk, self.used, self.battery) = (new.now.or(self.now.take()), new.last.or(self.last.take()), new.disk.or(self.disk), new.used.or(self.used), new.battery.or(self.battery));
        self.devices = new.devices.or(self.devices.take());
        (self.updates, self.upgrading, self.upgraded) = (new.updates.or(self.updates.take()), new.upgrading.or(self.upgrading), new.upgraded.or(self.upgraded));
        self.progress = new.progress.or(self.progress);
    }
}

/// Where the items of the sheet that is shown are, and what else is on the screen.
struct Layout {
    /// The number of each item shown, and its box.
    places: Vec<(usize, Rect)>,
    /// The first item of every sheet; one sheet for most pages.
    starts: Vec<usize>,
    /// The first sheet that is shown, and how many are shown beside each other.
    sheet: usize,
    beside: usize,
    /// The rows of the list at the left that are shown, in the order of `Settings::side`.
    side: Vec<Rect>,
    keys: Option<Rect>,
    pager: Option<Rect>,
}

/// What the last picture has to touch besides the items: the bar's icons and a question's buttons.
#[derive(Default)]
struct Hot {
    back: Option<Rect>,
    tools: Vec<Rect>,
    ask: Vec<Rect>,
}

pub struct Settings {
    sys: System,
    store: Store,
    page: Page,
    items: Vec<Item>,
    /// Which sheet is shown, where a page has more than fits.
    sheet: usize,
    /// What just happened, or went wrong; gone with the next touch.
    said: String,
    /// A question that waits for its answer: title, text, the button that goes ahead, and what
    /// going ahead does.
    ask: Option<((String, String, &'static str), Act)>,
    fields: Vec<Field>,
    focus: usize,
    keyboard: Keyboard,
    job: Option<(Doing, Job)>,
    /// What the system said last, the way its answers come back from the threads that ask,
    /// how many answers are still out, and the numbers of the last question and of the last
    /// answer taken: an answer older than one already taken is stale.
    facts: Facts,
    answers: (mpsc::Sender<(u32, Facts)>, mpsc::Receiver<(u32, Facts)>),
    waiting: u32,
    question: u32,
    answered: u32,
    /// Wi-Fi: whether iwd answers, what is in the air, what it knows, and how often to look
    /// again soon because a search was asked for.
    radio: bool,
    air: Vec<wifi::Network>,
    known: Vec<String>,
    looks: u8,
    /// How often a login has asked for the e-mailed code, and how many codes it was sent.
    asked: usize,
    sent: usize,
    /// The files that `settings send` was given.
    sending: Vec<String>,
    /// What a sync said it would do, for the page that lists it.
    changes: Vec<(String, String)>,
    /// The sync that runs by itself, if this program started it.
    auto: Option<Child>,
    /// How the screen is turned and what the compositor calls it.
    turns: u8,
    output: String,
    /// The screen as last drawn: only what differs from it is handed on.
    image: Image,
    hot: Hot,
    /// Where the pen's tip came down, and where it is now.
    pen: Option<((i32, i32), (i32, i32))>,
    /// The finger that is on the glass came down on a key: its leaving is no tap, whatever
    /// page the key led to.
    typing: bool,
    running: bool,
    /// The first start's Wi-Fi page and nothing else (see `Settings::first`).
    first: bool,
}

/// A swipe along a side strip for people: the arrow that shows its way, its name in a row
/// (short: a row has half the lying screen) and its name in full.
fn swipe_words(swipe: Strip) -> (&'static str, &'static str, &'static str) {
    match swipe {
        Strip::LeftUp => ("arrow-up", "Left, up", "Left strip, swipe up"),
        Strip::LeftDown => ("arrow-down", "Left, down", "Left strip, swipe down"),
        Strip::RightUp => ("arrow-up", "Right, up", "Right strip, swipe up"),
        Strip::RightDown => ("arrow-down", "Right, down", "Right strip, swipe down"),
    }
}

/// What a swipe can do, for people. A document has no menu but its bar.
fn does_words(program: &str, does: Does) -> &'static str {
    match does {
        Does::Undo => "Undo",
        Does::Redo => "Redo",
        Does::Menu if program == "reader" => "Show bar",
        Does::Menu => "Menu",
        Does::Next => "Next page",
        Does::Previous => "Previous page",
        Does::Refresh => "Refresh",
        Does::Nothing => "Nothing",
    }
}

/// What a swipe does in a program now, read as the program itself reads it (`ui::strips`):
/// no line, or a word the program cannot do, is the usual.
fn strip_does(store: &Store, program: &str, swipe: Strip) -> Does {
    let word = store.get(&strips::setting(program, swipe));
    strips::choices(program).iter().copied().find(|does| does.word() == word).unwrap_or(strips::usual(program, swipe))
}

/// A size given in kilobytes, for people.
fn size(kb: u64) -> String {
    match kb {
        0..1024 => format!("{kb} KB"),
        1024..1_048_576 => format!("{} MB", kb / 1024),
        _ => format!("{:.1} GB", kb as f64 / 1_048_576.0),
    }
}

/// `df -k PATH`: the size, and what is free, in kilobytes.
fn disk(df: &Output) -> Option<(u64, u64)> {
    let last = df.text.lines().last()?;
    let numbers: Vec<&str> = last.split_whitespace().collect();
    // From the back: mounted on, use%, available, used, size. A long device name may have
    // pushed the numbers onto a line of their own.
    let at = numbers.len().checked_sub(5)?;
    df.ok.then_some((numbers[at].parse().ok()?, numbers[at + 2].parse().ok()?))
}

/// The bytes of every file under `folder`, `depth` folders deep at most.
fn weight(folder: &Path, depth: u32) -> u64 {
    let inside = |entry: fs::DirEntry| match entry.file_type() {
        Ok(kind) if kind.is_dir() && depth > 0 => weight(&entry.path(), depth - 1),
        Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |file| file.len()),
        _ => 0,
    };
    fs::read_dir(folder).into_iter().flatten().flatten().map(inside).sum()
}

/// The packages that `apk list --upgradable` names, each with its new version. Our own programs come first; their
/// packages are called "nomad-" and the program's name.
fn updates(said: &str) -> Vec<(String, String)> {
    let package = |line: &str| {
        let (package, _) = line.split_once(' ').filter(|(_, rest)| rest.contains("[upgradable from: "))?;
        // The version begins at the last "-" with a digit behind it.
        let (at, _) = package.match_indices('-').rfind(|(at, _)| package[at + 1..].starts_with(|next: char| next.is_ascii_digit()))?;
        Some((package[..at].to_string(), package[at + 1..].to_string()))
    };
    let mut found: Vec<_> = said.lines().filter_map(package).collect();
    found.sort_by_key(|(name, _)| !name.starts_with(OURS));
    found
}

/// Whether updates are being installed right now.
fn upgrading(sys: &System) -> bool {
    sys.read(AWAKE).is_some_and(|names| names.split_whitespace().any(|name| name == "upgrade"))
}

/// How many packages the running `upgrade` has installed, of how many, from lines like
/// "( 3/27) Upgrading musl (1.2.5-r24 -> 1.2.6-r5)", which come before the package is fetched and installed.
fn progress(log: &str) -> Option<(i32, i32)> {
    // A newer apk is installed first, with a count of its own that is not the whole.
    let log = if log.contains("Preupgrading:") { log.split_once("main upgrade transaction")?.1 } else { log };
    log.lines().rev().find_map(|line| {
        let (at, of) = line.strip_prefix('(')?.split_once(')')?.0.split_once('/')?;
        let (at, of) = (at.trim().parse::<i32>().ok()?, of.parse().ok()?);
        (1..=of).contains(&at).then_some((at - 1, of))
    })
}

/// The same of the tablet's own log; nothing of one until the count begins. With no `upgrade` running, the log is
/// that of the last one.
fn installed(sys: &System) -> (i32, i32) {
    upgrading(sys).then(|| progress(&sys.read(UPGRADES)?)).flatten().unwrap_or((0, 1))
}

/// The numbers in what was typed, with `between` between them: "2026.12.25" is as good as
/// "2026-12-25".
fn numbers(typed: &str, between: &str) -> String {
    typed.split(|letter: char| !letter.is_ascii_digit()).filter(|number| !number.is_empty()).collect::<Vec<_>>().join(between)
}

/// What was typed as "2026-12-25 14:30", if that is a date and a time.
fn date_time(typed: &str) -> Option<String> {
    let digits = |text: &str, length: usize| (text.len() == length && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse::<u32>().ok()).flatten();
    let (date, time) = typed.trim().split_once(' ')?;
    let (mut date, mut time) = (date.split('-'), time.trim().split(':'));
    let (year, month, day) = (digits(date.next()?, 4)?, digits(date.next()?, 2)?, digits(date.next()?, 2)?);
    let (hour, minute) = (digits(time.next()?, 2)?, digits(time.next()?, 2)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let real = date.next().is_none() && time.next().is_none() && (2024..2100).contains(&year) && (1..=12).contains(&month) && day >= 1 && day <= days[month as usize - 1] && hour < 24 && minute < 60;
    real.then(|| format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:00"))
}

/// A PNG picture as greys: its width, its height, and a byte per pixel, 255 white. What is
/// see-through in it is white.
fn greys(file: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut data = vec![0; reader.output_buffer_size().ok_or("too large a picture")?];
    let frame = reader.next_frame(&mut data).map_err(|e| e.to_string())?;
    let channels = frame.color_type.samples();
    let grey = |pixel: &[u8]| {
        let light = |pixel: &[u8]| (pixel[0] as u32 * 77 + pixel[1] as u32 * 150 + pixel[2] as u32 * 29) >> 8;
        let (level, solid) = match channels {
            1 => (pixel[0] as u32, 255),
            2 => (pixel[0] as u32, pixel[1] as u32),
            3 => (light(pixel), 255),
            _ => (light(pixel), pixel[3] as u32),
        };
        ((level * solid + 255 * (255 - solid)) / 255) as u8
    };
    Ok((frame.width as usize, frame.height as usize, data[..frame.buffer_size()].chunks_exact(channels).map(grey).collect()))
}

/// The picture for the sleeping tablet as the screen driver wants it: the panel lying on its
/// side, a byte per pixel, 0 black to 15 white. `kind` is white, text, or file: `sleep.png`
/// in the state folder, made as large as fits and put in the middle, upright if it is taller
/// than wide and lying if not.
fn sleep_picture(store: &Store, kind: &str) -> Result<Vec<u8>, String> {
    let (wide, high) = PANEL;
    // Upright, the page's top is the panel's left edge: (x, y) of the page is (y, 1403 - x) there.
    let lay_down = |upright: &dyn Fn(usize, usize) -> u8| {
        let mut panel = vec![15u8; wide * high];
        for (at, grey) in panel.iter_mut().enumerate() {
            *grey = upright(high - 1 - at / wide, at % wide);
        }
        panel
    };
    match kind {
        "white" => Ok(vec![15; wide * high]),
        "text" => {
            let lying = store.get("rotation") == "landscape";
            let (width, height) = if lying { (wide, high) } else { (high, wide) };
            let mut image = Image::new(width as i32, height as i32);
            // A small label at the foot of the page: the driver lays only its box on the page
            // that is open (`sleep_keeps_page`), so the page stays and nothing flashes.
            let label = Rect::new((width as i32 - 360) / 2, height as i32 - 96 - 48, 360, 96);
            image.canvas().fill(label, BLACK);
            image.canvas().fill(Rect::new(label.x + kit::RULE, label.y + kit::RULE, label.w - 2 * kit::RULE, label.h - 2 * kit::RULE), WHITE);
            image.canvas().label(label, "Sleeping", BODY, BLACK, Align::Centre);
            let grey = |x: usize, y: usize| (image.pixels()[y * width + x] as u8) >> 4;
            Ok(if lying { (0..wide * high).map(|at| grey(at % wide, at / wide)).collect() } else { lay_down(&grey) })
        }
        "file" => {
            let path = store.folder().join("sleep.png");
            let file = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let (width, height, pixels) = greys(&file).map_err(|e| format!("{}: {e}", path.display()))?;
            let lying = width > height;
            let room = if lying { (wide, high) } else { (high, wide) };
            // shortcut: the nearest pixel is taken, which is coarse for a picture made much
            // smaller; average over the pixels it covers if that shows.
            let scale = (room.0 as f64 / width as f64).min(room.1 as f64 / height as f64);
            let (left, top) = ((room.0 as f64 - width as f64 * scale) / 2.0, (room.1 as f64 - height as f64 * scale) / 2.0);
            let grey = |x: usize, y: usize| {
                let (from_x, from_y) = (((x as f64 - left) / scale).floor(), ((y as f64 - top) / scale).floor());
                let inside = from_x >= 0.0 && from_y >= 0.0 && (from_x as usize) < width && (from_y as usize) < height;
                if inside { pixels[from_y as usize * width + from_x as usize] >> 4 } else { 15 }
            };
            Ok(if lying { (0..wide * high).map(|at| grey(at % wide, at / wide)).collect() } else { lay_down(&grey) })
        }
        _ => Err(format!("no sleep picture called {kind}")),
    }
}

/// The folder that is synced with the cloud: the person's files, unless an older install
/// chose another one.
fn sync_folder(sys: &System, store: &Store) -> String {
    store.stored("sync_folder").map_or_else(|| sys.files.to_string_lossy().into_owned(), str::to_string)
}

/// What the cloud program `sncloud` is told for a sync with the kept direction and folders;
/// `first` goes before them.
fn sync_args(sys: &System, store: &Store, first: &[&str]) -> Vec<String> {
    let mut args = vec!["sync"];
    args.extend(first);
    args.extend((store.get("sync_direction") != "both").then_some("--download-only"));
    let folder = sync_folder(sys, store);
    args.push(&folder);
    args.extend(store.get("sync_folders").split_whitespace());
    args.into_iter().map(String::from).collect()
}

/// Starts the cloud program `sncloud`, which keeps its key and its state where it is told to:
/// in the state folder, so that a login survives a restart.
fn cloud(sys: &System, store: &Store, args: &[&str], input: &[&str], seconds: u64) -> io::Result<Job> {
    let state = store.folder().to_string_lossy().into_owned();
    sys.start("sncloud", args, &[("XDG_CONFIG_HOME", &state), ("XDG_STATE_HOME", &state)], input, Duration::from_secs(seconds))
}

/// The reader's program, which keeps the place in books in step with KOReader's (`reader sync`).
fn reading(sys: &System, store: &Store, args: &[&str], input: &[&str]) -> io::Result<Job> {
    let state = store.folder().to_string_lossy().into_owned();
    sys.start("reader", args, &[("NOMAD_STATE", &state)], input, Duration::from_secs(40))
}

/// The name and the server that the reader is logged in with, from the file where it keeps them.
fn reading_account(store: &Store) -> Option<(String, String)> {
    let text = fs::read_to_string(store.folder().join("kosync.txt")).ok()?;
    let server = value(&text, "server");
    Some((value(&text, "user").to_string(), server.split_once("://").map_or(server, |(_, name)| name).to_string()))
}

/// What `sncloud status` says: lines of NAME=VALUE (see `value`).
fn status(sys: &System, store: &Store) -> String {
    let status = cloud(sys, store, &["status"], &[], 4).map(|mut job| loop {
        match job.done() {
            Some(output) => break output.text,
            None => thread::sleep(Duration::from_millis(5)),
        }
    });
    status.unwrap_or_default()
}

/// What the cloud program's status says under a name: "logged_in" is yes or no, "state" how
/// the last sync went, "last_ok" when one last went well. Empty if it says nothing.
fn value<'a>(status: &'a str, name: &str) -> &'a str {
    status.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('=')).unwrap_or_default()
}

/// What the last sync did, from the numbers the cloud program wrote down: "13 downloaded".
/// "skipped" are files of a kind the cloud does not take: they stay here and only here.
fn counted(status: &str) -> String {
    let count = |names: &[&str]| names.iter().filter_map(|name| value(status, name).parse::<u64>().ok()).sum::<u64>();
    let kinds: [(&[&str], &str); 7] = [(&["downloaded"], "downloaded"), (&["uploaded"], "uploaded"), (&["deleted_here", "deleted_cloud"], "deleted"), (&["moved"], "moved"), (&["conflicts"], "kept twice"), (&["waiting"], "waiting"), (&["skipped"], "kept on this tablet")];
    let parts: Vec<String> = kinds.iter().map(|(names, word)| (count(names), word)).filter(|(count, _)| *count > 0).map(|(count, word)| format!("{count} {word}")).collect();
    if parts.is_empty() { "Nothing new".into() } else { parts.join(", ") }
}

/// How Wi-Fi stands, as `iwctl station wlan0 show` says; nothing if the radio is off.
fn station(sys: &System) -> Option<String> {
    if !sys.exists(WLAN) {
        return None;
    }
    let show = sys.run("iwctl", &["station", "wlan0", "show"]);
    show.ok.then_some(show.text)
}

/// Whether the tablet has joined a network.
fn online(sys: &System) -> bool {
    station(sys).is_some_and(|show| wifi::property(&show, "Connected network").is_some())
}

/// What a sync that has ended came to, with what the cloud program's status says after it:
/// a line for a person, and the number to end with.
fn outcome(sys: &System, status: &str, output: &Output) -> (String, i32) {
    match (output.ok, value(status, "state")) {
        (true, _) => (counted(status), 0),
        (false, "login-needed") => ("Not logged in".into(), 3),
        _ if output.text.contains("another sync") => ("Already syncing".into(), 1),
        _ if !online(sys) => ("No connection".into(), 1),
        _ => ("Sync did not finish".into(), 1),
    }
}

/// `settings sync`: one sync, waited for. What the cloud program said goes to the errors;
/// returns the line for a person and the number to end with.
fn sync_once(sys: &System, store: &Store) -> (String, i32) {
    let args = sync_args(sys, store, &[]);
    let output = match cloud(sys, store, &args.iter().map(String::as_str).collect::<Vec<_>>(), &[], 900) {
        Ok(mut job) => loop {
            match job.done() {
                Some(output) => break output,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        },
        Err(e) => Output { ok: false, text: format!("sncloud: {e}\n") },
    };
    eprint!("{}", output.text);
    outcome(sys, &status(sys, store), &output)
}

/// "+0130", as `date` says how far a zone is ahead of UTC, in seconds.
fn seconds_ahead(said: &str) -> Option<i64> {
    let (hours, minutes) = (said.get(1..3)?.parse::<i64>().ok()?, said.get(3..5)?.parse::<i64>().ok()?);
    Some((hours * 3600 + minutes * 60) * if said.starts_with('-') { -1 } else { 1 })
}

/// `settings status`: what the shutter shows and only programs can say, as lines of NAME=VALUE:
/// the network Wi-Fi has joined (nothing for none), when the last sync went well in seconds
/// since 1970 (nothing for never), and how many seconds the kept time zone is ahead of UTC now.
/// The questions go out side by side.
fn for_shutter(sys: &System, store: &Store) -> String {
    thread::scope(|scope| {
        let network = scope.spawn(|| station(sys).and_then(|show| wifi::property(&show, "Connected network")).unwrap_or_default());
        let last = scope.spawn(|| value(&status(sys, store), "last_ok").to_string());
        let zone = seconds_ahead(&sys.run_with("date", &["+%z"], &[("TZ", zones::rule(store.get("timezone")))]).last());
        format!("wifi={}\nlast_ok={}\n{}", network.join().unwrap_or_default(), last.join().unwrap_or_default(), zone.map_or(String::new(), |zone| format!("zone={zone}\n")))
    })
}

/// `settings wifi on|off`: what the switch on the Wi-Fi page does (`Act::WifiPower`), kept and
/// waited for. `true` if it went well.
fn wifi_power(sys: &System, store: &mut Store, on: bool) -> bool {
    let kept = store.set("wifi", if on { "on" } else { "off" });
    let mut done = vec![];
    if on {
        // The system's own script: the chip's driver, then iwd. It does nothing twice.
        done.push(match sys.start("wifi", &[], &[], &[], Duration::from_secs(30)) {
            Ok(mut job) => loop {
                match job.done() {
                    Some(output) => break output,
                    None => thread::sleep(Duration::from_millis(50)),
                }
            },
            Err(e) => Output { ok: false, text: format!("wifi: {e}\n") },
        });
    }
    done.push(sys.run("iwctl", &["device", "wlan0", "set-property", "Powered", if on { "on" } else { "off" }]));
    done.iter().filter(|output| !output.ok).for_each(|output| log("Wi-Fi was not switched", output));
    kept.is_ok() && done.iter().all(|output| output.ok)
}

/// `settings bluetooth on|off`: what the switch on the Bluetooth page does, waited for and kept. `true` if
/// it went well: only then is "on" kept, so that a radio that does not start is not started at every start.
fn bluetooth_power(sys: &System, store: &mut Store, on: bool) -> bool {
    let output = match sys.start("bluetooth", if on { &[] } else { &["off"] }, &[], &[], BLUETOOTH) {
        Ok(mut job) => loop {
            match job.done() {
                Some(output) => break output,
                None => thread::sleep(Duration::from_millis(50)),
            }
        },
        Err(e) => Output { ok: false, text: format!("bluetooth: {e}\n") },
    };
    if !output.ok {
        log("Bluetooth was not switched", &output);
    }
    store.set("bluetooth", if on && output.ok { "on" } else { "off" }).is_ok() && output.ok
}

/// How a paired device stands, in a word or two.
fn standing(device: &bluetooth::Device) -> &'static str {
    match (device.stays(), device.connected) {
        (_, true) => "Connected",
        (true, false) => "Not connected",
        (false, false) => "Paired",
    }
}

/// The clock in a zone (its rule), as `date` gives it: the day as 2026-12-25, the time as
/// 14:30, and the day in words. `at` is in seconds since 1970; now without it.
fn clock(sys: &System, zone: &str, at: Option<u64>) -> (String, String, String) {
    let (at, format) = (at.map(|at| format!("@{at}")), "+%Y-%m-%d|%H:%M|%e %B %Y");
    let args = at.as_ref().map_or(vec![format], |at| vec!["-d", at, format]);
    let said = sys.run_with("date", &args, &[("TZ", zone)]).last();
    let mut parts = said.split('|').map(|part| part.trim().to_string());
    (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default())
}

/// The place of the day "2026-12-25" in a count of all days: tells yesterday from any other.
fn day_number(day: &str) -> Option<i64> {
    let mut parts = day.split('-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    // Counted from March, so that the leap day is the last of its year.
    let (year, month) = if month < 3 { (year - 1, month + 9) } else { (year, month - 3) };
    Some(year * 365 + year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400) + (153 * month + 2) / 5 + day)
}

/// A time as a person reads it, on the day `today`: "Today 14:32", "Yesterday 14:32",
/// "23 December 14:32", "23 December 2025".
fn when(today: &str, (day, time, words): &(String, String, String)) -> String {
    match words.rsplit_once(' ') {
        _ if day == today => format!("Today {time}"),
        _ if day_number(day).zip(day_number(today)).is_some_and(|(day, today)| today - day == 1) => format!("Yesterday {time}"),
        Some((this_year, _)) if day.get(..4) == today.get(..4) => format!("{this_year} {time}"),
        _ => words.clone(),
    }
}

/// Asks the system what `page` shows and nothing else. The questions go out side by side:
/// together they take as long as the slowest of them, not as all of them in a row.
fn gather(sys: &System, store: &Store, page: &Page) -> Facts {
    let zone = zones::rule(store.get("timezone"));
    let radio = sys.exists(WLAN);
    thread::scope(|scope| {
        let station = matches!(page, Page::Wifi | Page::Network(_)).then(|| scope.spawn(|| station(sys).unwrap_or_default()));
        let air = (*page == Page::Wifi && radio).then(|| scope.spawn(|| wifi::networks(&sys.run("iwctl", &["station", "wlan0", "get-networks", "rssi-dbms"]).text)));
        let known = (*page == Page::Wifi && radio).then(|| scope.spawn(|| wifi::known(&sys.run("iwctl", &["known-networks", "list"]).text)));
        let devices = matches!(page, Page::Bluetooth | Page::Paired(..) | Page::Send).then(|| scope.spawn(|| if sys.exists(RADIO) { bluetooth::devices(&sys.run("settings", &["bluetooth", "list"]).text) } else { Vec::new() }));
        // The cloud's own page says when the last sync was: one more question, after the first.
        let cloud = || {
            let status = status(sys, store);
            let last = value(&status, "last_ok").parse().ok().filter(|_| *page == Page::Cloud).map(|at| (at, clock(sys, zone, Some(at))));
            (status, last)
        };
        let cloud = (*page == Page::Cloud).then(|| scope.spawn(cloud));
        let checked = (*page == Page::Updates).then(|| scope.spawn(|| store.get("updates_checked").parse().ok().map(|at| (at, clock(sys, zone, Some(at))))));
        // From what the last look at the servers left here: no network is asked for a page.
        let updates = (*page == Page::Updates).then(|| scope.spawn(|| updates(&sys.run("apk", &["--no-network", "list", "--upgradable"]).text)));
        let now = matches!(page, Page::Time | Page::Cloud | Page::Updates).then(|| scope.spawn(|| clock(sys, zone, None)));
        let disk = (*page == Page::Storage).then(|| scope.spawn(|| disk(&sys.run("df", &["-k", "/"]))));
        let used = (*page == Page::Storage).then(|| scope.spawn(|| [sys.files.join("Note"), sys.files.join("Document"), sys.file("/android/nomad-linux")].map(|folder| weight(&folder, 8))));
        // A few small files, read here while the programs above answer; the list at the left
        // shows the battery on every page.
        let battery = Some(battery(sys));
        // A thread that did not come back has no answer.
        fn said<T>(thread: Option<thread::ScopedJoinHandle<T>>) -> Option<T> {
            thread?.join().ok()
        }
        let (status, last) = said(cloud).unzip();
        Facts { station: said(station), air: said(air), known: said(known), devices: said(devices), status, last: last.flatten().or(said(checked).flatten()), now: said(now), disk: said(disk).flatten(), used: said(used), battery, updates: said(updates), upgrading: Some(upgrading(sys)), upgraded: Some(sys.exists(UPGRADED)), progress: (*page == Page::Updates).then(|| installed(sys)) }
    })
}

/// Stops the sync that runs by itself, if one does, and starts one if the settings ask for
/// it: `sncloud sync --every MINUTES` with the kept direction and folders, its number in `AUTO`.
// shortcut: what it says is thrown away (`sncloud status` keeps the last error); give it a
// file to write to if its history is ever wanted.
fn auto_sync(sys: &System, store: &Store) -> io::Result<Option<Child>> {
    if let Some(old) = sys.read(AUTO).and_then(|number| number.parse().ok()) {
        sys.stop(old, "sncloud");
        let _ = sys.remove(AUTO);
    }
    let Some(minutes) = store.get("sync_every").parse::<u32>().ok().filter(|minutes| *minutes > 0) else { return Ok(None) };
    let args = sync_args(sys, store, &["--every", &minutes.to_string()]);
    let state = store.folder().to_string_lossy().into_owned();
    let child = sys.background("sncloud", &args.iter().map(String::as_str).collect::<Vec<_>>(), &[("XDG_CONFIG_HOME", &state), ("XDG_STATE_HOME", &state)])?;
    sys.write(AUTO, &child.id().to_string())?;
    Ok(Some(child))
}

/// The kept layout of a keyboard, one of those that are offered.
fn layout(store: &Store) -> &'static str {
    LAYOUTS.iter().find(|(_, layout, _)| *layout == store.get("keyboard_layout")).unwrap_or(&LAYOUTS[0]).1
}

/// The lines for sway's configuration that the kept settings ask for.
fn sway(store: &Store) -> String {
    // The panel lies on its side; sway's 270 stands it upright (see `initramfs/desktop`).
    format!("output DPI-1 transform {}\ninput type:keyboard xkb_layout {}\n", if store.get("rotation") == "landscape" { "normal" } else { "270" }, layout(store))
}

/// Hands the screen driver the settings it forgets at every start, and starts the sync that
/// runs by itself. Returns what went wrong.
fn apply(sys: &System, store: &Store) -> Vec<String> {
    let mut wrong = Vec::new();
    for (name, file) in [("redraw_delay", "redraw_delay"), ("dither", "dithering_method")] {
        if let Some(Err(e)) = store.stored(name).map(|value| sys.write(&format!("{EBC}/{file}"), value)) {
            wrong.push(format!("{file}: {e}"));
        }
    }
    // White is what the driver shows by itself. Under the label the page stays.
    let kind = store.get("sleep_picture");
    if kind != "white" {
        let keeps = |()| sys.write(&format!("{EBC}/sleep_keeps_page"), if kind == "text" { "1" } else { "0" });
        if let Err(e) = sleep_picture(store, kind).and_then(|picture| sys.sleep_picture(&picture).and_then(keeps).map_err(|e| e.to_string())) {
            wrong.push(format!("sleep picture: {e}"));
        }
    }
    if let Err(e) = auto_sync(sys, store) {
        wrong.push(format!("automatic sync: {e}"));
    }
    wrong
}

/// What a program said when it failed, for whoever reads this program's errors.
fn log(what: &str, output: &Output) {
    eprintln!("settings: {what}: {}", output.last());
}

impl Settings {
    pub fn new(sys: System, store: Store) -> Self {
        let mut settings = Self {
            sys,
            store,
            page: Page::Wifi,
            items: Vec::new(),
            sheet: 0,
            said: String::new(),
            ask: None,
            fields: Vec::new(),
            focus: 0,
            keyboard: Keyboard::new(),
            job: None,
            facts: Facts::default(),
            answers: mpsc::channel(),
            waiting: 0,
            question: 0,
            answered: 0,
            radio: false,
            air: Vec::new(),
            known: Vec::new(),
            looks: 0,
            asked: 0,
            sent: 0,
            sending: Vec::new(),
            changes: Vec::new(),
            auto: None,
            turns: 1,
            output: "*".into(),
            image: Image::new(1404, 1872),
            hot: Hot::default(),
            pen: None,
            typing: false,
            running: true,
            first: false,
        };
        settings.load();
        settings.ask_system();
        settings
    }

    /// The Wi-Fi page alone, for the first start: there is no desktop yet, and Wi-Fi is what it comes over.
    /// `again` after a download that failed.
    fn first(sys: System, store: Store, again: bool) -> Self {
        let mut settings = Self::new(sys, store);
        settings.first = true;
        if again {
            settings.said = "The download did not finish. Check the network and try again.".into();
        }
        settings.load();
        settings
    }

    /// `settings send FILE...`: opens where these are sent over Bluetooth.
    fn send(sys: System, store: Store, files: &[&str]) -> Self {
        let mut settings = Self::new(sys, store);
        settings.sending = files.iter().map(|file| file.to_string()).collect();
        settings.open(Page::Send);
        settings
    }

    /// Whether Wi-Fi has joined a network and has its address, as last heard.
    fn joined(&self) -> bool {
        self.facts.station.as_deref().and_then(|show| wifi::property(show, "State")).as_deref() == Some("connected")
    }

    /// Asks the system what the page shows, on a thread of its own; `hear` takes the answer.
    fn ask_system(&mut self) {
        if !matches!(self.page, Page::Wifi | Page::Network(_) | Page::Bluetooth | Page::Paired(..) | Page::Send | Page::Time | Page::Cloud | Page::Storage | Page::Battery | Page::Updates) {
            return;
        }
        (self.question, self.waiting) = (self.question + 1, self.waiting + 1);
        let (sys, store, page, answers, number) = (self.sys.clone(), self.store.clone(), self.page.clone(), self.answers.0.clone(), self.question);
        thread::spawn(move || _ = answers.send((number, gather(&sys, &store, &page))));
    }

    /// Takes the answers that have come in. `true` if the page now has something else to show.
    fn hear(&mut self) -> bool {
        let before = self.facts.clone();
        while let Ok((number, facts)) = self.answers.1.try_recv() {
            self.waiting -= 1;
            if number >= self.answered {
                self.answered = number;
                self.facts.take(facts);
            }
        }
        let changed = self.facts != before;
        if changed {
            self.load();
        }
        changed
    }

    /// Asks the system what `page` shows and waits for it: after something was done to the
    /// system here, so that the page is drawn once and right. Answers still out are stale.
    fn look(&mut self, page: &Page) {
        self.question += 1;
        self.answered = self.question;
        self.facts.take(gather(&self.sys, &self.store, page));
    }

    /// Waits for every answer that is out, as time does on the tablet.
    #[cfg(test)]
    fn settle(&mut self) -> bool {
        let mut changed = false;
        while self.waiting > 0 {
            thread::sleep(Duration::from_millis(1));
            changed |= self.hear();
        }
        changed
    }

    /// Keeps a setting, and says so if it could not be kept.
    fn keep(&mut self, name: &str, value: &str) {
        if let Err(e) = self.store.set(name, value) {
            eprintln!("settings: {name} was not kept: {e}");
            self.said = "This could not be saved. Try again.".into();
        }
    }

    fn open(&mut self, page: Page) {
        // What was typed on the page that is left does not stay behind.
        self.fields.iter_mut().for_each(Field::clear);
        let limited = |mut field: Field, limit: usize| {
            field.limit = limit;
            field
        };
        self.fields = match &page {
            Page::Password(_) => vec![limited(Field::secret(), 64)],
            Page::Hidden => vec![limited(Field::new(), 32), limited(Field::secret(), 64)],
            Page::ByHand => vec![limited(Field::numbers("-."), 10), limited(Field::numbers(":."), 5)],
            Page::Login | Page::ReadingLogin => vec![Field::new(), Field::secret()],
            Page::ReadingServer => {
                let mut server = Field::new();
                server.set(self.store.get("kosync_server"));
                vec![server]
            }
            Page::Code => vec![limited(Field::new(), 8)],
            _ => Vec::new(),
        };
        if page == Page::ByHand {
            // The fields begin with the time as it is: asked now only if nobody has yet.
            let (day, time, _) = self.facts.now.clone().unwrap_or_else(|| clock(&self.sys, zones::rule(self.store.get("timezone")), None));
            self.fields[0].set(&day);
            self.fields[1].set(&time);
        }
        (self.page, self.sheet, self.focus, self.keyboard) = (page, 0, 0, Keyboard::new());
        self.load();
        self.ask_system();
        if self.page == Page::Zones {
            // The list opens where its tick is.
            let ticked = self.items.iter().position(|item| matches!(item, Item::Row { tail: Tail::Tick(true), .. })).unwrap_or(0);
            let (width, height) = self.image.size();
            self.sheet = self.layout(width, height).starts.iter().rposition(|&start| start <= ticked).unwrap_or(0);
        }
    }

    /// The pages of the list at the left, each with its icon.
    fn side(&self) -> Vec<(&'static str, Page)> {
        let shown = if self.first { 1 } else { usize::MAX };
        // Until iwd has answered, the radio's device says whether Wi-Fi is on.
        let radio = self.facts.station.as_ref().map_or(self.sys.exists(WLAN), |show| !show.is_empty());
        let (level, state, ..) = self.facts.battery.unwrap_or_default();
        // The battery has a page only where the power chip has a driver.
        let battery = self.sys.exists(BATTERY).then(|| (battery_icon(level, state == "Charging"), Page::Battery));
        let first = [(if radio { "wifi-high" } else { "wifi-slash" }, Page::Wifi), (if self.sys.exists(RADIO) { "bluetooth" } else { "bluetooth-slash" }, Page::Bluetooth), ("device-tablet", Page::Display), ("arrows-down-up", Page::Strips), ("clock", Page::Time), ("cloud", Page::Cloud), ("hard-drive", Page::Storage)];
        first.into_iter().chain(battery).chain([("power", Page::Power), ("info", Page::System)]).take(shown).collect()
    }

    /// Makes the page's items from the kept settings and from what the system said last.
    fn load(&mut self) {
        let upright = self.turns % 2 == 1;
        self.items = match self.page.clone() {
            Page::Wifi => {
                let mut items = self.wifi_items();
                if self.first {
                    let (note, button) = if self.joined() {
                        ("Linux now gets its desktop from the internet, about 110 MB. This happens only once.", ("Download", Act::Download, true))
                    } else {
                        ("Linux gets its desktop from the internet once, about 110 MB. Join a network for it. Without Wi-Fi it can come through a PC on the USB cable.", ("Download through the PC", Act::Download, false))
                    };
                    items.splice(1..1, [Item::Note(note), Item::Buttons(vec![button])]);
                }
                items
            }
            Page::Network(name) => {
                let seen = self.air.iter().find(|network| network.name == name);
                let (known, joined) = (self.known.contains(&name), seen.is_some_and(|network| network.connected));
                let mut items = match seen {
                    Some(network) => vec![info("Signal", network.signal()), info("Security", if network.security == "open" { "None" } else { "Password" })],
                    None => vec![info("Signal", "Out of reach")],
                };
                if let Some(address) = self.facts.station.as_deref().filter(|_| joined).and_then(|show| wifi::property(show, "IPv4 address")) {
                    items.push(info("Address", address));
                }
                let mut buttons = Vec::new();
                match seen {
                    Some(_) if joined => buttons.push(("Disconnect", Act::Disconnect, false)),
                    Some(network) if known || network.security == "open" => buttons.push(("Join", Act::Connect(name.clone()), true)),
                    _ => {}
                }
                if known {
                    buttons.push(("Forget", Act::Forget(name.clone()), false));
                }
                if !buttons.is_empty() {
                    items.push(Item::Buttons(buttons));
                }
                items
            }
            Page::Password(_) => vec![
                Item::Field("Password", 0),
                tap("", "Show password", "", Tail::Switch(!self.fields[0].secret), Act::ShowSecret),
                Item::Buttons(vec![("Join", Act::JoinTyped, true)]),
            ],
            Page::Hidden => vec![
                Item::Field("Name", 0),
                Item::Field("Password", 1),
                tap("", "Show password", "", Tail::Switch(!self.fields[1].secret), Act::ShowSecret),
                Item::Buttons(vec![("Join", Act::JoinHidden, true)]),
            ],
            Page::Bluetooth => self.bluetooth_items(),
            Page::Send => self.send_items(),
            Page::Paired(id, name) => {
                let device = self.devices().iter().find(|device| device.id == id);
                let forget = ("Forget", Act::Unpair(id.clone(), name.clone()), false);
                let connected = device.is_some_and(|device| device.connected);
                let mut items = vec![
                    info("State", device.map_or("Not connected", standing)),
                    Item::Buttons(vec![if connected { ("Disconnect", Act::Release(id), false) } else { ("Connect", Act::Reach(id, name), true) }, forget]),
                ];
                if device.is_some_and(|device| !device.stays() && !connected) {
                    items.insert(1, Item::Note("To turn pages with it, open an app there that acts as a Bluetooth keyboard, then connect."));
                }
                items
            }
            Page::Pairing(_, code, true) => vec![Item::Note("Check that the other device shows the same code."), Item::Code(code), Item::Buttons(vec![("Cancel", Act::StopPairing, false), ("Pair", Act::Same, true)])],
            Page::Pairing(_, code, false) => vec![Item::Note("Type this code on the keyboard, then press Enter there."), Item::Code(code), Item::Buttons(vec![("Cancel", Act::StopPairing, false)])],
            Page::Display => {
                let setting = |file: &str| self.sys.read(&format!("{EBC}/{file}")).and_then(|value| value.parse::<u32>().ok());
                let mut items = vec![
                    Item::Choice("Screen", vec![("Portrait", Act::Turn(false)), ("Landscape", Act::Turn(true))], !upright as usize),
                    tap("", "Refresh the screen", "", Tail::Icon("arrows-clockwise"), Act::Refresh),
                ];
                // Only with the program that reads the tablet's sensor running (it leaves this file).
                if self.sys.exists(TILT) {
                    let on = self.store.get("auto_rotate") == "on";
                    items.insert(1, tap("", "Auto-rotate", "", Tail::Switch(on), Act::AutoRotate(!on)));
                }
                // Another screen driver has neither setting: then they are not offered.
                if let (Some(delay), Some(dither)) = (setting("redraw_delay"), setting("dithering_method")) {
                    let nearest = (0..DELAYS.len()).min_by_key(|&n| DELAYS[n].abs_diff(delay)).unwrap_or(1);
                    items.extend([
                        Item::Heading("Greys"),
                        Item::Choice("Shown", vec![("Sooner", Act::Delay(DELAYS[0])), ("Balanced", Act::Delay(DELAYS[1])), ("Later", Act::Delay(DELAYS[2]))], nearest),
                        Item::Choice("Drawn as", vec![("Pattern", Act::Dither(0)), ("Grain", Act::Dither(1)), ("Fine grain", Act::Dither(2))], dither.min(2) as usize),
                        Item::Note("Black and white show at once; greys follow a moment later."),
                    ]);
                }
                // Only with the program that puts the tablet to sleep running (it leaves this file).
                if self.sys.exists(SLEEPD) {
                    let after = self.store.get("auto_sleep");
                    let options = vec![("Never", Act::AutoSleep("never")), ("After 5 minutes", Act::AutoSleep("5")), ("After 15 minutes", Act::AutoSleep("15"))];
                    items.extend([Item::Heading("Sleep"), Item::Choice("When not used", options, ["5", "15"].iter().position(|minutes| *minutes == after).map_or(0, |n| n + 1))]);
                    let on = self.store.get("awake_plugged") == "on";
                    items.push(tap("", "Stay awake while plugged in", "", Tail::Switch(on), Act::AwakePlugged(!on)));
                }
                let picture = self.store.get("sleep_picture");
                let tick = |label: &str, kind: &'static str| tap("", label, "", Tail::Tick(picture == kind), Act::SleepPicture(kind));
                items.extend([Item::Heading("While asleep"), tick("Blank page", "white"), tick("The page, marked “Sleeping”", "text")]);
                // Offered when the picture is there.
                if picture == "file" || self.store.folder().join("sleep.png").exists() {
                    items.push(tick("Your picture", "file"));
                }
                // For the keyboard on the screen and for real ones.
                let now = LAYOUTS.iter().position(|(_, name, _)| *name == layout(&self.store)).unwrap_or(0);
                items.extend([Item::Heading("Keyboard"), Item::Choice("Layout", LAYOUTS.map(|(name, layout, _)| (name, Act::Layout(layout))).to_vec(), now)]);
                items
            }
            Page::Strips => {
                let mut items = vec![Item::Note("Swipe a finger up or down along a strip beside the screen.")];
                for (program, heading) in strips::PROGRAMS.into_iter().zip(["In a notebook", "In a document"]) {
                    items.push(Item::Heading(heading));
                    items.extend(Strip::ALL.map(|swipe| go(swipe_words(swipe).0, swipe_words(swipe).1, does_words(program, strip_does(&self.store, program, swipe)), Page::Strip(program, swipe))));
                }
                items.push(Item::Buttons(vec![("Set all to default", Act::UsualStrips, false)]));
                items
            }
            Page::Strip(program, swipe) => {
                let now = strip_does(&self.store, program, swipe);
                let mut items = vec![Item::Heading(if program == "reader" { "In a document" } else { "In a notebook" })];
                items.extend(strips::choices(program).iter().map(|&does| tap("", does_words(program, does), "", Tail::Tick(does == now), Act::Strip(program, swipe, does))));
                items.push(Item::Note("Refreshing draws the whole screen anew, which clears the shadows left on it."));
                items
            }
            Page::Time => {
                vec![
                    info("Now", self.facts.now.as_ref().map_or(String::new(), |(_, time, day)| format!("{day}, {time}"))),
                    go("", "Time zone", zones::place(self.store.get("timezone")).0, Page::Zones),
                    tap("", "Set from the network", "", Tail::Icon("arrows-clockwise"), Act::NetworkTime),
                    go("", "Set by hand", "", Page::ByHand),
                    Item::Note("With Wi-Fi on, the tablet sets its clock at every start; a time set by hand lasts until the next restart."),
                    Item::Heading("Calendar"),
                    Item::Choice("Week starts on", WEEKS.map(|(name, day)| (name, Act::Week(day))).to_vec(), WEEKS.iter().position(|(_, day)| *day == self.store.get("week_start")).unwrap_or(0)),
                ]
            }
            Page::Zones => {
                let chosen = self.store.get("timezone");
                let zone = |name: &str| {
                    let (city, region) = zones::place(name);
                    tap("", &city, region, Tail::Tick(name == chosen), Act::Zone(name.to_string()))
                };
                zones::ZONES.iter().map(|(name, _)| zone(name)).collect()
            }
            Page::ByHand => vec![Item::Field("Date", 0), Item::Field("Time", 1), Item::Buttons(vec![("Set", Act::SetTime, true)])],
            Page::Cloud => {
                // Until the cloud program has answered, the account that logged in last stands.
                let (heard, status) = (self.facts.status.is_some(), self.facts.status.as_deref().unwrap_or_default());
                let mut items = match (heard.then(|| value(status, "logged_in") == "yes"), self.store.get("cloud_account")) {
                    (Some(false), _) => vec![go("", "Log in", "Not logged in", Page::Login)],
                    (None, "") => vec![go("", "Log in", "", Page::Login)],
                    (Some(true), "") => vec![info("Supernote Cloud", "Logged in"), tap("", "Log out", "", Tail::Go, Act::Logout)],
                    (_, account) => vec![info("Logged in as", account), tap("", "Log out", "", Tail::Go, Act::Logout)],
                };
                let last = match (value(status, "last_ok").parse::<u64>(), &self.facts.now, &self.facts.last) {
                    (Err(_), ..) => if heard { "Never" } else { "" }.to_string(),
                    (Ok(at), Some((today, ..)), Some((of, last))) if *of == at => when(today, last),
                    _ => String::new(),
                };
                let result = match value(status, "state") {
                    "ok" => counted(status),
                    "login-needed" => "Not logged in".into(),
                    "syncing" => "Syncing…".into(),
                    "failed" | "interrupted" => "Did not finish".into(),
                    _ => String::new(),
                };
                items.extend([Item::Heading("Sync"), info("Last sync", last)]);
                if !result.is_empty() {
                    items.push(info("Result", result));
                }
                let every = self.store.get("sync_every");
                let place = reading_account(&self.store).map_or("Not logged in".into(), |account| account.0);
                items.extend([
                    Item::Buttons(vec![("Sync now", Act::Cloud(false), true), ("Preview", Act::Cloud(true), false)]),
                    Item::Heading("What syncs"),
                    go("", "Folders", self.store.get("sync_folders").split_whitespace().collect::<Vec<_>>().join(", "), Page::Folders),
                    Item::Choice("Direction", vec![("Download only", Act::Direction("download")), ("Both ways", Act::Direction("both"))], (self.store.get("sync_direction") == "both") as usize),
                    Item::Choice("Sync automatically", vec![("Off", Act::Every("off")), ("15 minutes", Act::Every("15")), ("1 hour", Act::Every("60"))], ["15", "60"].iter().position(|minutes| *minutes == every).map_or(0, |n| n + 1)),
                    Item::Heading("Books"),
                    go("", "KOReader sync", place, Page::Reading),
                ]);
                items
            }
            Page::Reading => match reading_account(&self.store) {
                Some((name, server)) => vec![info("Logged in as", name), info("Server", server), tap("", "Log out", "", Tail::Go, Act::Reading(false))],
                None => vec![
                    Item::Note("Books open on the page where KOReader stopped on another device, if both have the same file. New accounts are made in KOReader."),
                    go("", "Log in", "Not logged in", Page::ReadingLogin),
                    go("", "Server", self.store.get("kosync_server"), Page::ReadingServer),
                ],
            },
            Page::Folders => {
                let ticked: Vec<&str> = self.store.get("sync_folders").split_whitespace().collect();
                FOLDERS.into_iter().map(|name| tap("", name, "", Tail::Tick(ticked.contains(&name)), Act::Folder(name))).collect::<Vec<_>>()
            }
            Page::Changes if self.changes.is_empty() => vec![Item::Empty("check-circle", "Nothing would change")],
            Page::Changes => {
                let change = |(kind, name): &(String, String)| {
                    let (icon, word) = match kind.as_str() {
                        "download" => ("download-simple", "Download"),
                        "upload" => ("upload-simple", "Upload"),
                        "conflict" => ("files", "Keep both"),
                        "waiting" => ("cloud-arrow-up", "Waits: changed here too"),
                        "delete-here" => ("trash", "Delete here"),
                        "delete-cloud" => ("trash", "Delete in the cloud"),
                        _ => ("arrow-right", "Move"),
                    };
                    Item::Row { icon, label: name.clone(), value: word.into(), tail: Tail::None, off: false, act: None }
                };
                self.changes.iter().map(change).collect()
            }
            Page::Login => vec![
                Item::Field("E-mail", 0),
                Item::Field("Password", 1),
                tap("", "Show password", "", Tail::Switch(!self.fields[1].secret), Act::ShowSecret),
                Item::Buttons(vec![("Log in", Act::Login, true)]),
            ],
            Page::ReadingLogin => vec![
                Item::Field("Name", 0),
                Item::Field("Password", 1),
                tap("", "Show password", "", Tail::Switch(!self.fields[1].secret), Act::ShowSecret),
                Item::Buttons(vec![("Log in", Act::Reading(true), true)]),
            ],
            Page::ReadingServer => vec![Item::Field("Server", 0), Item::Buttons(vec![("Use", Act::Server, true)])],
            Page::Code => vec![Item::Note("Supernote Cloud sent a code to your e-mail. It is good for two minutes."), Item::Field("Code", 0), Item::Buttons(vec![("Log in", Act::SendCode, true)])],
            Page::Storage => {
                let free = self.facts.disk.map_or(String::new(), |(all, free)| format!("{} of {}", size(free), size(all)));
                let used = |which: usize| self.facts.used.map_or(String::new(), |used| size(used[which].div_ceil(1024)));
                let mut items = vec![info("Free", free), Item::Heading("In use"), info("Notebooks", used(0)), info("Documents", used(1)), info("System", used(2))];
                if let Some(worn) = self.sys.read("/sys/block/mmcblk0/device/life_time").as_deref().and_then(wear) {
                    items.extend([Item::Heading("Storage chip"), info("Wear", worn)]);
                }
                // Offered where its package is on the tablet (nomad/koreader).
                if self.sys.file("/cache/mainline/koreader.sqfs").exists() {
                    let on = self.store.get("documents") == "koreader";
                    items.extend([Item::Heading("Documents"), tap("", "Open with KOReader", "", Tail::Switch(on), Act::Koreader(!on))]);
                }
                items
            }
            Page::Battery => {
                let (level, state, health, limit) = self.facts.battery.unwrap_or_default();
                let mut items: Vec<Item> = level.map(|level| info("Level", format!("{level} %"))).into_iter().collect();
                items.extend((!state.is_empty()).then(|| info("State", state)));
                items.extend(health.map(|health| info("Health", format!("{health} %"))));
                // Offered where the chip's driver can do it.
                if let Some(limit) = limit {
                    items.extend([
                        Item::Heading("Charging"),
                        tap("", "Stop charging at 80 %", "", Tail::Switch(limit < 100), Act::ChargeLimit(if limit < 100 { 100 } else { 80 })),
                        Item::Note("A battery that is not kept full lasts more years. Started into Android, the tablet charges fully."),
                    ]);
                }
                items
            }
            Page::Power => {
                // As the home screen reads it: on until it says off.
                let last = self.store.get("open_last") != "off";
                let mut items = vec![
                    tap("", "Restart", "", Tail::Go, Act::Restart(false)),
                    tap("", "Restart into Android", "", Tail::Go, Act::Restart(true)),
                    Item::Heading("At start"),
                    tap("", "Continue where I left off", "", Tail::Switch(last), Act::OpenLast(!last)),
                ];
                if self.sys.exists(BOOT_MENU) {
                    let waits = [("Off", "0"), ("3 s", "3"), ("5 s", "5"), ("10 s", "10"), ("30 s", "30")];
                    let now = waits.iter().position(|(_, seconds)| *seconds == self.store.get("boot_wait")).unwrap_or(2);
                    items.extend([
                        Item::Heading("Boot menu"),
                        Item::Choice("Wait time", waits.map(|(label, seconds)| (label, Act::BootWait(seconds))).to_vec(), now),
                        Item::Note(if now == 0 { "Linux starts without asking. “Restart into Android” starts Android once." } else { "Then the system that was chosen last starts by itself." }),
                    ]);
                }
                items
            }
            Page::System => {
                let read = |file: &str, before: &str| self.sys.read(file).map_or(String::new(), |text| format!("{before}{}", text.trim_end_matches('\0')));
                vec![
                    info("Tablet", read("/proc/device-tree/model", "")),
                    info("System", read("/etc/alpine-release", "Alpine Linux ")),
                    info("Kernel", read("/proc/sys/kernel/osrelease", "Linux ")),
                    go("", "Updates", "", Page::Updates),
                    go("", "Licences", "", Page::Licences),
                ]
            }
            Page::Updates if self.facts.upgrading == Some(true) || matches!(self.job, Some((Doing::Upgrade, _))) => vec![
                Item::Empty("download-simple", "Installing updates"),
                self.facts.progress.map_or(Item::Progress(0, 1), |(done, of)| Item::Progress(done, of)),
                Item::Note("Leave the tablet on and Wi-Fi connected. You can keep using the tablet."),
            ],
            Page::Updates => {
                let found = self.facts.updates.as_deref().unwrap_or_default();
                let checked = match (self.store.get("updates_checked").parse::<u64>(), &self.facts.now, &self.facts.last) {
                    (Err(_), ..) => "Never".into(),
                    (Ok(at), Some((today, ..)), Some((of, last))) if *of == at => when(today, last),
                    _ => String::new(),
                };
                let mut items = vec![info("Last checked", checked)];
                if self.facts.upgraded == Some(true) {
                    items.extend([Item::Note("Updates were installed. Restart the tablet to use them."), Item::Buttons(vec![("Restart", Act::Restart(false), true)])]);
                }
                let check = ("Check for updates", Act::CheckUpdates, found.is_empty() && self.facts.upgraded != Some(true));
                items.push(Item::Buttons(if found.is_empty() { vec![check] } else { vec![("Update all", Act::Upgrade, true), check] }));
                // Nothing is said of them before it is known.
                if self.facts.updates.is_some() && found.is_empty() {
                    items.push(Item::Empty("check-circle", "No updates"));
                }
                for (heading, ours) in [("Programs", true), ("System", false)] {
                    let mut rows = found.iter().filter(|(name, _)| name.starts_with(OURS) == ours).peekable();
                    items.extend(rows.peek().is_some().then_some(Item::Heading(heading)));
                    items.extend(rows.map(|(name, version)| match name.strip_prefix(OURS) {
                        Some(program) => info(&(program[..1].to_uppercase() + &program[1..]), version),
                        None => info(name, version),
                    }));
                }
                items
            }
            Page::Licences => vec![
                info("Atkinson Hyperlegible Next", "SIL Open Font License 1.1"),
                info("Phosphor Icons", "MIT"),
                info("The tablet’s programs", "Apache-2.0"),
            ],
        };
    }

    fn wifi_items(&mut self) -> Vec<Item> {
        // Until iwd has answered, the radio's device says whether Wi-Fi is on.
        self.radio = self.facts.station.as_ref().map_or(self.sys.exists(WLAN), |show| !show.is_empty());
        let mut items = vec![tap("", "Wi-Fi", "", Tail::Switch(self.radio), Act::WifiPower)];
        if !self.radio {
            (self.air, self.known) = (Vec::new(), Vec::new());
            items.push(Item::Empty("wifi-slash", "Wi-Fi is off"));
            return items;
        }
        // The list is drawn when it is known: an empty one would say that nothing is in reach.
        let (Some(air), Some(known)) = (self.facts.air.clone(), self.facts.known.clone()) else { return items };
        (self.air, self.known) = (air, known);
        let row = |network: &wifi::Network| {
            let (name, known, open, locked) = (network.name.clone(), self.known.contains(&network.name), network.security == "open", network.security == "psk");
            let (value, act) = match () {
                _ if network.connected => ("Connected", Some(Act::Open(Page::Network(name)))),
                _ if known => ("Saved", Some(Act::Open(Page::Network(name)))),
                _ if open => ("", Some(Act::Connect(name))),
                _ if locked => ("", Some(Act::Open(Page::Password(name)))),
                // A company's login, or a kind of lock too old to be safe.
                _ => ("Not supported", None),
            };
            let tail = if network.connected || known { Tail::Go } else if open { Tail::None } else { Tail::Icon("lock-simple") };
            Item::Row { icon: network.icon(), label: network.name.clone(), value: value.into(), tail, off: act.is_none(), act }
        };
        // The one in use first.
        items.extend(self.air.iter().filter(|network| network.connected).map(&row));
        match self.air.iter().filter(|network| !network.connected).count() {
            0 if self.air.is_empty() => items.push(Item::Empty("wifi-slash", "No networks in reach")),
            0 => {}
            _ => items.push(Item::Heading("In reach")),
        }
        items.extend(self.air.iter().filter(|network| !network.connected).map(row));
        items.push(Item::Heading("Other networks"));
        for name in self.known.iter().filter(|name| !self.air.iter().any(|network| network.name == **name)) {
            items.push(go("wifi-slash", name, "Out of reach", Page::Network(name.clone())));
        }
        items.push(go("", "Join a hidden network", "", Page::Hidden));
        items.push(Item::Note("Networks with a company login cannot be joined yet."));
        items
    }

    fn devices(&self) -> &[bluetooth::Device] {
        self.facts.devices.as_deref().unwrap_or_default()
    }

    fn bluetooth_items(&self) -> Vec<Item> {
        let on = self.sys.exists(RADIO);
        let mut items = vec![tap("", "Bluetooth", "", Tail::Switch(on), Act::BluetoothPower)];
        if !on {
            items.push(Item::Empty("bluetooth-slash", "Bluetooth is off"));
            return items;
        }
        // As with the networks: nothing is said of them before it is known.
        let Some(devices) = &self.facts.devices else { return items };
        items.extend(devices.iter().filter(|device| device.paired).map(|device| go(device.icon, &device.name, standing(device), Page::Paired(device.id.clone(), device.name.clone()))));
        if devices.is_empty() {
            items.push(Item::Empty("bluetooth", "No devices yet"));
        } else if devices.iter().any(|device| !device.paired) {
            items.push(Item::Heading("In reach"));
        }
        items.extend(devices.iter().filter(|device| !device.paired).map(|device| tap(device.icon, &device.name, "", Tail::None, Act::Pair(device.id.clone(), device.name.clone()))));
        items.extend([
            Item::Note("To add a device, switch on its pairing mode and search. On a phone or computer, open its Bluetooth settings."),
            Item::Buttons(vec![("Search", Act::Search, true), ("Receive files", Act::Receive, false)]),
        ]);
        items
    }

    fn send_items(&self) -> Vec<Item> {
        let mut items = match &self.sending[..] {
            [file] => vec![info("File", file.rsplit('/').next().unwrap_or(file))],
            files => vec![info("Files", files.len().to_string())],
        };
        if !self.sys.exists(RADIO) {
            items.extend([tap("", "Bluetooth", "", Tail::Switch(false), Act::BluetoothPower), Item::Empty("bluetooth-slash", "Bluetooth is off")]);
            return items;
        }
        let Some(devices) = &self.facts.devices else { return items };
        items.push(Item::Heading("Send to"));
        let takers = items.len();
        items.extend(devices.iter().filter(|device| device.paired && device.files).map(|device| tap(device.icon, &device.name, "", Tail::None, Act::Send(device.id.clone(), device.name.clone()))));
        if items.len() == takers {
            items.extend([Item::Empty("device-mobile", "No device to send to"), Item::Note("Pair a phone or computer under Bluetooth first. An iPhone takes no files over Bluetooth.")]);
        }
        items
    }

    /// The icons at the right of the bar, and what each does.
    fn tools(&self) -> Vec<(&'static str, Act)> {
        if self.page == Page::Wifi && self.radio { vec![("arrows-clockwise", Act::Scan)] } else { Vec::new() }
    }

    /// What is asked before `act` is done, if it is one to ask about: the title, a sentence,
    /// and the button that goes ahead.
    fn sure(act: &Act) -> Option<(String, String, &'static str)> {
        let (title, text, yes) = match act {
            Act::Forget(name) => ("Forget this network?", format!("The tablet will not join “{name}” by itself any more. To join it again you need its password."), "Forget"),
            Act::Unpair(_, name) => ("Forget this device?", format!("“{name}” will not connect any more. To use it again you have to pair it."), "Forget"),
            Act::Logout => ("Log out?", "Your files stay on this tablet. They stop syncing until you log in again.".into(), "Log out"),
            Act::Restart(false) => ("Restart the tablet?", "It switches off and starts again.".into(), "Restart"),
            Act::Reading(false) => ("Log out?", "Your place in books stays on this tablet. Other devices no longer learn of it.".into(), "Log out"),
            Act::Restart(true) => ("Restart into Android?", "The tablet leaves this system and starts the Supernote software.".into(), "Restart"),
            Act::UsualStrips => ("Set all swipes to default?", "What you chose for them is lost.".into(), "Set to default"),
            _ => return None,
        };
        Some((title.into(), text, yes))
    }

    /// What the program in the background is busy with, in words, while it runs.
    fn busy(&self) -> String {
        match &self.job {
            Some((Doing::Join(name), _)) => format!("Joining {name}…"),
            Some((Doing::WifiOn, _)) => "Turning Wi-Fi on…".into(),
            Some((Doing::Bluetooth(true), _)) => "Turning Bluetooth on…".into(),
            Some((Doing::Bluetooth(false), _)) => "Turning Bluetooth off…".into(),
            Some((Doing::Search, _)) => "Looking for devices…".into(),
            Some((Doing::Receive(_, None), _)) if self.ask.is_some() => String::new(),
            Some((Doing::Receive(_, None), _)) => "Waiting for files. Send them from the other device now.".into(),
            Some((Doing::Receive(_, Some(file)), _)) => format!("Receiving “{file}”…"),
            Some((Doing::Send(name), _)) => format!("Sending to {name}…"),
            // The page with the code says what to do.
            Some((Doing::Pair(..), _)) if matches!(self.page, Page::Pairing(..)) => String::new(),
            Some((Doing::Pair(name, _), _)) => format!("Pairing with {name}…"),
            Some((Doing::Reach(name), _)) => format!("Connecting to {name}…"),
            Some((Doing::Clock, _)) => "Setting the clock…".into(),
            // While the code is typed nothing is going on.
            Some((Doing::Login(_), _)) if self.asked > self.sent => String::new(),
            Some((Doing::Login(_) | Doing::Reading(true), _)) => "Logging in…".into(),
            Some((Doing::Logout | Doing::Reading(false), _)) => "Logging out…".into(),
            Some((Doing::Cloud(true), _)) => "Checking…".into(),
            Some((Doing::Cloud(false), _)) => "Syncing…".into(),
            Some((Doing::CheckUpdates, _)) => "Checking for updates…".into(),
            // The page says it.
            Some((Doing::Upgrade, _)) => String::new(),
            None => String::new(),
        }
    }

    /// The one line the page says besides its items.
    fn message(&self) -> String {
        if self.said.is_empty() { self.busy() } else { self.said.clone() }
    }

    /// Takes a program that was started, or says that it did not start.
    fn took(&mut self, doing: Doing, started: io::Result<Job>) {
        match started {
            Ok(job) => self.job = Some((doing, job)),
            Err(e) => {
                eprintln!("settings: a program did not start: {e}");
                self.said = "That did not start. Try again.".into();
            }
        }
    }

    /// Stops the sync that runs by itself and starts it anew, as the settings now ask.
    fn auto(&mut self) {
        match auto_sync(&self.sys, &self.store) {
            Ok(new) => {
                if let Some(mut old) = std::mem::replace(&mut self.auto, new) {
                    // Ours, so it can be waited for: it leaves nothing behind.
                    let _ = old.kill();
                    let _ = old.wait();
                }
            }
            Err(e) => {
                eprintln!("settings: the automatic sync did not start: {e}");
                self.said = "Automatic sync did not start. Try again.".into();
            }
        }
    }

    /// Joins a network; `password` is the field that holds one, if one is needed. The password
    /// is handed to iwctl, which hands it to iwd, and the field is wiped.
    // shortcut: for the moment iwctl runs, the password is among its arguments, which other
    // programs of the same user could read; everything here runs as root on a tablet with one
    // user. Hand it over through iwd's D-Bus agent when that changes.
    fn join(&mut self, name: &str, password: Option<usize>, hidden: bool) {
        let typed = password.map_or("", |number| self.fields[number].text());
        let verb = if hidden { "connect-hidden" } else { "connect" };
        if name.is_empty() || name.starts_with('-') {
            self.said = "Type the network’s name.".into();
        } else if password.is_some() && !(8..=64).contains(&typed.len()) && !(hidden && typed.is_empty()) {
            self.said = "A Wi-Fi password has 8 to 63 characters.".into();
        } else {
            let args = if typed.is_empty() { vec!["--dont-ask", "station", "wlan0", verb, name] } else { vec!["--passphrase", typed, "station", "wlan0", verb, name] };
            let started = self.sys.start("iwctl", &args, &[], &[], Duration::from_secs(45));
            self.took(Doing::Join(name.to_string()), started);
            self.open(Page::Wifi);
        }
    }

    /// Does what a touch asked for, after the question if `sure` has one for it.
    fn act(&mut self, act: Act) {
        // A search, or the wait for files, is over when something else is asked for.
        if matches!(act, Act::BluetoothPower | Act::Search | Act::Receive | Act::Pair(..) | Act::Reach(..)) && matches!(self.job, Some((Doing::Search | Doing::Receive(_, None), _))) {
            self.leave();
        }
        let starts = matches!(act, Act::BluetoothPower | Act::Search | Act::Pair(..) | Act::Reach(..) | Act::Receive | Act::Send(..) | Act::WifiPower | Act::Connect(_) | Act::JoinTyped | Act::JoinHidden | Act::NetworkTime | Act::Login | Act::Logout | Act::Reading(_) | Act::Cloud(_) | Act::CheckUpdates | Act::Upgrade);
        if starts && self.job.is_some() {
            self.said = "Still busy. Try again in a moment.".into();
            return;
        }
        match act {
            Act::Open(page) => return self.open(page),
            Act::WifiPower if self.radio => {
                let off = self.sys.run("iwctl", &["device", "wlan0", "set-property", "Powered", "off"]);
                if !off.ok {
                    log("Wi-Fi did not switch off", &off);
                    self.said = "Wi-Fi did not turn off. Try again.".into();
                }
                self.keep("wifi", "off");
                self.look(&Page::Wifi);
            }
            Act::WifiPower => {
                self.keep("wifi", "on");
                // The system's own script: the chip's driver, then iwd. It does nothing twice.
                let started = self.sys.start("wifi", &[], &[], &[], Duration::from_secs(30));
                self.took(Doing::WifiOn, started);
            }
            Act::Scan => {
                let scan = self.sys.run("iwctl", &["station", "wlan0", "scan"]);
                self.looks = 2;
                // A search that is already running is refused: the list is looked at again all the same.
                self.said = "Looking for networks…".into();
                if !scan.ok {
                    log("no search for networks", &scan);
                }
            }
            Act::Connect(name) => return self.join(&name, None, false),
            Act::JoinTyped => {
                if let Page::Password(name) = self.page.clone() {
                    return self.join(&name, Some(0), false);
                }
            }
            Act::JoinHidden => {
                let name = self.fields[0].text().to_string();
                return self.join(&name, Some(1), true);
            }
            Act::Disconnect => {
                let left = self.sys.run("iwctl", &["station", "wlan0", "disconnect"]);
                if !left.ok {
                    log("not disconnected", &left);
                    self.said = "Could not disconnect. Try again.".into();
                }
                self.look(&Page::Wifi);
                return self.open(Page::Wifi);
            }
            Act::Forget(name) => {
                let forgot = self.sys.run("iwctl", &["known-networks", &name, "forget"]);
                if !forgot.ok {
                    log("not forgotten", &forgot);
                    self.said = "The network could not be forgotten. Try again.".into();
                }
                self.look(&Page::Wifi);
                return self.open(Page::Wifi);
            }
            Act::BluetoothPower => {
                let on = !self.sys.exists(RADIO);
                // "on" is kept once it is on: see `bluetooth_power`.
                if !on {
                    self.keep("bluetooth", "off");
                }
                // The system's own script: the chip's driver, then BlueZ. It does nothing twice.
                let started = self.sys.start("bluetooth", if on { &[] } else { &["off"] }, &[], &[], BLUETOOTH);
                self.took(Doing::Bluetooth(on), started);
            }
            Act::Search => self.bluetooth(&["search"], 40, Doing::Search),
            // Time to find the keys of a keyboard, or to compare a code: BlueZ gives up by itself after a minute without an answer.
            Act::Pair(id, name) => self.bluetooth(&["pair", &id], 120, Doing::Pair(name, false)),
            Act::Reach(id, name) => self.bluetooth(&["connect", &id], 30, Doing::Reach(name)),
            Act::Release(id) => {
                let left = self.sys.run("settings", &["bluetooth", "disconnect", &id]);
                if !left.ok {
                    log("not disconnected", &left);
                    self.said = "Could not disconnect. Try again.".into();
                }
                self.look(&Page::Bluetooth);
                return self.open(Page::Bluetooth);
            }
            Act::Unpair(id, _) => {
                let forgot = self.sys.run("settings", &["bluetooth", "forget", &id]);
                if !forgot.ok {
                    log("not forgotten", &forgot);
                    self.said = "The device could not be forgotten. Try again.".into();
                }
                self.look(&Page::Bluetooth);
                return self.open(Page::Bluetooth);
            }
            Act::StopPairing => {
                self.leave();
                return self.open(Page::Bluetooth);
            }
            Act::Same => {
                if let Some((Doing::Pair(_, compared), job)) = &mut self.job {
                    *compared = true;
                    job.send("yes");
                }
                return self.open(Page::Bluetooth);
            }
            // As long as the page is open; the time is only there so that it ends at all.
            Act::Receive => self.bluetooth(&["receive"], 3600, Doing::Receive(0, None)),
            Act::Take(number, name) => {
                if let Some((Doing::Receive(_, file), job)) = &mut self.job {
                    *file = Some(name);
                    job.send(&format!("yes {number}"));
                }
            }
            Act::Send(id, name) => {
                let files = std::mem::take(&mut self.sending);
                self.bluetooth(&[&["send", &id][..], &files.iter().map(String::as_str).collect::<Vec<_>>()].concat(), 3600, Doing::Send(name));
                self.sending = files;
            }
            Act::Layout(name) => {
                self.keep("keyboard_layout", name);
                let set = self.sys.run("swaymsg", &["input", "type:keyboard", "xkb_layout", name]);
                if !set.ok {
                    log("the keyboard's layout was not set", &set);
                    self.said = "The layout holds from the next restart.".into();
                }
            }
            Act::ShowSecret => {
                // The one field of the page that hides what is typed.
                if let Some(field) = self.fields.last_mut() {
                    field.secret ^= true;
                }
            }
            Act::Refresh => {
                if let Err(e) = self.sys.refresh() {
                    eprintln!("settings: the screen driver did not take the request: {e}");
                    self.said = "The screen did not refresh. Try again.".into();
                }
            }
            Act::Delay(frames) => self.set_driver("redraw_delay", &format!("{EBC}/redraw_delay"), frames as u64),
            Act::Dither(pattern) => self.set_driver("dither", &format!("{EBC}/dithering_method"), pattern as u64),
            Act::AutoRotate(on) => self.keep("auto_rotate", if on { "on" } else { "off" }),
            Act::AutoSleep(minutes) => self.keep("auto_sleep", minutes),
            Act::AwakePlugged(on) => self.keep("awake_plugged", if on { "on" } else { "off" }),
            Act::BootWait(seconds) => self.keep("boot_wait", seconds),
            Act::Koreader(on) => self.keep("documents", if on { "koreader" } else { "reader" }),
            Act::Week(day) => self.keep("week_start", day),
            Act::OpenLast(on) => self.keep("open_last", if on { "on" } else { "off" }),
            Act::ChargeLimit(percent) => {
                // The chip forgets it at every restart: the system's start reads the kept one and writes it again.
                self.set_driver("charge_limit", &format!("{BATTERY}/charge_control_end_threshold"), percent);
                self.look(&Page::Battery);
            }
            Act::Turn(lying) if lying == (self.turns % 2 == 1) => {
                let (to, name) = if lying { ("normal", "landscape") } else { ("270", "portrait") };
                let turned = self.sys.run("swaymsg", &["output", &self.output, "transform", to]);
                if turned.ok {
                    self.keep("rotation", name);
                } else {
                    log("the screen was not turned", &turned);
                    self.said = "The screen did not turn. Try again.".into();
                }
            }
            Act::Turn(_) => {}
            Act::SleepPicture(kind) => match sleep_picture(&self.store, kind) {
                Ok(picture) => {
                    // Kept even if the driver refuses it now: `settings apply` hands it over at every start.
                    self.keep("sleep_picture", kind);
                    let keeps = |()| self.sys.write(&format!("{EBC}/sleep_keeps_page"), if kind == "text" { "1" } else { "0" });
                    if let Err(e) = self.sys.sleep_picture(&picture).and_then(keeps) {
                        eprintln!("settings: the screen driver did not take the sleep picture: {e}");
                        self.said = "The screen did not take the picture. It is tried again at the next restart.".into();
                    }
                }
                Err(e) => {
                    eprintln!("settings: {e}");
                    self.said = "Your picture cannot be read. It has to be a PNG picture.".into();
                }
            },
            Act::NetworkTime => {
                // As the system's start does it: one question to the time servers, then set.
                let started = self.sys.start("ntpd", &["-n", "-q", "-p", "pool.ntp.org"], &[], &[], Duration::from_secs(20));
                self.took(Doing::Clock, started);
            }
            Act::Zone(name) => {
                self.keep("timezone", &name);
                self.look(&Page::Time);
                return self.open(Page::Time);
            }
            Act::SetTime => match date_time(&format!("{} {}", numbers(self.fields[0].text(), "-"), numbers(self.fields[1].text(), ":"))) {
                Some(time) => {
                    let set = self.sys.run_with("date", &["-s", &time], &[("TZ", zones::rule(self.store.get("timezone")))]);
                    if set.ok {
                        self.look(&Page::Time);
                        self.open(Page::Time);
                        self.said = "The clock is set.".into();
                        return;
                    }
                    log("the clock was not set", &set);
                    self.said = "The clock could not be set. Try again.".into();
                }
                None => self.said = "Write the date like 2026-12-25 and the time like 14:30.".into(),
            },
            Act::Download => self.running = false,
            Act::CheckUpdates => {
                let started = self.sys.start("apk", &["update"], &[], &[], Duration::from_secs(120));
                self.took(Doing::CheckUpdates, started);
            }
            Act::Upgrade => {
                // A script of its own, which goes on when this program is left.
                let started = self.sys.start("upgrade", &[], &[], &[], Duration::from_secs(1800));
                self.facts.progress = None;
                self.took(Doing::Upgrade, started);
            }
            Act::Restart(android) => self.said = power::go_down(&self.sys, if android { &["android"] } else { &[] }).into(),
            Act::Login => {
                let account = self.fields[0].text().trim().to_string();
                if account.is_empty() || self.fields[1].text().is_empty() {
                    self.said = "Type your e-mail and your password.".into();
                } else {
                    // The cloud program reads the account and the password as two lines, and
                    // answers "ok", "error ..." or "code": then it wants the e-mailed code as
                    // the next line. Nothing of this is among its arguments, and the password
                    // is not kept here.
                    let started = cloud(&self.sys, &self.store, &["login", "--stdin"], &[&account, self.fields[1].text()], 300);
                    self.took(Doing::Login(account), started);
                    self.fields[1].clear();
                    (self.asked, self.sent) = (0, 0);
                }
            }
            Act::SendCode => {
                if let Some((Doing::Login(_), job)) = &mut self.job {
                    if job.send(self.fields[0].text().trim()) {
                        self.sent += 1;
                    }
                    self.fields[0].clear();
                }
            }
            Act::Logout => {
                let out = cloud(&self.sys, &self.store, &["logout"], &[], 4);
                self.took(Doing::Logout, out);
            }
            Act::Server => {
                let server = self.fields[0].text().trim().to_string();
                self.keep("kosync_server", if server.is_empty() { store::default("kosync_server") } else { &server });
                self.open(Page::Reading);
            }
            // The server, the name and the password are three lines for it, not arguments; the
            // answer is what to say.
            Act::Reading(true) => {
                let started = reading(&self.sys, &self.store, &["sync", "login", "--stdin"], &[self.store.get("kosync_server"), self.fields[0].text(), self.fields[1].text()]);
                self.took(Doing::Reading(true), started);
                self.fields[1].clear();
            }
            Act::Reading(false) => {
                let out = reading(&self.sys, &self.store, &["sync", "logout"], &[]);
                self.took(Doing::Reading(false), out);
            }
            Act::Direction(to) => {
                self.keep("sync_direction", to);
                self.auto();
            }
            Act::Every(minutes) => {
                self.keep("sync_every", minutes);
                self.auto();
            }
            Act::Folder(name) => {
                let mut ticked: Vec<&str> = self.store.get("sync_folders").split_whitespace().collect();
                match ticked.iter().position(|folder| *folder == name) {
                    // With none named the cloud program would sync them all.
                    Some(_) if ticked.len() == 1 => self.said = "One folder has to stay ticked.".into(),
                    Some(at) => _ = ticked.remove(at),
                    None => ticked.push(name),
                }
                let ticked = ticked.join(" ");
                if ticked != self.store.get("sync_folders") {
                    self.keep("sync_folders", &ticked);
                    self.auto();
                }
            }
            Act::Cloud(_) if self.facts.status.as_deref().is_some_and(|status| value(status, "logged_in") != "yes") => self.said = "Log in to sync.".into(),
            Act::Strip(program, swipe, does) => {
                // The programs read the file at every swipe: kept is done.
                self.keep(&strips::setting(program, swipe), does.word());
                return self.open(Page::Strips);
            }
            Act::UsualStrips => {
                // No line is the usual, also one that a later version of a program changes.
                let names: Vec<String> = strips::PROGRAMS.iter().flat_map(|program| Strip::ALL.map(|swipe| strips::setting(program, swipe))).collect();
                if let Err(e) = self.store.forget(&names) {
                    eprintln!("settings: the side strips were not put back: {e}");
                    self.said = "This could not be saved. Try again.".into();
                }
            }
            Act::Cloud(dry) => {
                let args = sync_args(&self.sys, &self.store, if dry { &["--dry-run"] } else { &[] });
                let started = cloud(&self.sys, &self.store, &args.iter().map(String::as_str).collect::<Vec<_>>(), &[], 900);
                self.took(Doing::Cloud(dry), started);
            }
        }
        self.load();
    }

    /// Runs one of the Bluetooth commands in the background, for that many seconds at most.
    fn bluetooth(&mut self, args: &[&str], seconds: u64, doing: Doing) {
        let started = self.sys.start("settings", &[&["bluetooth"], args].concat(), &[], &[], Duration::from_secs(seconds));
        self.took(doing, started);
    }

    /// Writes one of a driver's settings to its file and keeps it for the next start.
    fn set_driver(&mut self, name: &str, file: &str, value: u64) {
        match self.sys.write(file, &value.to_string()) {
            Ok(()) => self.keep(name, &value.to_string()),
            Err(e) => {
                eprintln!("settings: the driver did not take {file}: {e}");
                self.said = "This could not be changed. Try again.".into();
            }
        }
    }

    /// The program in the background has ended.
    fn finished(&mut self, doing: Doing, output: Output) {
        if !output.ok {
            log("a program failed", &output);
        }
        if matches!(doing, Doing::Receive(..)) {
            self.ask.take_if(|(_, act)| matches!(act, Act::Take(..)));
        }
        // After a sync the cloud's state is looked at for what to say; after anything else,
        // the page that is shown at the end.
        let synced = matches!(doing, Doing::Cloud(false));
        let said: String = match (doing, output.ok) {
            (Doing::Join(name), true) => {
                // Its address may take a moment longer.
                self.looks = 2;
                format!("Joined {name}.")
            }
            (Doing::Join(name), false) => format!("Could not join {name}. Check the password, or move closer and try again."),
            (Doing::WifiOn, ok) => {
                let on = self.sys.run("iwctl", &["device", "wlan0", "set-property", "Powered", "on"]);
                self.looks = 2;
                if ok && on.ok { String::new() } else { "Wi-Fi did not turn on. Try again.".into() }
            }
            (Doing::Bluetooth(true), true) => {
                self.keep("bluetooth", "on");
                String::new()
            }
            (Doing::Bluetooth(on), ok) => match (ok, on) {
                (true, _) => String::new(),
                (_, true) => "Bluetooth did not turn on. Try again.".into(),
                _ => "Bluetooth did not turn off. Try again.".into(),
            },
            // What it found is on the page.
            (Doing::Search, true) => String::new(),
            (Doing::Search, false) => "The search did not start. Try again.".into(),
            (Doing::Pair(name, _), ok) => {
                if matches!(self.page, Page::Pairing(..)) {
                    self.open(Page::Bluetooth);
                }
                if ok { format!("Paired with {name}.") } else { format!("Could not pair with {name}. Switch on its pairing mode and try again.") }
            }
            (Doing::Reach(_), true) => String::new(),
            (Doing::Reach(name), false) => format!("Could not connect to {name}. Check that it is on and nearby, then try again."),
            // It was waiting, and its hour is over.
            (Doing::Receive(1.., None), _) => String::new(),
            (Doing::Receive(_, Some(file)), _) => format!("“{file}” did not arrive. Send it again."),
            (Doing::Receive(0, None), _) => "Files cannot be received. Turn Bluetooth off and on, then try again.".into(),
            (Doing::Send(name), true) => format!("Sent to {name}."),
            (Doing::Send(name), false) => format!("Could not send to {name}. Check that it is nearby, accept the file there and try again."),
            (Doing::Clock, true) => "The clock is set.".into(),
            (Doing::Clock, false) => NO_CONNECTION.into(),
            (Doing::Login(account), true) => {
                self.keep("cloud_account", &account);
                self.auto();
                self.open(Page::Cloud);
                "Logged in.".into()
            }
            (Doing::Login(_), false) => {
                if self.page == Page::Code {
                    self.open(Page::Login);
                }
                if online(&self.sys) { "Could not log in. Check the e-mail and the password.".into() } else { NO_CONNECTION.into() }
            }
            (Doing::Logout, true) => {
                self.keep("cloud_account", "");
                self.auto();
                "Logged out.".into()
            }
            (Doing::Logout | Doing::Reading(false), false) => "Could not log out. Try again.".into(),
            (Doing::Reading(on), true) => {
                self.open(Page::Reading);
                if on { "Logged in." } else { "Logged out." }.into()
            }
            // The reader says what is wrong in whole sentences; anything else is not for people.
            (Doing::Reading(true), false) => output.text.lines().last().filter(|said| said.ends_with('.')).unwrap_or("Could not log in. Try again later.").to_string(),
            (Doing::CheckUpdates, true) => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |now| now.as_secs());
                self.keep("updates_checked", &now.to_string());
                String::new()
            }
            // What it installed is used after a restart, as the page says.
            (Doing::Upgrade, true) => String::new(),
            (Doing::CheckUpdates | Doing::Upgrade, false) if !online(&self.sys) => NO_CONNECTION.into(),
            (Doing::CheckUpdates, false) => "Could not check for updates. Try again later.".into(),
            (Doing::Upgrade, false) => "The updates could not be installed. Try again later.".into(),
            (Doing::Cloud(true), true) => {
                // "download Note/Work/Plan.note": what it would do, and the file's name. Folders
                // made or removed along the way are not listed.
                let change = |line: &str| {
                    let (kind, path) = line.split_once(' ')?;
                    let listed = ["download", "upload", "conflict", "waiting", "delete-here", "delete-cloud", "move-here", "move-cloud"].contains(&kind);
                    listed.then(|| (kind.to_string(), path.rsplit('/').next().unwrap_or(path).to_string()))
                };
                self.changes = system::plain(&output.text).lines().filter_map(change).collect();
                self.open(Page::Changes);
                String::new()
            }
            (Doing::Cloud(true), false) => (if online(&self.sys) { "Could not check. Try again later." } else { NO_CONNECTION }).into(),
            (Doing::Cloud(false), _) => match (self.look(&Page::Cloud), outcome(&self.sys, self.facts.status.as_deref().unwrap_or_default(), &output).0).1.as_str() {
                "Not logged in" => "The cloud asks for a new login. Log out and log in again.".into(),
                "Already syncing" => "A sync is already running.".into(),
                "No connection" => NO_CONNECTION.into(),
                "Sync did not finish" => "Sync did not finish. Try again later.".into(),
                done => format!("{done}."),
            },
        };
        if !synced {
            self.look(&self.page.clone());
        }
        self.load();
        self.said = said;
    }

    /// Where everything is in a window of that size.
    fn layout(&self, width: i32, height: i32) -> Layout {
        let keys = (!self.fields.is_empty()).then(|| Rect::new(0, height - KEYS, width, KEYS));
        // The keyboard ends a page by itself; the screen's edge wants some white before it.
        let foot = keys.map_or(height - 32, |keys| keys.y);
        let (pane, room) = (width - SIDE, foot - kit::BAR);
        // The sheets for columns that wide, `beside` of them shown at a time: each begins with
        // the first item that did not fit on the one before. A group that fits on a sheet goes
        // to the next one whole, under its heading, and no heading is left at the foot of a
        // sheet with less than two of its own under it.
        // Columns beside each other share the white between them.
        let wide = |beside: usize| (pane + (beside as i32 - 1) * MARGIN) / beside as i32;
        let flow = |beside: usize| {
            let heights: Vec<i32> = self.items.iter().map(|item| item.height(wide(beside), keys.is_some() && height < 1600)).collect();
            let sheets = |room: i32| {
                let heading = |at: &usize| matches!(self.items[*at], Item::Heading(_));
                let (mut starts, mut used, mut at) = (vec![0], 0, 0);
                while at < heights.len() {
                    let start = starts[starts.len() - 1];
                    if used + heights[at] > room && at > start {
                        let fits = |from: &usize| heights[*from..(from + 1..heights.len()).find(heading).unwrap_or(heights.len())].iter().sum::<i32>() <= room;
                        at = (start + 1..at).rev().find(heading).filter(fits).or((start + 1..at).rev().take(2).find(heading)).unwrap_or(at);
                        starts.push(at);
                        used = 0;
                    } else {
                        used += heights[at];
                        at += 1;
                    }
                }
                starts
            };
            let starts = sheets(room);
            let paged = starts.len() > beside;
            (if paged { sheets(room - PAGER) } else { starts }, paged, heights)
        };
        // The lying screen is short and wide: a page too long for it goes on beside itself
        // before it asks for a second sheet. The keyboard leaves room for one column only.
        let (mut beside, (mut starts, mut paged, mut heights)) = (1, flow(1));
        if paged && width > height && keys.is_none() {
            (beside, (starts, paged, heights)) = (2, flow(2));
        }
        let pager = paged.then(|| Rect::new(SIDE + (pane - 520) / 2, foot - PAGER + 32, 520, 100));
        let sheet = self.sheet.min(starts.len() - 1) / beside * beside;
        let mut places = Vec::new();
        for (column, shown) in (sheet..starts.len().min(sheet + beside)).enumerate() {
            let (x, mut y) = (SIDE + (wide(beside) - MARGIN) * column as i32, kit::BAR);
            for number in starts[shown]..starts.get(shown + 1).copied().unwrap_or(heights.len()) {
                places.push((number, Rect::new(x, y, wide(beside), heights[number])));
                y += heights[number];
            }
        }
        // The list at the left, whole on a lying screen too, as far as the keyboard leaves it.
        let pages = self.side().len() as i32;
        let row = kit::ROW.min((height - 32 - kit::BAR) / pages);
        let side = (0..pages).map(|n| Rect::new(0, kit::BAR + n * row, SIDE - kit::RULE, row)).take_while(|row| row.y + row.h <= foot).collect();
        Layout { places, starts, sheet, beside, side, keys, pager }
    }

    /// What does not go on without its page: a login that waits for its code, a search, a pairing, a wait for files
    /// (but one that is on its way still comes).
    fn leave(&mut self) {
        if matches!(self.job, Some((Doing::Login(_) | Doing::Search | Doing::Pair(..) | Doing::Receive(_, None) | Doing::Send(_), _))) {
            self.job.take().into_iter().for_each(|(_, job)| job.stop());
        }
    }

    /// A question was answered with no. Only one of them waits to hear that.
    fn let_be(&mut self, act: Act) {
        if let (Act::Take(number, _), Some((_, job))) = (act, &mut self.job) {
            job.send(&format!("no {number}"));
        }
    }

    /// One more line of what `settings bluetooth receive` says.
    fn hear_of_file(&mut self, line: &str, file: &mut Option<String>) {
        match line.splitn(5, '\t').collect::<Vec<_>>()[..] {
            ["ask", number, size, who, name] => {
                let size = size.parse().ok().filter(|size| *size > 0).map_or(String::new(), |size: u64| format!(", {}", self::size(size.div_ceil(1024))));
                self.said.clear();
                self.ask = Some((("Receive this file?".into(), format!("“{name}” from {who}{size}."), "Receive"), Act::Take(number.into(), name.into())));
            }
            ["got", folder, name] => (*file, self.said) = (None, format!("Received “{name}”. It is in {folder}.")),
            ["lost", name] => {
                self.ask.take_if(|(_, act)| matches!(act, Act::Take(..)));
                (*file, self.said) = (None, format!("“{name}” did not arrive. Send it again."));
            }
            _ => {}
        }
    }

    /// A finger or the pen's tip tapped at `at` in a window of that size.
    fn tapped(&mut self, width: i32, height: i32, at: (i32, i32)) {
        // A question takes every touch: its last button goes ahead, anything else lets it be.
        if let Some((_, act)) = self.ask.take() {
            if self.hot.ask.last().is_some_and(|yes| yes.contains(at)) { self.act(act) } else { self.let_be(act) }
            return;
        }
        self.said.clear();
        let layout = self.layout(width, height);
        let back = self.hot.back.is_some_and(|back| back.contains(at));
        let act = if let Some(row) = layout.side.iter().position(|row| row.contains(at)).filter(|_| !back) {
            self.leave();
            self.open(self.side().swap_remove(row).1);
            None
        } else if back {
            self.go_back();
            None
        } else if let Some(tool) = self.hot.tools.iter().position(|tool| tool.contains(at)) {
            self.tools().into_iter().nth(tool).map(|(_, act)| act)
        } else if let Some(pager) = layout.pager.filter(|pager| pager.contains(at)) {
            // Its left half goes back, its right half on.
            self.turn(&layout, at.0 >= pager.x + pager.w / 2);
            None
        } else if let Some(&(number, place)) = layout.places.iter().find(|(_, place)| place.contains(at)) {
            match &self.items[number] {
                Item::Row { act, .. } => act.clone(),
                Item::Field(_, field) => {
                    self.focus = *field;
                    self.fields[*field].touch(Item::frame(place), at);
                    None
                }
                item => item.parts(place).into_iter().find(|(part, _)| part.contains(at)).map(|(_, act)| act.clone()),
            }
        } else {
            None
        };
        match act.map(|act| (Self::sure(&act), act)) {
            Some((Some(question), act)) => self.ask = Some((question, act)),
            Some((None, act)) => self.act(act),
            None => {}
        }
    }

    /// To the page this one belongs to; from one of the list at the left, out of Settings.
    fn go_back(&mut self) {
        self.leave();
        match self.page.back() {
            Some(page) => self.open(page),
            // Without a desktop there is nothing behind this page but the other system.
            None if self.first => self.ask = Self::sure(&Act::Restart(true)).map(|question| (question, Act::Restart(true))),
            None => self.running = false,
        }
    }

    /// Turns the sheets of a long page.
    fn turn(&mut self, layout: &Layout, on: bool) {
        self.sheet = if on { layout.sheet + layout.beside } else { layout.sheet.saturating_sub(layout.beside) };
    }

    /// A key for the field that is typed in, from the keyboard on the screen or a real one.
    fn key(&mut self, key: Key) {
        self.said.clear();
        match key {
            // Enter goes to the next field, and from the last one does what the page is for.
            Key::Enter if self.focus + 1 < self.fields.len() => self.focus += 1,
            Key::Enter => {
                let main = self.items.iter().find_map(|item| match item {
                    Item::Buttons(buttons) => buttons.iter().find(|button| button.2).map(|button| button.1.clone()),
                    _ => None,
                });
                main.into_iter().for_each(|act| self.act(act));
            }
            key => _ = self.fields[self.focus].key(key),
        }
    }

    /// Draws the page; returns what of it answers to a finger besides its items.
    fn paint(&self, canvas: &mut Canvas) -> Hot {
        let (width, height) = (canvas.width(), canvas.height());
        let (layout, message) = (self.layout(width, height), self.message());
        canvas.fill(Rect::new(0, 0, width, height), WHITE);
        let tools: Vec<&str> = self.tools().iter().map(|tool| tool.0).collect();
        // The corner closes from a page of the list and goes back from one under it; the
        // page's name stands over the page.
        let top = self.page.top();
        let bar = kit::bar(canvas, "", if self.page == top { "x" } else { "caret-left" }, &tools);
        let title = Rect::new(SIDE + MARGIN, 0, bar.right.first().map_or(width - MARGIN, |tool| tool.x) - SIDE - MARGIN, kit::BAR - kit::RULE);
        canvas.label(title, &self.page.title(), TITLE, BLACK, Align::Left);
        canvas.fill(Rect::new(SIDE - kit::RULE, kit::BAR, kit::RULE, height - kit::BAR), BLACK);
        for ((icon, page), row) in self.side().iter().zip(&layout.side) {
            // As `kit::row`, with less white at its sides: the list is narrow.
            // The chosen one is a plain black box: no hairline in it, and the one over it under it.
            let ink = if *page == top { WHITE } else { BLACK };
            if *page == top {
                canvas.fill(Rect::new(row.x, row.y - kit::RULE, row.w, row.h + kit::RULE), BLACK);
            } else {
                canvas.fill(Rect::new(row.x + 40, row.y + row.h - kit::RULE, row.w - 64, kit::RULE), BLACK);
            }
            canvas.icon(Rect::new(row.x + 40, row.y, kit::ICON, row.h), icon, kit::ICON, ink);
            canvas.label(Rect::new(row.x + 120, row.y, row.w - 144, row.h), &page.title(), BODY, ink, Align::Left);
        }
        for &(number, place) in &layout.places {
            match &self.items[number] {
                Item::Row { icon, label, value, tail, off, .. } => kit::row(canvas, place, &kit::Row { icon, label, value, tail: *tail, off: *off, chosen: false }),
                // As `kit::heading` and `kit::note`, in the item's own column.
                Item::Heading(text) => {
                    canvas.label(Rect::new(place.x + MARGIN, place.y + kit::HEADING - 60, place.w - 2 * MARGIN, 52), text, HEAD, BLACK, Align::Left);
                    canvas.fill(Rect::new(place.x + MARGIN, place.y + kit::HEADING - kit::EDGE, place.w - 2 * MARGIN, kit::EDGE), BLACK);
                }
                Item::Note(text) => _ = canvas.lines(Rect::new(place.x + MARGIN, place.y + 28, (place.w - 2 * MARGIN).min(COLUMN), 0), text, SMALL, BLACK),
                Item::Field(label, field) => {
                    let frame = Item::frame(place);
                    canvas.text(label, frame.x, frame.y - 18 - HEAD.cap(), HEAD, BLACK);
                    self.fields[*field].draw(canvas, frame, *field == self.focus);
                }
                Item::Choice(label, options, chosen) => {
                    let (frame, labels) = (Item::frame(place), options.iter().map(|option| option.0).collect::<Vec<_>>());
                    canvas.text(label, frame.x, frame.y - 18 - HEAD.cap(), HEAD, BLACK);
                    let fits = labels.iter().all(|label| BODY.width(label) <= frame.w / labels.len() as i32 - 24);
                    kit::choice(canvas, frame, &labels, *chosen, if fits { BODY } else { SMALL });
                }
                item @ Item::Buttons(buttons) => {
                    let parts = item.parts(place);
                    for ((label, _, main), (part, _)) in buttons.iter().zip(&parts) {
                        kit::button(canvas, *part, label, if *main { Look::Main } else { Look::Plain });
                    }
                    // With the keyboard up there is no foot for a notice: the line stands beside the button.
                    if let (Some(_), Some((last, _))) = (layout.keys, parts.last()) {
                        let (x, lines) = (last.x + last.w + 40, SMALL.wrap(&message, width - MARGIN - last.x - last.w - 40));
                        canvas.lines(Rect::new(x, last.y + (last.h - SMALL.cap() - (lines.len() as i32 - 1) * SMALL.line()) / 2, width - MARGIN - x, 0), &message, SMALL, BLACK);
                    }
                }
                Item::Empty(icon, text) => kit::empty(canvas, place, icon, text),
                Item::Progress(done, of) => {
                    let (frame, gap) = (Rect::new(place.x + MARGIN, place.y, place.w - 2 * MARGIN, place.h), 2 * kit::EDGE);
                    canvas.ring(frame, kit::RADIUS, kit::EDGE, BLACK);
                    canvas.fill(Rect::new(frame.x + gap, frame.y + gap, (frame.w - 2 * gap) * done / of, frame.h - 2 * gap), BLACK);
                }
                Item::Code(code) => {
                    let frame = Rect::new(place.x + MARGIN, place.y + GAP, place.w - 2 * MARGIN, place.h - GAP);
                    canvas.ring(frame, kit::RADIUS, kit::EDGE, BLACK);
                    // The digits apart, to be read one by one.
                    canvas.label(frame, &code.chars().map(String::from).collect::<Vec<_>>().join("  "), TITLE, BLACK, Align::Centre);
                }
            }
        }
        if let Some(pager) = layout.pager {
            kit::pager(canvas, pager, layout.sheet / layout.beside + 1, layout.starts.len().div_ceil(layout.beside));
        }
        match layout.keys {
            Some(keys) => self.keyboard.draw(canvas, keys),
            None if !message.is_empty() => _ = kit::notice(canvas, &message),
            None => {}
        }
        let ask = self.ask.as_ref().map_or(Vec::new(), |((title, text, yes), _)| kit::ask(canvas, title, text, &["Cancel", yes]));
        Hot { back: Some(bar.left), tools: bar.right, ask }
    }

    /// Draws the page and hands on what changed.
    fn render(&mut self, canvas: &mut Canvas) {
        if self.image.size() != (canvas.width(), canvas.height()) {
            self.image = Image::new(canvas.width(), canvas.height());
        }
        // Typing may have gone to another field.
        if let Some(field) = self.fields.get(self.focus) {
            self.keyboard.suit(field);
        }
        let mut image = std::mem::replace(&mut self.image, Image::new(1, 1));
        self.hot = self.paint(&mut image.canvas());
        canvas.update(image.pixels());
        self.image = image;
    }

    /// Every word the page shows, but for what is typed into a field that hides it.
    #[cfg(test)]
    fn words(&self) -> String {
        let mut words = vec![self.page.title(), self.message()];
        if let Some(((title, text, yes), _)) = &self.ask {
            words.extend([title.clone(), text.clone(), yes.to_string()]);
        }
        words.extend(self.items.iter().flat_map(Item::words).map(String::from));
        words.extend(self.fields.iter().filter(|field| !field.secret).map(|field| field.text().to_string()));
        words.join("\n")
    }
}

impl App for Settings {
    fn draw(&mut self, canvas: &mut Canvas) {
        self.render(canvas);
    }

    /// The keyboard types when a finger comes down; everything else waits for it to leave
    /// the glass, which tells a tap from a swipe.
    fn touch(&mut self, canvas: &mut Canvas, at: (i32, i32)) {
        let keys = self.layout(canvas.width(), canvas.height()).keys.filter(|keys| keys.contains(at) && self.ask.is_none());
        self.typing = keys.is_some();
        if let Some(key) = keys.and_then(|keys| self.keyboard.touch(keys, at)) {
            self.key(key);
            self.render(canvas);
        }
    }

    /// A real keyboard types in the page's fields; besides, Esc goes back, and what moves
    /// between fields where there are some turns the sheets where there are none.
    fn typed(&mut self, canvas: &mut Canvas, key: Key) {
        let (layout, last) = (self.layout(canvas.width(), canvas.height()), self.fields.len().checked_sub(1));
        match (key, last) {
            // A question: Esc lets it be, Enter goes ahead.
            (Key::Escape, _) if self.ask.is_some() => self.ask.take().into_iter().for_each(|(_, act)| self.let_be(act)),
            (Key::Enter, _) if self.ask.is_some() => self.ask.take().into_iter().for_each(|(_, act)| self.act(act)),
            _ if self.ask.is_some() => return,
            (Key::Escape, _) => self.go_back(),
            (Key::PageUp, _) | (Key::Up | Key::Left, None) => self.turn(&layout, false),
            (Key::PageDown, _) | (Key::Down | Key::Right, None) => self.turn(&layout, true),
            (Key::Up, Some(_)) => self.focus = self.focus.saturating_sub(1),
            (Key::Down, Some(last)) => self.focus = last.min(self.focus + 1),
            (Key::Tab, Some(last)) => self.focus = if self.focus < last { self.focus + 1 } else { 0 },
            (key, Some(_)) => self.key(key),
            (_, None) => return,
        }
        self.render(canvas);
    }

    fn release(&mut self, canvas: &mut Canvas, from: (i32, i32), to: (i32, i32), _held: Duration) {
        let layout = self.layout(canvas.width(), canvas.height());
        if std::mem::take(&mut self.typing) {
            return;
        }
        match ui::swipe(from, to) {
            // A swipe turns the sheets of a long list.
            Some(Swipe::Left) if self.ask.is_none() => self.turn(&layout, true),
            Some(Swipe::Right) if self.ask.is_none() => self.turn(&layout, false),
            Some(_) => return,
            None => self.tapped(canvas.width(), canvas.height(), from),
        }
        self.render(canvas);
    }

    /// The pen's tip is one more finger. A pen that hovers is nothing at all.
    fn pen(&mut self, canvas: &mut Canvas, event: Pen) {
        match (event, self.pen) {
            (Pen::Down { x, y, .. }, _) => {
                self.pen = Some(((x as i32, y as i32), (x as i32, y as i32)));
                self.touch(canvas, (x as i32, y as i32));
            }
            (Pen::Move { x, y }, Some((from, _))) => self.pen = Some((from, (x as i32, y as i32))),
            (Pen::Up, Some((from, to))) => {
                self.pen = None;
                self.release(canvas, from, to, Duration::ZERO);
            }
            _ => {}
        }
    }

    fn screen(&mut self, turns: u8, output: &str) {
        (self.turns, self.output) = (turns, output.to_string());
        self.load();
    }

    /// The shutter kept a setting (Wi-Fi, turning with the tablet): the file is read again, so
    /// that the page shows it and nothing old is written back with the next thing kept here.
    fn kept_changed(&mut self) {
        self.store = Store::open(self.store.folder());
        self.load();
        self.ask_system();
    }

    /// Nothing moves by itself, but a page that shows the state of things looks again now and
    /// then, and a program in the background is asked whether it has ended.
    fn wait(&self) -> Option<Duration> {
        match self.page {
            // shortcut: looks for an answer that is out every 20 ms, because `ui` has no way
            // to wake its loop from a thread; wake it when it has one.
            _ if self.waiting > 0 => Some(Duration::from_millis(20)),
            _ if self.job.is_some() => Some(Duration::from_millis(300)),
            Page::Wifi if self.looks > 0 => Some(Duration::from_secs(4)),
            Page::Wifi if self.radio => Some(Duration::from_secs(15)),
            // A device comes and goes by itself.
            Page::Bluetooth | Page::Paired(..) | Page::Send if self.sys.exists(RADIO) => Some(Duration::from_secs(15)),
            Page::Time | Page::Battery => Some(Duration::from_secs(20)),
            // Installed by a script that an earlier run of this program has started.
            Page::Updates if self.facts.upgrading == Some(true) => Some(Duration::from_secs(5)),
            Page::Cloud => Some(Duration::from_secs(60)),
            _ => None,
        }
    }

    /// Draws only if there is something new: answers that say what the page shows already,
    /// and a program that still runs, leave the screen alone.
    fn tick(&mut self, canvas: &mut Canvas) {
        let out = self.waiting > 0;
        let mut new = self.hear();
        match self.job.take() {
            Some((mut doing, mut job)) => match job.done() {
                Some(output) => {
                    self.finished(doing, output);
                    new = true;
                }
                None => {
                    let so_far = job.so_far();
                    // Only whole lines. Each asks, or says how it ended, once.
                    if let Doing::Receive(heard, file) = &mut doing {
                        for line in so_far.split_inclusive('\n').skip(*heard).filter(|line| line.ends_with('\n')) {
                            self.hear_of_file(line.trim_end_matches('\n'), file);
                            *heard += 1;
                            new = true;
                        }
                    }
                    // A login that waits for the e-mailed code says "code", again after a wrong one.
                    let asked = so_far.lines().filter(|line| line.trim() == "code").count();
                    let login = matches!(doing, Doing::Login(_));
                    // A pairing may say a code to type, and another one when it begins anew; a search says
                    // the whole list whenever that changes.
                    match &doing {
                        Doing::Pair(name, compared) => {
                            let page = bluetooth::code(&so_far).filter(|(_, compare)| !(*compare && *compared)).map(|(code, compare)| Page::Pairing(name.clone(), code.to_string(), compare));
                            if let Some(page) = page.filter(|page| *page != self.page) {
                                self.open(page);
                                new = true;
                            }
                        }
                        Doing::Search if so_far.contains("end\n") => {
                            let found = Some(bluetooth::devices(&so_far));
                            if found != self.facts.devices {
                                self.facts.devices = found;
                                new = true;
                            }
                        }
                        Doing::Upgrade => {
                            let now = Some(installed(&self.sys));
                            if now != self.facts.progress {
                                self.facts.progress = now;
                                new = true;
                            }
                        }
                        _ => {}
                    }
                    // Only now: the page of an upgrade depends on the job.
                    self.job = Some((doing, job));
                    // A file that came after its page was left was the last.
                    if self.page != Page::Bluetooth && self.ask.is_none() && matches!(self.job, Some((Doing::Receive(_, None), _))) {
                        self.leave();
                    }
                    if new {
                        self.load();
                    }
                    if login && asked > self.asked {
                        self.asked = asked;
                        if asked == 1 {
                            self.open(Page::Code);
                        } else {
                            self.said = "That code was not right. Type it again.".into();
                        }
                        new = true;
                    }
                }
            },
            // Not a look for answers: the page's time to ask again has come.
            None if !out => {
                self.looks = self.looks.saturating_sub(1);
                self.ask_system();
            }
            None => {}
        }
        if new {
            self.render(canvas);
        }
    }

    fn running(&self) -> bool {
        self.running
    }
}

/// `settings first [again]`: before there is a desktop, on the bare panel. Asks for a network if none is joined,
/// then says that the desktop is on its way; whoever called it fetches it then.
fn first(sys: System, store: Store, again: bool) -> io::Result<()> {
    let mut page = Settings::first(sys, store, again);
    page.look(&Page::Wifi);
    page.load();
    if again || !page.joined() {
        // A search at once; its list is on the page a few seconds later.
        page.sys.run("iwctl", &["station", "wlan0", "scan"]);
        page.looks = 2;
        ui::panel::run(&mut page)?;
    }
    ui::panel::show(&coming(), Rect::new(0, 0, ui::panel::PAGE.0, ui::panel::PAGE.1))
}

/// The picture while the desktop is fetched: nothing on it moves, it stays until the desktop draws over it.
fn coming() -> Image {
    let (width, height) = ui::panel::PAGE;
    let mut image = Image::new(width, height);
    let mut canvas = image.canvas();
    canvas.fill(Rect::new(0, 0, width, height), WHITE);
    canvas.text("Getting the desktop", 152, 620, TITLE, BLACK);
    canvas.lines(Rect::new(152, 720, width - 2 * 152, 0), "This takes a few minutes and happens only once. Leave the tablet on. The files appear by themselves.", BODY, BLACK);
    image
}

fn main() {
    let sys = System::new();
    let mut store = Store::open(std::env::var_os("NOMAD_STATE").map_or(sys.file("/cache/mainline/settings"), Into::into));
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {
            ui::text::warm();   // the fonts are read on threads while the first page is made
            if let Err(e) = ui::window::run(Settings::new(sys, store), "Settings", "settings") {
                eprintln!("settings: {e}");
                std::process::exit(1);
            }
        }
        // What Home runs for the files that are ticked there.
        ["send", ref files @ ..] if !files.is_empty() => {
            ui::text::warm();
            if let Err(e) = ui::window::run(Settings::send(sys, store, files), "Settings", "settings") {
                eprintln!("settings: {e}");
                std::process::exit(1);
            }
        }
        ["power"] => {
            ui::text::warm();
            if let Err(e) = ui::window::run(power::Menu::new(sys), "Power", "power") {
                eprintln!("settings: {e}");
                std::process::exit(1);
            }
        }
        ["first", ref rest @ ..] if matches!(rest, [] | ["again"]) => {
            ui::text::warm();
            if let Err(e) = first(sys, store, !rest.is_empty()) {
                eprintln!("settings: {e}");
                std::process::exit(1);
            }
        }
        ["get", "tz"] => println!("{}", zones::rule(store.get("timezone"))),
        ["get", "sync_folder"] => println!("{}", sync_folder(&sys, &store)),
        ["get", name] => println!("{}", store.get(name)),
        ["sway"] => print!("{}", sway(&store)),
        ["apply"] => {
            let wrong = apply(&sys, &store);
            wrong.iter().for_each(|problem| eprintln!("settings: {problem}"));
            std::process::exit(!wrong.is_empty() as i32);
        }
        ["sync"] => {
            let (line, code) = sync_once(&sys, &store);
            println!("{line}");
            std::process::exit(code);
        }
        ["status"] => print!("{}", for_shutter(&sys, &store)),
        ["wifi", turn @ ("on" | "off")] => std::process::exit(!wifi_power(&sys, &mut store, turn == "on") as i32),
        ["bluetooth", turn @ ("on" | "off")] => std::process::exit(!bluetooth_power(&sys, &mut store, turn == "on") as i32),
        ["bluetooth", ref rest @ ..] => std::process::exit(bluetooth::command(rest, &sys.files)),
        // A name as the file has them: nothing that could begin a line of its own.
        ["set", name, value] if !name.is_empty() && name.chars().all(|letter| letter.is_ascii_alphanumeric() || letter == '_') => {
            if let Err(e) = store.set(name, value) {
                eprintln!("settings: {name} was not kept: {e}");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("usage: settings | settings send FILE... | settings power | settings first [again] | settings get NAME | settings set NAME VALUE | settings sway | settings apply | settings sync | settings status | settings wifi on|off | settings bluetooth on|off|list|search|pair ID|connect ID|disconnect ID|forget ID|send ID FILE...|receive");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests;
