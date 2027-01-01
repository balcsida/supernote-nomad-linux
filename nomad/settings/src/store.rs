// SPDX-License-Identifier: Apache-2.0
//! The settings that survive a restart: one text file, `settings.txt` in the state folder, a
//! `name=value` on each line. No password, no key and nothing that names the device goes in it.
//!
//!     wifi=on|off                  whether Wi-Fi is started at boot
//!     bluetooth=on|off             whether Bluetooth is started at boot; kept as on only once it has started
//!     keyboard_layout=us|hu        the layout of the keys, as xkb calls it: of real keyboards, and
//!                                  of the one on the screen (`ui::LAYOUTS`)
//!     rotation=portrait|landscape  how sway turns the screen
//!     redraw_delay=FRAMES          the screen driver's pause before greys (12.8 ms each)
//!     dither=0|1|2                 the screen driver's grey pattern
//!     sleep_picture=white|text|file
//!     timezone=NAME                one of `zones::ZONES`
//!     week_start=monday|sunday|saturday    how the planner lays out its months (`planner` reads this line)
//!     auto_sleep=never|MINUTES     after how long without use the tablet sleeps; read by `sleepd`
//!     awake_plugged=on|off         whether it stays awake, used or not, while a charger is plugged in;
//!                                  read by `sleepd`
//!     sync_folder=PATH             the folder synced with the cloud, for installs that chose
//!                                  one by hand; `$NOMAD_FILES` while this does not say
//!     sync_folders=NAME NAME…      which of the cloud's top folders; only Note while this does not say
//!                                  (the tablet has little room)
//!     sync_direction=download|both whether a sync may change the cloud
//!     sync_every=off|MINUTES       how often a sync runs by itself
//!     cloud_account=E-MAIL         who is logged in to the cloud, to show it; empty when nobody is
//!     kosync_server=NAME           the server of KOReader's progress sync, for the next login there
//!                                  (the reader keeps the account in a file of its own)
//!     charge_limit=80|100          the level in percent at which charging stops; the system's start
//!                                  reads this line and hands it to the power chip, which forgets it
//!     auto_rotate=on|off           whether the screen turns the way the tablet is held (`autorotate`
//!                                  reads this line)
//!     open_last=on|off             whether the tablet's start opens the notebook or document that
//!                                  was opened last, in place of the home screen (`home` reads this line)
//!     boot_wait=SECONDS            how long the boot menu waits before it starts what was chosen last;
//!                                  0 is no menu (the image's init reads this line)
//!     documents=reader|koreader    what a touch opens PDF and EPUB with (`home` reads this line)
//!     strip_PROGRAM_SWIPE=WORD     what a swipe along a side strip does in a program, as
//!                                  `ui::strips` names and reads it; the program's usual without it

use std::{collections::BTreeMap, fs, io, path::PathBuf};

#[derive(Clone)]
pub struct Store {
    file: PathBuf,
    values: BTreeMap<String, String>,
}

/// What a setting is while the file does not say. The screen driver's two have none: until
/// they are chosen here, the driver's own values stand.
pub fn default(name: &str) -> &'static str {
    match name {
        "wifi" => "on",
        "bluetooth" => "off",
        "keyboard_layout" => "us",
        "rotation" => "portrait",
        "sleep_picture" => "text",
        "timezone" => "UTC",
        "week_start" => "monday",
        "auto_sleep" => "never",
        "awake_plugged" => "off",
        "sync_folders" => "Note",
        "sync_direction" => "download",
        "sync_every" => "off",
        "kosync_server" => "sync.koreader.rocks",
        "charge_limit" => "100",
        "auto_rotate" => "off",
        "open_last" => "on",
        "boot_wait" => "5",
        "documents" => "reader",
        // What a swipe along a side strip does until it is chosen: the programs' own usual.
        _ => {
            let swipes = ui::strips::PROGRAMS.iter().flat_map(|program| ui::Strip::ALL.map(|swipe| (*program, swipe)));
            swipes.into_iter().find(|(program, swipe)| ui::strips::setting(program, *swipe) == name).map_or("", |(program, swipe)| ui::strips::usual(program, swipe).word())
        }
    }
}

impl Store {
    /// The settings kept in `folder`; none if there is no file yet.
    pub fn open(folder: PathBuf) -> Self {
        let file = folder.join("settings.txt");
        let text = fs::read_to_string(&file).unwrap_or_default();
        let values = text.lines().filter(|line| !line.starts_with('#')).filter_map(|line| line.split_once('=')).map(|(name, value)| (name.trim().to_string(), value.trim().to_string())).collect();
        Self { file, values }
    }

    pub fn folder(&self) -> PathBuf {
        self.file.parent().map(PathBuf::from).unwrap_or_default()
    }

    /// What the file says, if it does.
    pub fn stored(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub fn get(&self, name: &str) -> &str {
        self.stored(name).unwrap_or(default(name))
    }

    /// Keeps a setting: the file is written anew and swapped in whole, so a restart in the
    /// middle leaves the old file or the new one.
    pub fn set(&mut self, name: &str, value: &str) -> io::Result<()> {
        self.values.insert(name.to_string(), value.replace(['\n', '\r'], " "));
        self.save()
    }

    /// Takes settings out of the file: what they are is again what holds while it does not say.
    pub fn forget(&mut self, names: &[String]) -> io::Result<()> {
        names.iter().for_each(|name| _ = self.values.remove(name));
        self.save()
    }

    fn save(&self) -> io::Result<()> {
        let lines: String = self.values.iter().map(|(name, value)| format!("{name}={value}\n")).collect();
        fs::create_dir_all(self.folder())?;
        let part = self.file.with_extension("part");
        fs::write(&part, format!("# The Nomad's settings, written by the settings program.\n{lines}"))?;
        fs::rename(part, &self.file)
    }
}

#[test]
fn settings_survive() {
    let folder = std::env::temp_dir().join(format!("settings-store-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let mut store = Store::open(folder.clone());
    assert_eq!((store.get("wifi"), store.get("rotation"), store.get("redraw_delay"), store.stored("wifi"), store.get("open_last")), ("on", "portrait", "", None, "on"));
    store.set("wifi", "off").unwrap();
    store.set("timezone", "Europe/Budapest\nx=y").unwrap();
    let again = Store::open(folder.clone());
    assert_eq!((again.get("wifi"), again.get("timezone"), again.stored("x"), again.get("auto_sleep")), ("off", "Europe/Budapest x=y", None, "never"));
    // One file, and nothing else left lying in the folder.
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    // A file somebody edited by hand: spaces, a comment, a line that says nothing, a name of later days.
    fs::write(folder.join("settings.txt"), "# mine\n wifi = on \nnonsense\nlater=1\n").unwrap();
    let mut edited = Store::open(folder.clone());
    assert_eq!((edited.get("wifi"), edited.get("later")), ("on", "1"));
    edited.set("dither", "2").unwrap();
    assert_eq!(fs::read_to_string(folder.join("settings.txt")).unwrap().lines().skip(1).collect::<Vec<_>>(), ["dither=2", "later=1", "wifi=on"]);
    // Forgotten is out of the file, and the setting is what it is while nothing is kept.
    edited.forget(&["wifi".to_string(), "never kept".to_string()]).unwrap();
    assert_eq!((Store::open(folder.clone()).stored("wifi"), edited.get("wifi"), edited.get("later")), (None, "on", "1"));
    // The swipes along the side strips do the programs' usual until chosen.
    assert_eq!(["strip_notes_left_down", "strip_notes_right_up", "strip_reader_left_up", "strip_reader_right_down", "strip_home_left_up", "strip_notes_"].map(default), ["undo", "refresh", "previous", "menu", "", ""]);
    fs::remove_dir_all(&folder).unwrap();
}
