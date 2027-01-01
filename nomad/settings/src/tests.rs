// SPDX-License-Identifier: Apache-2.0
//! The pages, proven on a made-up tablet: a folder with the files the settings read and write,
//! and made-up programs (`iwctl`, `date`, `ntpd`, `swaymsg`, `df`, `wifi`, `bluetooth`, `settings` for its own
//! `settings bluetooth …`, `restart`, `sncloud`)
//! that are the only ones the settings can reach. Things are touched where they are drawn and
//! letters are typed on the keyboard as it is drawn, so the whole way from finger to program
//! is run. `SETTINGS_SHOTS=folder` writes the screens there as PPM files, for a look.

use super::*;
use std::{
    os::unix::fs::PermissionsExt as _,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::Instant,
};

/// Prints what iwd 3.12's iwctl prints, from the files in the made-up tablet's `iwd` folder:
/// `powered`, `connected` (the name), `air` (name|security|signal), `known/NAME`, and
/// `pass/NAME` (the password that is right). Keeps every call in `iwd/log`.
const IWCTL: &str = r#"#!/bin/sh
R=${0%/*}/..; S=$R/iwd
echo "$*" >> "$S/log"
pass=
while :; do case "$1" in --passphrase) pass=$2; shift 2;; --dont-ask) shift;; *) break;; esac; done
dashes() { printf '\033[1;90m--------------------------------------------------------------------------------\033[0m\n'; }
top() { printf '\033[1;90m%s\033[0m\n' "$1"; dashes; printf '\033[1;90m%s\033[0m\n' "$2"; dashes; }
on() { [ -e "$S/powered" ] || { echo "No station on device: 'wlan0'"; exit 1; }; }
used=; [ -e "$S/connected" ] && read -r used < "$S/connected"
all="$*"
case "$*" in
"station wlan0 show") on
    top "                                 Station: wlan0" "  Settable  Property              Value"
    printf '  %-8s  %-20s  %-47s  \n' "" Scanning no
    if [ -n "$used" ]; then
        printf '  %-8s  %-20s  %-47s  \n' "" State connected "" "Connected network" "$used" "" "IPv4 address" 192.168.1.23
    else
        printf '  %-8s  %-20s  %-47s  \n' "" State disconnected
    fi ;;
"station wlan0 scan") on ;;
"station wlan0 get-networks rssi-dbms") on
    top "                               Available networks" "      Network name                      Security            Signal"
    while IFS='|' read -r name security dbm; do
        mark='  '; [ "$name" = "$used" ] && mark=$(printf '\033[1;90m> \033[0m')
        printf '  %s  %-32s  %-18s  %-6s  \n' "$mark" "$name" "$security" "$dbm"
    done < "$S/air" ;;
"known-networks list")
    top "                                 Known Networks" "  Name                              Security     Hidden     Last connected"
    for file in "$S"/known/*; do
        [ -e "$file" ] && printf '  %-32s  %-11s  %-9s  %-19s  \n' "${file##*/}" psk "" "Dec 25,  1:30 AM"
    done ;;
"known-networks "*" forget") name=${all#known-networks }; name=${name% forget}
    [ -e "$S/known/$name" ] || { echo "No network with specified parameters was found"; exit 1; }
    /bin/rm "$S/known/$name"; [ "$used" = "$name" ] && /bin/rm "$S/connected" ;;
"station wlan0 connect "*|"station wlan0 connect-hidden "*) on
    name=${all#station wlan0 connect-hidden }; name=${name#station wlan0 connect }
    if [ ! -e "$S/known/$name" ]; then
        [ -e "$S/pass/$name" ] || { echo "Network not found"; exit 1; }
        right=; read -r right < "$S/pass/$name"
        [ "$pass" = "$right" ] || { echo "Operation failed"; exit 1; }
    fi
    echo "$name" > "$S/connected"; : > "$S/known/$name" ;;
"station wlan0 disconnect") on; /bin/rm -f "$S/connected" ;;
"device wlan0 set-property Powered on") : > "$S/powered" ;;
"device wlan0 set-property Powered off") /bin/rm -f "$S/powered" "$S/connected" ;;
*) echo "Invalid command"; exit 1 ;;
esac
"#;

/// The clock: 14:30 on 25 December 2026 in UTC, an hour later where the rule says central
/// Europe; `-d @SECONDS` tells another moment the same way; `+%z` says how far ahead the rule
/// is; setting it is written down with the rule it was set under.
const DATE: &str = r#"#!/bin/sh
R=${0%/*}/..
off=0; case "$TZ" in CET*) off=3600;; esac
case "$1" in
+%z) echo "+0$((off / 3600))00" ;;
-s) echo "$TZ|$2" > "$R/clock-set" ;;
-d) LC_ALL=C /bin/date -u -d "@$((${2#@} + off))" "$3" ;;
*) LC_ALL=C /bin/date -u -d "@$((1798209000 + off))" "$1" ;;
esac
"#;

const NTPD: &str = r#"#!/bin/sh
R=${0%/*}/..
[ -e "$R/no-network" ] && { echo "ntpd: bad address 'pool.ntp.org'"; exit 1; }
echo "$*" > "$R/ntp-asked"
"#;

const RESTART: &str = "#!/bin/sh\necho \"restart${1:+ $1}\" >> \"${0%/*}/../restarts\"\n";

const SWAYMSG: &str = "#!/bin/sh\necho \"$*\" >> \"${0%/*}/../sway\"\n";

const DF: &str = r#"#!/bin/sh
echo "Filesystem           1K-blocks      Used Available Use% Mounted on"
case "$2" in
/) echo "/dev/mmcblk0p16        2031440    524288   1507152  26% /" ;;
*) exit 1 ;;
esac
"#;

/// Alpine's package program as far as the page with the updates asks it: what it knows is in `updates`, and a look
/// at the servers brings what is in `updates-out`, or fails as it does without a network.
const APK: &str = r#"#!/bin/sh
R=${0%/*}/..
echo "apk $*" >> "$R/apk-log"
case "$*" in
"--no-network list --upgradable") [ ! -e "$R/updates" ] || /bin/cat "$R/updates" ;;
update) [ -e "$R/no-network" ] && { echo "WARNING: updating and opening https://cdn.alpinelinux.org/v3.25/main: network error"; exit 1; }; /bin/cp "$R/updates-out" "$R/updates" ;;
*) exit 2 ;;
esac
"#;

/// The system's script that installs them, its log included; it stops at the third of four while `hold` is there.
const UPGRADE: &str = r#"#!/bin/sh
R=${0%/*}/..
echo upgrade >> "$R/apk-log"
[ -e "$R/no-network" ] && { echo "ERROR: unable to select packages"; exit 1; }
printf '(%s/4) Upgrading one\n' 1 2 3 > "$R/var/log/upgrade.log"
echo upgrade > "$R/sys/power/wake_lock"
while [ -e "$R/hold" ]; do /bin/sleep 0.01; done
echo > "$R/sys/power/wake_lock"
: > "$R/updates"; : > "$R/run/upgraded"
"#;

/// What apk 3 says of packages that have a newer version.
const UPGRADABLE: &str = "WARNING: opening from cache https://example.org/packages.adb: No such file or directory
busybox-1.38.0-r13 aarch64 {busybox} (GPL-2.0-only) [upgradable from: busybox-1.38.0-r9]
libncursesw-6.6_p20261114-r0 aarch64 {ncurses} (X11) [upgradable from: libncursesw-6.5_p20251123-r0]
nomad-home-2027.01.02.0930 aarch64 {nomad} (Apache-2.0) [upgradable from: nomad-home-2027.01.01.1710]
nomad-reader-2027.01.02.0930 aarch64 {nomad} (Apache-2.0) [upgradable from: nomad-reader-2027.01.01.1710]
";

/// The system's script that starts Wi-Fi: here the driver's network device appears.
const WIFI: &str = "#!/bin/sh\nR=${0%/*}/..\n/bin/mkdir -p \"$R/sys/class/net/wlan0\"\n: > \"$R/iwd/started\"\n";

/// The system's script that starts and stops Bluetooth: the radio's device appears, unless `bt/broken`.
const BLUETOOTH: &str = r#"#!/bin/sh
R=${0%/*}/..
echo "power $1" >> "$R/bt/log"
[ -e "$R/bt/broken" ] && { echo "bluetooth: no radio: see dmesg" >&2; exit 1; }
if [ "$1" = off ]; then /bin/rm -rf "$R/sys/class/bluetooth"; else /bin/mkdir -p "$R/sys/class/bluetooth/hci0"; fi
"#;

/// What `settings bluetooth …` prints with BlueZ behind it (see `bluetooth`): `bt/list` holds the devices,
/// a search finds the ones in `bt/air` too, a pairing says the codes in `bt/codes` and ends well once `bt/typed` is
/// there, or badly with `bt/refused`; the code in `bt/same` it has compared; its number is in `bt/running` while it, or a search, runs.
const DEVICES: &str = r#"#!/bin/sh
R=${0%/*}/..; B=$R/bt
[ "$1" = bluetooth ] || exit 2
shift
echo "$*" >> "$B/log"
[ -e "$R/sys/class/bluetooth/hci0" ] || { echo "settings: bluetooth: Bluetooth is off" >&2; exit 1; }
to() { while IFS='	' read -r state id icon files name; do [ "$id" = "$1" ] && state=$2; [ "$state" = gone ] || printf '%s\t%s\t%s\t%s\t%s\n' "$state" "$id" "$icon" "$files" "$name"; done < "$B/list" > "$B/new"; /bin/mv "$B/new" "$B/list"; }
case "$1" in
list) /bin/cat "$B/list" ;;
search) echo $$ > "$B/running"; /bin/cat "$B/list"; echo end; /bin/sleep 0.05
    /bin/cat "$B/air" >> "$B/list"; /bin/cat "$B/list"; echo end
    while [ ! -e "$B/enough" ]; do /bin/sleep 0.01; done ;;
pair) echo $$ > "$B/running"
    while read -r code; do echo "code $code"; while [ ! -e "$B/typed" ]; do [ -e "$B/refused" ] && { echo "settings: bluetooth: org.bluez.Error.AuthenticationFailed: 11:22:33:44:55:66" >&2; exit 1; }; /bin/sleep 0.01; done; /bin/rm "$B/typed"; done < "$B/codes"
    if [ -e "$B/same" ]; then read -r code < "$B/same"; echo "compare $code"; read -r said; [ "$said" = yes ] || exit 1; to "$2" paired; else to "$2" connected; fi ;;
connect) [ -e "$B/away" ] && { echo "settings: bluetooth: org.bluez.Error.Failed: br-connection-page-timeout" >&2; exit 1; }; to "$2" connected ;;
disconnect) to "$2" paired ;;
forget) to "$2" gone ;;
send) [ -e "$B/away" ] && exit 1; exit 0 ;;
receive) echo $$ > "$B/running"; echo ready; n=0; while read -r name; do n=$((n + 1)); printf 'ask\t%s\t2300000\tPhone\t%s\n' $n "$name"; read -r said <&3; echo "$said" >> "$B/said"; [ "$said" = "yes $n" ] || continue
    while [ ! -e "$B/whole" ]; do /bin/sleep 0.01; done; /bin/rm "$B/whole"; printf 'got\tDocument\t%s\n' "$name"; done 3<&0 < "$B/files"; exec /bin/sleep 5 ;;
*) exit 2 ;;
esac
"#;

/// The cloud program's interface, as its maker gave it: `login --stdin` reads the account and
/// the password and answers `ok`, `error TEXT` or `code` (then reads the e-mailed code, three
/// tries); `logout`; `status`; `sync [--dry-run] [--download-only] [--every MINUTES] DIR
/// [FOLDER...]`, which ends with 3 without a login and with `--every` does not end. Its key and
/// state are where XDG_* say. The files `cloud-same` and `cloud-broken` make a sync find
/// nothing to do, or fail the way the real one words it.
const SNCLOUD: &str = r#"#!/bin/sh
R=${0%/*}/..
[ -n "$XDG_CONFIG_HOME" ] && [ -n "$XDG_STATE_HOME" ] || { echo "sncloud: no place for the key" >&2; exit 1; }
key="$XDG_CONFIG_HOME/sncloud/token"; status="$XDG_STATE_HOME/sncloud/status"
echo "$*" >> "$R/cloud"
note() { /bin/mkdir -p "${status%/*}"; printf '%s\n' "$@" > "$status"; }
case "$1" in
login) [ "$2" = --stdin ] || { echo "sncloud: usage" >&2; exit 2; }
    read -r account; read -r password
    [ "$password" = "right horse" ] || { echo "error E0019 wrong password"; exit 1; }
    if [ "$account" = new@example.com ]; then
        tries=0
        while :; do
            echo code; read -r code; [ "$code" = 740213 ] && break
            tries=$((tries + 1)); [ $tries -lt 3 ] || { echo "error wrong code"; exit 1; }
        done
    fi
    /bin/mkdir -p "${key%/*}"; echo made-up-key > "$key"; echo ok ;;
logout) /bin/rm -f "$key" ;;
status) if [ -e "$key" ]; then echo logged_in=yes; else echo logged_in=no; fi
    if [ -e "$status" ]; then while read -r line; do echo "$line"; done < "$status"; else echo state=never; fi ;;
sync) case " $* " in *" --every "*) while :; do /bin/sleep 1; done ;; esac
    dry=; case " $* " in *" --dry-run "*) dry=1 ;; esac
    [ -e "$key" ] || { [ -n "$dry" ] || note state=login-needed; echo "sncloud: not logged in: run \`sncloud login\` first" >&2; exit 3; }
    if [ -e "$R/cloud-broken" ]; then
        last=; [ -e "$status" ] && while read -r line; do case "$line" in last_ok=*) last=$line ;; esac; done < "$status"
        [ -n "$dry" ] || note state=failed "error=the cloud listed 6 of 5 entries of a folder" $last
        echo "sncloud: the cloud listed 6 of 5 entries of a folder" >&2; exit 1
    fi
    if [ -e "$R/cloud-picky" ]; then
        echo "upload Note/a.note"; echo "upload Note/b.note"
        echo "sncloud: Note/c.notes: the cloud takes no files of this kind; it stays on this device" >&2
        [ -n "$dry" ] || note state=ok downloaded=0 uploaded=2 deleted_here=0 deleted_cloud=0 moved=0 conflicts=0 skipped=1 failed=0 last_ok=1798209120
    elif [ -e "$R/cloud-same" ]; then
        [ -n "$dry" ] || note state=ok downloaded=0 uploaded=0 deleted_here=0 deleted_cloud=0 moved=0 conflicts=0 skipped=0 failed=0 last_ok=1798209120
    else
        echo "mkdir-here Note/Work"; echo "download Note/Work/Plan.note"; echo "upload Note/b.notes"; echo "delete-here Document/Old paper.pdf"
        [ -n "$dry" ] || note state=ok downloaded=13 uploaded=0 deleted_here=0 deleted_cloud=0 moved=0 conflicts=0 skipped=0 failed=0 last_ok=1798209120
    fi ;;
*) echo "sncloud: usage" >&2; exit 2 ;;
esac
"#;

/// The four greys a screen may hold: black, white, and the two at the edges of letters.
const GREYS: [u32; 4] = [BLACK, 0x0055_5555, 0x00aa_aaaa, WHITE];

/// As long a name as a device can have here (`bluetooth::name`).
const LONG: &str = "Wireless Mechanical Keyboard with Numbers, No. 2";

/// The reader as far as its sync with KOReader goes: `sync login --stdin` reads the server, the name
/// and the password, and `sync logout` forgets them.
const READER: &str = r#"#!/bin/sh
echo "$*" >> "${0%/*}/../reading"
file="$NOMAD_STATE/kosync.txt"
case "$1 $2" in
"sync login") [ "$3" = --stdin ] || exit 2
    read -r server; read -r user; read -r password
    [ -n "$user" ] || { echo "Type the name and the password." >&2; exit 1; }
    [ "$password" != broken ] || { echo "thread main panicked at src/sync.rs:1" >&2; exit 101; }
    [ "$password" = "right horse" ] || { echo "The name or the password is wrong." >&2; exit 1; }
    printf 'server=https://%s\nuser=%s\nkey=made-up-key\ndevice=1\n' "$server" "$user" > "$file" ;;
"sync logout") /bin/rm -f "$file" ;;
*) exit 2 ;;
esac
"#;

/// Every page there is; the ones with a name in them for a network called Home.
fn pages() -> Vec<Page> {
    let home = || "Home".to_string();
    vec![
        Page::Wifi, Page::Network(home()), Page::Password(home()), Page::Hidden, Page::Bluetooth, Page::Paired("dev_01".into(), LONG.into()), Page::Pairing(LONG.into(), "012345".into(), false), Page::Pairing(LONG.into(), "012345".into(), true), Page::Display, Page::Strips, Page::Strip("notes", Strip::LeftDown), Page::Strip("reader", Strip::RightDown), Page::Time, Page::Zones, Page::ByHand,
        Page::Cloud, Page::Folders, Page::Changes, Page::Login, Page::Code, Page::Reading, Page::ReadingLogin, Page::ReadingServer, Page::Storage, Page::Battery, Page::Power, Page::System, Page::Updates, Page::Licences,
    ]
}

/// Whether a process of that number runs (one that has ended and waits to be asked about does not).
fn alive(process: u32) -> bool {
    fs::read(format!("/proc/{process}/cmdline")).is_ok_and(|line| !line.is_empty())
}

/// Waits a second at most for something that another process has to get around to.
fn soon(what: &str, came: impl Fn() -> bool) {
    for _ in 0..200 {
        if came() {
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    panic!("it never came: {what}");
}

struct Tablet {
    root: PathBuf,
    app: Settings,
    screen: Image,
}

static NUMBER: AtomicU32 = AtomicU32::new(0);

impl Tablet {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("settings-test-{}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&root);
        let folders = [
            "bin", "run", "bt", "iwd/known", "iwd/pass", "sys/devices/platform/fdec0000.ebc", "sys/class/net/wlan0", "sys/power", "proc/sys/kernel", "proc/device-tree", "etc", "var/log",
            "sys/class/power_supply/rk817-battery", "sys/class/power_supply/rk817-charger",
            "cache/mainline/settings", "cache/mainline/files/Note/Work", "cache/mainline/files/Document", "android/nomad-linux/usr/lib",
        ];
        for folder in folders {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for (name, script) in [("iwctl", IWCTL), ("date", DATE), ("ntpd", NTPD), ("swaymsg", SWAYMSG), ("restart", RESTART), ("df", DF), ("wifi", WIFI), ("bluetooth", BLUETOOTH), ("settings", DEVICES), ("sncloud", SNCLOUD), ("reader", READER), ("apk", APK), ("upgrade", UPGRADE)] {
            fs::write(root.join("bin").join(name), script).unwrap();
            fs::set_permissions(root.join("bin").join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        for (file, text) in [
            ("iwd/powered", ""),
            ("iwd/log", ""),
            ("iwd/air", "Home|psk|-4500\nCafe Corner 2|open|-7100\nOffice|8021x|-8000\n"),
            ("iwd/pass/Home", "Hunter2.wifi\n"),
            ("iwd/pass/Cafe Corner 2", "\n"),
            ("iwd/pass/Cellar", "deep down 9\n"),
            ("bt/list", ""),
            ("bt/air", "found\tdev_01\tkeyboard\t-\tDesk keyboard\nfound\tdev_02\tkeyboard\t-\tWireless Mechanical Keyboard with Numbers, No. 2\nfound\tdev_03\tdevice-mobile\tfiles\tPhone\n"),
            ("bt/codes", ""),
            ("sys/devices/platform/fdec0000.ebc/redraw_delay", "234\n"),
            ("sys/devices/platform/fdec0000.ebc/dithering_method", "2\n"),
            // The power chip's files, as its driver gives them: on battery, somewhat aged, no limit.
            ("sys/class/power_supply/rk817-battery/capacity", "73\n"),
            ("sys/class/power_supply/rk817-battery/status", "Discharging\n"),
            ("sys/class/power_supply/rk817-battery/charge_full", "2480000\n"),
            ("sys/class/power_supply/rk817-battery/charge_full_design", "2700000\n"),
            ("sys/class/power_supply/rk817-battery/voltage_avg", "3912000\n"),
            ("sys/class/power_supply/rk817-battery/current_avg", "-182000\n"),
            ("sys/class/power_supply/rk817-battery/charge_control_end_threshold", "100\n"),
            ("sys/class/power_supply/rk817-charger/online", "0\n"),
            // What must never be shown or kept.
            ("sys/class/net/wlan0/address", "aa:bb:cc:dd:ee:ff\n"),
            ("proc/device-tree/serial-number", "SN123456789\0"),
            ("proc/device-tree/model", "Supernote Nomad\0"),
            ("proc/sys/kernel/osrelease", "7.4.0\n"),
            ("etc/alpine-release", "3.25.0\n"),
            ("updates", UPGRADABLE),
            ("updates-out", UPGRADABLE),
            ("cache/mainline/files/Note/Work/Plan.note", "0123456789"),
            ("cache/mainline/files/Document/Paper.pdf", "%PDF"),
        ] {
            fs::write(root.join(file), text).unwrap();
        }
        let app = Settings::new(System::at(&root, root.join("bin")), Store::open(root.join("cache/mainline/settings")));
        let mut tablet = Self { root, app, screen: Image::new(1404, 1872) };
        tablet.app.settle();
        tablet.app.draw(&mut tablet.screen.canvas());
        tablet
    }

    /// Opens a page and lets the system's answers for it come in.
    fn open(&mut self, page: Page) {
        self.app.open(page);
        self.app.settle();
    }

    /// The moment the page asks the system again has come, and its answers are in.
    fn tick(&mut self) {
        self.app.tick(&mut self.screen.canvas());
        if self.app.settle() {
            self.app.draw(&mut self.screen.canvas());
        }
    }

    fn file(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap_or_default()
    }

    /// As after a login: the cloud program has its key.
    fn log_in(&self) {
        fs::create_dir_all(self.root.join("cache/mainline/settings/sncloud")).unwrap();
        fs::write(self.root.join("cache/mainline/settings/sncloud/token"), "made-up-key\n").unwrap();
    }

    /// The folder the cloud syncs with, as the cloud program is told it.
    fn files(&self) -> String {
        self.root.join("cache/mainline/files").to_string_lossy().into_owned()
    }

    /// A finger down at a place and up again; returns the box of the screen that changed.
    fn touch(&mut self, at: (i32, i32)) -> Option<Rect> {
        let mut canvas = self.screen.canvas();
        self.app.touch(&mut canvas, at);
        self.app.release(&mut canvas, at, at, Duration::ZERO);
        // The system's answers come in a moment later, and are drawn if they say something new.
        if self.app.settle() {
            self.app.render(&mut canvas);
        }
        canvas.damage()
    }

    /// Everything on the page that has a name to touch it by, from the top.
    fn labels(&self) -> Vec<&str> {
        fn names(item: &Item) -> Vec<&str> {
            match item {
                Item::Row { label, .. } => vec![label.as_str()],
                Item::Field(label, _) => vec![*label],
                Item::Choice(_, options, _) => options.iter().map(|option| option.0).collect(),
                Item::Buttons(buttons) => buttons.iter().map(|button| button.0).collect(),
                _ => Vec::new(),
            }
        }
        self.app.items.iter().flat_map(names).collect()
    }

    /// The row with this label: its icon, its value, what stands at its end, and whether it is pale.
    fn row(&self, label: &str) -> (&str, &str, Tail<'static>, bool) {
        for item in &self.app.items {
            match item {
                Item::Row { icon, label: this, value, tail, off, .. } if this == label => return (*icon, value.as_str(), *tail, *off),
                _ => {}
            }
        }
        panic!("no row {label:?} among {:?}", self.labels())
    }

    /// The icon of that page in the list at the left.
    fn icon(&self, title: &str) -> &'static str {
        self.app.side().iter().find(|(_, page)| page.title() == title).unwrap_or_else(|| panic!("no {title:?} in the list")).0
    }

    fn value(&self, label: &str) -> &str {
        self.row(label).1
    }

    /// Which one holds of the choice under this label.
    fn chosen(&self, label: &str) -> &str {
        let choice = |item: &Item| match item {
            Item::Choice(this, options, chosen) if *this == label => Some(options[*chosen].0),
            _ => None,
        };
        self.app.items.iter().find_map(choice).unwrap_or_else(|| panic!("no choice {label:?}"))
    }

    /// Touches what has this label (a row, a field, a button, one of a choice) where it is
    /// drawn, turning to its sheet with the pager first. A label that is not on the page is
    /// looked for in the list at the left.
    fn tap(&mut self, label: &str) -> Option<Rect> {
        let (width, height) = self.screen.size();
        if !self.labels().contains(&label) {
            if let Some(row) = self.app.side().iter().position(|(_, page)| page.title() == label) {
                let row = self.app.layout(width, height).side[row];
                return self.touch((row.x + row.w / 2, row.y + row.h / 2));
            }
        }
        let part = |item: &Item| match item {
            Item::Row { label: this, .. } => (this == label).then_some(0),
            Item::Field(this, _) => (*this == label).then_some(0),
            Item::Choice(_, options, _) => options.iter().position(|option| option.0 == label),
            Item::Buttons(buttons) => buttons.iter().position(|button| button.0 == label),
            _ => None,
        };
        let found = self.app.items.iter().enumerate().find_map(|(number, item)| Some((number, part(item)?)));
        let (number, part) = found.unwrap_or_else(|| panic!("nothing called {label:?} among {:?}", self.labels()));
        let middle = |place: Rect| (place.x + place.w / 2, place.y + place.h / 2);
        loop {
            let layout = self.app.layout(width, height);
            if let Some(&(_, place)) = layout.places.iter().find(|place| place.0 == number) {
                let at = match &self.app.items[number] {
                    Item::Row { .. } => middle(place),
                    Item::Field(..) => middle(Item::frame(place)),
                    item => middle(item.parts(place)[part].0),
                };
                return self.touch(at);
            }
            let pager = layout.pager.expect("an item that is on no sheet");
            let on = layout.starts[layout.sheet] < number;
            self.touch((if on { pager.x + pager.w - 30 } else { pager.x + 30 }, pager.y + pager.h / 2));
        }
    }

    /// Answers the question on the screen: `true` goes ahead.
    fn answer(&mut self, yes: bool) {
        assert!(self.app.ask.is_some() && self.app.hot.ask.len() == 2, "no question on the screen");
        let button = self.app.hot.ask[yes as usize];
        self.touch((button.x + button.w / 2, button.y + button.h / 2));
    }

    fn back(&mut self) {
        self.touch((kit::BAR / 2, kit::BAR / 2));
    }

    /// Presses a key of the keyboard on the screen, through shift and the other sets of keys
    /// if the key is not among the ones shown.
    fn press(&mut self, key: Key) {
        let (width, height) = self.screen.size();
        let keys = self.app.layout(width, height).keys.expect("this page has no keyboard");
        let points: Vec<(i32, i32)> = (keys.y + 30..keys.y + keys.h).step_by(60).flat_map(|y| (keys.x + 35..keys.x + keys.w).step_by(70).map(move |x| (x, y))).collect();
        let after = |keyboard: &Keyboard, at| {
            let mut keyboard = keyboard.clone();
            (keyboard.touch(keys, at), keyboard)
        };
        let find = |keyboard: &Keyboard| points.iter().copied().find(|&at| after(keyboard, at).0 == Some(key));
        // The keyboards one touch away, each once.
        let others = |keyboard: &Keyboard| {
            let mut seen = vec![format!("{keyboard:?}")];
            let other = |&at: &(i32, i32)| {
                let (hit, other) = after(keyboard, at);
                (hit == Some(Key::Layout) && !seen.contains(&format!("{other:?}"))).then(|| {
                    seen.push(format!("{other:?}"));
                    (at, other)
                })
            };
            points.iter().filter_map(other).collect::<Vec<_>>()
        };
        let start = self.app.keyboard.clone();
        let mut way = find(&start).map(|at| vec![at]);
        for (first, one) in others(&start) {
            way = way.or_else(|| find(&one).map(|at| vec![first, at]));
            for (second, two) in others(&one) {
                way = way.or_else(|| find(&two).map(|at| vec![first, second, at]));
            }
        }
        for at in way.unwrap_or_else(|| panic!("no key {key:?}")) {
            self.touch(at);
        }
    }

    fn type_text(&mut self, text: &str) {
        text.chars().for_each(|letter| self.press(Key::Char(letter)));
    }

    /// Lets time pass until the program in the background has ended.
    fn wait(&mut self) {
        for _ in 0..1000 {
            self.app.tick(&mut self.screen.canvas());
            if self.app.job.is_none() {
                self.app.settle();
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the program in the background did not end");
    }

    /// Every file of the made-up tablet that has `text` in it, but for the made-up programs' own.
    fn files_with(&self, text: &str) -> Vec<String> {
        fn walk(folder: &Path, found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                match entry.path() {
                    path if path.is_dir() => walk(&path, found),
                    path => found.push(path),
                }
            }
        }
        let mut files = Vec::new();
        walk(&self.root, &mut files);
        let name = |path: &PathBuf| path.strip_prefix(&self.root).unwrap().to_string_lossy().into_owned();
        files.iter().filter(|path| fs::read(path).is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(text))).map(name).filter(|name| !name.starts_with("bin/") && !name.starts_with("iwd/pass/")).collect()
    }

    /// Draws the screen and, if asked to, writes it down for a look.
    fn shot(&mut self, name: &str) {
        self.app.draw(&mut self.screen.canvas());
        if let Some(folder) = std::env::var_os("SETTINGS_SHOTS") {
            fs::write(Path::new(&folder).join(format!("{name}.ppm")), self.screen.canvas().ppm()).unwrap();
        }
    }
}

impl Drop for Tablet {
    fn drop(&mut self) {
        // No sync is left running behind a test.
        if let Ok(process) = self.file("run/nomad-sync.pid").trim().parse() {
            self.app.sys.stop(process, "sncloud");
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn wifi_joins_with_a_typed_password_and_keeps_it_nowhere() {
    let mut tablet = Tablet::new();
    // The first page of the list.
    assert_eq!((tablet.icon("Wi-Fi"), &tablet.app.page), ("wifi-high", &Page::Wifi));
    // The switch, then what is in reach: its strength as arcs, a lock on what wants a password.
    assert_eq!(tablet.labels(), ["Wi-Fi", "Home", "Cafe Corner 2", "Office", "Join a hidden network"]);
    assert_eq!(tablet.row("Wi-Fi").2, Tail::Switch(true));
    assert_eq!((tablet.row("Home"), tablet.row("Cafe Corner 2")), (("wifi-high", "", Tail::Icon("lock-simple"), false), ("wifi-medium", "", Tail::None, false)));
    assert_eq!(tablet.row("Office"), ("wifi-low", "Not supported", Tail::Icon("lock-simple"), true));
    tablet.shot("wifi");
    tablet.tap("Home");
    assert_eq!(tablet.app.page, Page::Password("Home".into()));

    // Too short a password is not handed on at all.
    tablet.type_text("abc");
    tablet.tap("Join");
    assert!(tablet.app.said.contains("8 to 63") && !tablet.file("iwd/log").contains("connect"));
    tablet.shot("wifi-password-short");
    // A wrong one is handed on, refused, and gone from the program. What iwctl said is not shown.
    tablet.type_text("defgh");
    tablet.tap("Join");
    assert_eq!(tablet.app.page, Page::Wifi);
    assert!(tablet.app.message() == "Joining Home…" && tablet.app.fields.is_empty());
    tablet.wait();
    assert_eq!(tablet.app.said, "Could not join Home. Check the password, or move closer and try again.");
    tablet.shot("wifi-not-joined");
    assert_eq!(tablet.row("Home").1, "");

    // The right one, with a capital and a sign: typed on the keyboard as it is drawn.
    tablet.tap("Home");
    assert_eq!(tablet.app.fields[0].text(), "");
    tablet.type_text("Hunter2.wifi");
    assert_eq!((tablet.app.fields[0].text(), tablet.app.fields[0].secret), ("Hunter2.wifi", true));
    // What is typed is drawn as dots until it is asked to be shown.
    let hidden = tablet.screen.pixels().to_vec();
    assert!(!tablet.app.words().contains("Hunter2"));
    tablet.shot("wifi-password");
    tablet.tap("Show password");
    assert!(!tablet.app.fields[0].secret && tablet.row("Show password").2 == Tail::Switch(true) && tablet.screen.pixels() != hidden.as_slice());
    tablet.tap("Show password");
    assert!(tablet.screen.pixels() == hidden.as_slice());
    tablet.press(Key::Enter);
    tablet.wait();
    assert_eq!(tablet.app.said, "Joined Home.");
    // The one in use stands first.
    assert_eq!((tablet.labels()[1], tablet.row("Home")), ("Home", ("wifi-high", "Connected", Tail::Go, false)));
    tablet.shot("wifi-joined");

    // The password went to iwctl once, in the one call that joins, and is nowhere else: not on
    // the screen, not in the program, not in any file but the made-up iwctl's own record.
    let log = tablet.file("iwd/log");
    assert_eq!(log.lines().filter(|line| line.contains("Hunter2.wifi")).collect::<Vec<_>>(), ["--passphrase Hunter2.wifi station wlan0 connect Home"]);
    assert_eq!(tablet.files_with("Hunter2.wifi"), ["iwd/log"]);
    assert!(!tablet.app.words().contains("Hunter2") && tablet.app.fields.is_empty());
    for page in [Page::Display, Page::Network("Home".into()), Page::Password("Home".into()), Page::Wifi] {
        tablet.open(page);
        assert!(!tablet.app.words().contains("Hunter2") && tablet.app.fields.iter().all(|field| field.text().is_empty()));
    }
    // Known now: it has a page of its own, where it can be left, joined again and forgotten.
    tablet.tap("Home");
    assert_eq!(tablet.labels(), ["Signal", "Security", "Address", "Disconnect", "Forget"]);
    assert_eq!((tablet.value("Signal"), tablet.value("Security"), tablet.value("Address")), ("Strong", "Password", "192.168.1.23"));
    tablet.shot("wifi-network");
    tablet.tap("Disconnect");
    assert_eq!((tablet.app.page.clone(), tablet.row("Home")), (Page::Wifi, ("wifi-high", "Saved", Tail::Go, false)));
    tablet.tap("Home");
    assert_eq!(tablet.labels(), ["Signal", "Security", "Join", "Forget"]);
    tablet.tap("Join");
    tablet.wait();
    assert!(tablet.app.said == "Joined Home." && tablet.file("iwd/log").contains("--dont-ask station wlan0 connect Home\n"));
    // Forgetting asks first, and "Cancel" forgets nothing.
    tablet.tap("Home");
    tablet.tap("Forget");
    assert!(tablet.app.words().contains("Forget this network?") && tablet.app.words().contains("“Home”") && tablet.root.join("iwd/known/Home").exists());
    tablet.shot("wifi-forget");
    tablet.answer(false);
    assert!(tablet.app.ask.is_none() && tablet.app.page == Page::Network("Home".into()) && tablet.root.join("iwd/known/Home").exists());
    tablet.tap("Forget");
    tablet.answer(true);
    assert_eq!((tablet.app.page.clone(), tablet.row("Home")), (Page::Wifi, ("wifi-high", "", Tail::Icon("lock-simple"), false)));
    assert!(!tablet.root.join("iwd/known/Home").exists());
}

#[test]
fn wifi_open_hidden_unsupported_and_out_of_reach() {
    let mut tablet = Tablet::new();
    // An open network is joined at a touch.
    tablet.tap("Cafe Corner 2");
    assert_eq!(tablet.app.message(), "Joining Cafe Corner 2…");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.value("Cafe Corner 2")), ("Joined Cafe Corner 2.", "Connected"));
    // A company network cannot be joined: a touch on it does nothing.
    tablet.tap("Office");
    assert!(tablet.app.page == Page::Wifi && tablet.app.job.is_none() && !tablet.file("iwd/log").contains("Office"));
    // A hidden one: its name and password are typed. Enter goes from the name to the password.
    tablet.tap("Join a hidden network");
    tablet.type_text("-x");
    tablet.tap("Join");
    assert!(tablet.app.said == "Type the network’s name." && tablet.app.page == Page::Hidden);
    tablet.press(Key::Backspace);
    tablet.press(Key::Backspace);
    tablet.type_text("Cellar");
    tablet.press(Key::Enter);
    assert!(tablet.app.focus == 1 && tablet.app.job.is_none());
    tablet.type_text("deep down 9");
    tablet.shot("wifi-hidden");
    tablet.tap("Join");
    tablet.wait();
    assert_eq!(tablet.app.said, "Joined Cellar.");
    assert!(tablet.file("iwd/log").contains("--passphrase deep down 9 station wlan0 connect-hidden Cellar\n"));
    assert_eq!(tablet.files_with("deep down 9"), ["iwd/log"]);
    // It is not in the air, but known: listed among the others, and can be forgotten.
    assert_eq!(tablet.row("Cellar"), ("wifi-slash", "Out of reach", Tail::Go, false));
    tablet.tap("Cellar");
    assert_eq!((tablet.labels(), tablet.value("Signal")), (vec!["Signal", "Forget"], "Out of reach"));
    tablet.tap("Forget");
    tablet.answer(true);
    assert!(tablet.app.page == Page::Wifi && !tablet.labels().contains(&"Cellar"));
    // The arrows in the bar ask iwd to look again, and the page looks again by itself soon after.
    let look = tablet.app.hot.tools[0];
    tablet.touch((look.x + look.w / 2, look.y + look.h / 2));
    assert!(tablet.app.said == "Looking for networks…" && tablet.file("iwd/log").contains("station wlan0 scan\n") && tablet.app.wait() == Some(Duration::from_secs(4)));
    fs::write(tablet.root.join("iwd/air"), "Late Arrival|psk|-6600\n").unwrap();
    tablet.tick();
    assert_eq!(tablet.row("Late Arrival"), ("wifi-medium", "", Tail::Icon("lock-simple"), false));
    tablet.tick();
    assert_eq!(tablet.app.wait(), Some(Duration::from_secs(15)));

    // Nothing in reach: the page says so. Many, with long names: sheets, and names cut with dots.
    fs::write(tablet.root.join("iwd/air"), "").unwrap();
    tablet.open(Page::Wifi);
    assert!(tablet.app.words().contains("No networks in reach") && tablet.labels() == ["Wi-Fi", "Cafe Corner 2", "Join a hidden network"], "{}", tablet.app.words());
    tablet.shot("wifi-empty");
    let many: String = (0..17).map(|n| format!("Neighbour {n} with a long name|psk|-{}00\n", 50 + 2 * n)).collect();
    fs::write(tablet.root.join("iwd/air"), format!("abcdefghijklmnopqrstuvwxyz012345|open|-4000\n{many}")).unwrap();
    fs::write(tablet.root.join("iwd/connected"), "abcdefghijklmnopqrstuvwxyz012345\n").unwrap();
    tablet.open(Page::Wifi);
    let layout = tablet.app.layout(1404, 1872);
    assert!(layout.starts.len() == 2 && layout.pager.is_some() && tablet.row("abcdefghijklmnopqrstuvwxyz012345").1 == "Connected");
    tablet.shot("wifi-many");
    // What is on the second sheet is reached with the pager.
    tablet.tap("Join a hidden network");
    assert_eq!(tablet.app.page, Page::Hidden);
    tablet.open(Page::Network("abcdefghijklmnopqrstuvwxyz012345".into()));
    tablet.shot("wifi-long-name");
}

#[test]
fn wifi_off_and_on_is_kept_for_the_next_start() {
    let mut tablet = Tablet::new();
    tablet.tap("Wi-Fi");
    assert_eq!((tablet.row("Wi-Fi").2, tablet.labels().len(), tablet.app.store.get("wifi")), (Tail::Switch(false), 1, "off"));
    assert!(tablet.file("iwd/log").contains("device wlan0 set-property Powered off\n") && tablet.app.wait().is_none() && tablet.app.words().contains("Wi-Fi is off"));
    assert_eq!(tablet.file("cache/mainline/settings/settings.txt").lines().last(), Some("wifi=off"));
    tablet.shot("wifi-off");
    // As after a start with Wi-Fi off: no driver, no iwd. Nothing is asked of iwctl then.
    fs::remove_dir_all(tablet.root.join("sys/class/net/wlan0")).unwrap();
    fs::write(tablet.root.join("iwd/log"), "").unwrap();
    tablet.tap("Display");
    assert_eq!((tablet.icon("Wi-Fi"), tablet.file("iwd/log").as_str()), ("wifi-slash", ""));
    tablet.tap("Wi-Fi");
    tablet.tap("Wi-Fi");
    assert_eq!(tablet.app.message(), "Turning Wi-Fi on…");
    tablet.wait();
    // The system's own script was run, then the radio switched on.
    assert_eq!((tablet.app.message().as_str(), tablet.row("Wi-Fi").2, tablet.app.store.get("wifi")), ("", Tail::Switch(true), "on"));
    assert!(tablet.root.join("iwd/started").exists() && tablet.file("iwd/log").starts_with("device wlan0 set-property Powered on\n"));
    assert!(tablet.labels().contains(&"Home"));
}

#[test]
fn bluetooth_is_off_until_it_is_switched_on_and_has_started() {
    let mut tablet = Tablet::new();
    tablet.tap("Bluetooth");
    assert_eq!((&tablet.app.page, tablet.icon("Bluetooth"), tablet.app.store.get("bluetooth")), (&Page::Bluetooth, "bluetooth-slash", "off"));
    assert_eq!((tablet.labels(), tablet.row("Bluetooth").2, tablet.app.wait()), (vec!["Bluetooth"], Tail::Switch(false), None));
    tablet.shot("bluetooth-off");
    // A radio that does not start is not started at the next start of the tablet either.
    fs::write(tablet.root.join("bt/broken"), "").unwrap();
    tablet.tap("Bluetooth");
    assert_eq!(tablet.app.message(), "Turning Bluetooth on…");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.app.store.get("bluetooth"), tablet.row("Bluetooth").2), ("Bluetooth did not turn on. Try again.", "off", Tail::Switch(false)));
    assert!(!bluetooth_power(&tablet.app.sys.clone(), &mut tablet.app.store, true) && tablet.app.store.get("bluetooth") == "off");
    fs::remove_file(tablet.root.join("bt/broken")).unwrap();
    tablet.tap("Bluetooth");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.app.store.get("bluetooth"), tablet.row("Bluetooth").2, tablet.icon("Bluetooth")), ("", "on", Tail::Switch(true), "bluetooth"));
    assert_eq!(tablet.labels(), ["Bluetooth", "Search", "Receive files"]);
    tablet.shot("bluetooth-none");
    // Off again, by the switch and by the command.
    tablet.tap("Bluetooth");
    tablet.wait();
    assert_eq!((tablet.app.store.get("bluetooth"), tablet.labels()), ("off", vec!["Bluetooth"]));
    let sys = tablet.app.sys.clone();
    assert!(bluetooth_power(&sys, &mut tablet.app.store, true) && tablet.app.store.get("bluetooth") == "on");
    assert!(bluetooth_power(&sys, &mut tablet.app.store, false) && tablet.app.store.get("bluetooth") == "off" && !sys.exists(RADIO));
}

#[test]
fn a_keyboard_is_found_paired_left_and_forgotten() {
    let mut tablet = Tablet::new();
    fs::create_dir_all(tablet.root.join("sys/class/bluetooth/hci0")).unwrap();
    tablet.tap("Bluetooth");
    // A search goes on while its page is open, and says what it finds as it finds it.
    tablet.tap("Search");
    assert_eq!(tablet.app.message(), "Looking for devices…");
    let until = |tablet: &mut Tablet, what: &str, came: &dyn Fn(&Tablet) -> bool| {
        for _ in 0..400 {
            tablet.app.tick(&mut tablet.screen.canvas());
            if came(tablet) {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("it never came: {what}, but {:?}", tablet.app.words());
    };
    until(&mut tablet, "the devices", &|tablet| tablet.labels().contains(&"Desk keyboard"));
    assert_eq!(tablet.labels(), ["Bluetooth", "Desk keyboard", LONG, "Phone", "Search", "Receive files"]);
    tablet.shot("bluetooth-found");
    // The same list again draws nothing.
    let mut canvas = tablet.screen.canvas();
    tablet.app.tick(&mut canvas);
    assert_eq!(canvas.damage(), None);
    let running = |tablet: &Tablet| tablet.file("bt/running").trim().parse::<u32>().unwrap();
    let search = running(&tablet);
    assert!(alive(search));

    // Touching one ends the search and pairs; the code it wants has a page, and a second one replaces the first.
    fs::write(tablet.root.join("bt/codes"), "012345\n678901\n").unwrap();
    tablet.tap("Desk keyboard");
    assert!(!alive(search) && tablet.app.message() == "Pairing with Desk keyboard…");
    until(&mut tablet, "the code", &|tablet| tablet.app.page == Page::Pairing("Desk keyboard".into(), "012345".into(), false));
    assert!(tablet.app.words().contains("012345") && tablet.app.message().is_empty());
    tablet.shot("bluetooth-code");
    fs::write(tablet.root.join("bt/typed"), "").unwrap();
    until(&mut tablet, "the second code", &|tablet| tablet.app.page == Page::Pairing("Desk keyboard".into(), "678901".into(), false));
    // Leaving the page ends the pairing.
    let pairing = running(&tablet);
    tablet.tap("Cancel");
    assert!(!alive(pairing) && tablet.app.job.is_none() && tablet.app.page == Page::Bluetooth);
    tablet.tap("Desk keyboard");
    until(&mut tablet, "the code", &|tablet| matches!(tablet.app.page, Page::Pairing(..)));
    let pairing = running(&tablet);
    tablet.tap("Display");
    assert!(!alive(pairing) && tablet.app.job.is_none());

    // One that is refused, then one that goes well. What BlueZ said, an address in it, is not shown.
    tablet.tap("Bluetooth");
    fs::write(tablet.root.join("bt/refused"), "").unwrap();
    tablet.tap("Desk keyboard");
    tablet.wait();
    assert_eq!((&tablet.app.page, tablet.app.said.as_str()), (&Page::Bluetooth, "Could not pair with Desk keyboard. Switch on its pairing mode and try again."));
    assert!(!tablet.app.words().contains("11:22"));
    tablet.shot("bluetooth-refused");
    fs::remove_file(tablet.root.join("bt/refused")).unwrap();
    fs::write(tablet.root.join("bt/codes"), "").unwrap();
    tablet.tap("Desk keyboard");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.row("Desk keyboard")), ("Paired with Desk keyboard.", ("keyboard", "Connected", Tail::Go, false)));
    tablet.shot("bluetooth-paired");

    // Its own page: left, reached again (not while it is off), and forgotten after a question.
    tablet.tap("Desk keyboard");
    assert_eq!((tablet.app.page.title().as_str(), tablet.value("State"), tablet.labels()), ("Desk keyboard", "Connected", vec!["State", "Disconnect", "Forget"]));
    tablet.shot("bluetooth-keyboard");
    tablet.tap("Disconnect");
    assert_eq!((&tablet.app.page, tablet.value("Desk keyboard")), (&Page::Bluetooth, "Not connected"));
    fs::write(tablet.root.join("bt/away"), "").unwrap();
    tablet.tap("Desk keyboard");
    tablet.tap("Connect");
    tablet.wait();
    assert_eq!(tablet.app.said, "Could not connect to Desk keyboard. Check that it is on and nearby, then try again.");
    fs::remove_file(tablet.root.join("bt/away")).unwrap();
    tablet.tap("Connect");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.value("State")), ("", "Connected"));
    // It goes out of reach by itself: the page finds out when it looks again.
    fs::write(tablet.root.join("bt/list"), "paired\tdev_01\tkeyboard\tDesk keyboard\n").unwrap();
    assert!(tablet.app.wait().is_some());
    tablet.tick();
    assert_eq!(tablet.value("State"), "Not connected");
    tablet.tap("Forget");
    tablet.shot("bluetooth-forget");
    tablet.answer(false);
    assert!(!tablet.file("bt/log").contains("forget"));
    tablet.tap("Forget");
    tablet.answer(true);
    assert_eq!((&tablet.app.page, tablet.labels()), (&Page::Bluetooth, vec!["Bluetooth", "Search", "Receive files"]));
    assert_eq!(tablet.file("bt/log").lines().last(), Some("list"));
    assert!(tablet.file("bt/log").contains("forget dev_01\n"));
}

#[test]
fn a_phone_is_paired_once_its_code_is_compared() {
    let mut tablet = Tablet::new();
    fs::create_dir_all(tablet.root.join("sys/class/bluetooth/hci0")).unwrap();
    fs::write(tablet.root.join("bt/list"), "found\tdev_03\tdevice-mobile\tfiles\tPhone\n").unwrap();
    fs::write(tablet.root.join("bt/same"), "012345\n").unwrap();
    tablet.tap("Bluetooth");
    let compared = |tablet: &mut Tablet| {
        tablet.tap("Phone");
        soon("the code", || tablet.app.job.as_ref().is_some_and(|(_, job)| job.so_far().contains("compare")));
        tablet.tick();
        assert_eq!(tablet.app.page, Page::Pairing("Phone".into(), "012345".into(), true));
    };
    // Not the same: nothing is paired.
    compared(&mut tablet);
    tablet.shot("bluetooth-compare");
    tablet.tap("Cancel");
    assert!(tablet.app.job.is_none() && tablet.file("bt/list").starts_with("found"));
    compared(&mut tablet);
    tablet.tap("Pair");
    assert_eq!((&tablet.app.page, tablet.app.message().as_str()), (&Page::Bluetooth, "Pairing with Phone…"));
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.row("Phone")), ("Paired with Phone.", ("device-mobile", "Paired", Tail::Go, false)));
    // It is connected only to turn pages, once an app on it is ready for that.
    tablet.tap("Phone");
    assert_eq!((tablet.value("State"), tablet.labels()), ("Paired", vec!["State", "Connect", "Forget"]));
    tablet.shot("bluetooth-phone");
    fs::write(tablet.root.join("bt/away"), "").unwrap();
    tablet.tap("Connect");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.value("State")), ("Could not connect to Phone. Check that it is on and nearby, then try again.", "Paired"));
    fs::remove_file(tablet.root.join("bt/away")).unwrap();
    tablet.tap("Connect");
    tablet.wait();
    assert_eq!((tablet.value("State"), tablet.labels()), ("Connected", vec!["State", "Disconnect", "Forget"]));
    tablet.tap("Disconnect");
    assert_eq!(tablet.value("Phone"), "Paired");
}

#[test]
fn files_come_only_after_a_yes() {
    let mut tablet = Tablet::new();
    fs::create_dir_all(tablet.root.join("sys/class/bluetooth/hci0")).unwrap();
    fs::write(tablet.root.join("bt/files"), "Spam.pdf\nPlan.pdf\nMap.pdf\n").unwrap();
    tablet.tap("Bluetooth");
    let ask = |tablet: &mut Tablet, name: &str| {
        let line = format!("Phone\t{name}\n");
        soon(name, || tablet.app.job.as_ref().is_some_and(|(_, job)| job.so_far().contains(&line)));
        tablet.tick();
        let text = &tablet.app.ask.as_ref().expect("a question").0.1;
        assert_eq!(*text, format!("“{name}” from Phone, 2 MB."));
    };
    tablet.tap("Receive files");
    ask(&mut tablet, "Spam.pdf");
    tablet.shot("bluetooth-receive");
    // Put away with Escape, as with "Cancel": the other side hears no, and the next may ask.
    tablet.app.typed(&mut tablet.screen.canvas(), Key::Escape);
    ask(&mut tablet, "Plan.pdf");
    tablet.answer(true);
    assert_eq!((tablet.app.message().as_str(), tablet.file("bt/said").lines().next()), ("Receiving “Plan.pdf”…", Some("no 1")));
    // It still comes when its page is left.
    tablet.tap("Display");
    assert!(tablet.app.job.is_some());
    tablet.tap("Bluetooth");
    fs::write(tablet.root.join("bt/whole"), "").unwrap();
    ask(&mut tablet, "Map.pdf");
    assert_eq!(tablet.app.said, "");
    tablet.answer(false);
    soon("the answers", || tablet.file("bt/said") == "no 1\nyes 2\nno 3\n");
    // With no file on its way the wait ends with the page.
    tablet.tap("Display");
    assert!(tablet.app.job.is_none());
}

#[test]
fn files_are_sent_to_what_takes_them() {
    let mut tablet = Tablet::new();
    fs::create_dir_all(tablet.root.join("sys/class/bluetooth/hci0")).unwrap();
    fs::write(tablet.root.join("bt/list"), "paired\tdev_01\tkeyboard\t-\tDesk keyboard\npaired\tdev_03\tdevice-mobile\tfiles\tPhone\nfound\tdev_04\tlaptop\tfiles\tNot paired\n").unwrap();
    let open = |tablet: &Tablet, files: &[&str]| Settings::send(System::at(&tablet.root, tablet.root.join("bin")), Store::open(tablet.root.join("cache/mainline/settings")), files);
    tablet.app = open(&tablet, &["/files/Document/My plan.pdf"]);
    tablet.app.settle();
    tablet.shot("bluetooth-send");
    assert_eq!((tablet.value("File"), tablet.labels()), ("My plan.pdf", vec!["File", "Phone"]));
    tablet.tap("Phone");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.file("bt/log").lines().filter(|line| line.starts_with("send")).collect::<Vec<_>>()), ("Sent to Phone.", vec!["send dev_03 /files/Document/My plan.pdf"]));
    // Out of reach: said, and it can be tried again.
    fs::write(tablet.root.join("bt/away"), "").unwrap();
    tablet.tap("Phone");
    tablet.wait();
    assert!(tablet.app.said.starts_with("Could not send to Phone.") && tablet.labels().contains(&"Phone"));
    // Nothing that takes files.
    fs::write(tablet.root.join("bt/list"), "").unwrap();
    tablet.app = open(&tablet, &["/a", "/b"]);
    tablet.app.settle();
    assert_eq!((tablet.value("Files"), tablet.labels()), ("2", vec!["Files"]));
}

#[test]
fn the_layout_holds_at_once_and_at_the_next_start() {
    let mut tablet = Tablet::new();
    assert!(sway(&tablet.app.store).ends_with("\ninput type:keyboard xkb_layout us\n"));
    tablet.tap("Display");
    assert_eq!(tablet.chosen("Layout"), "English (US)");
    tablet.tap("Hungarian");
    assert_eq!((tablet.chosen("Layout"), tablet.file("sway").as_str()), ("Hungarian", "input type:keyboard xkb_layout hu\n"));
    assert!(sway(&Store::open(tablet.app.store.folder())).ends_with("\ninput type:keyboard xkb_layout hu\n"));
    // Somebody edited the file: sway gets no line of their making.
    tablet.app.store.set("keyboard_layout", "xx; exec reboot").unwrap();
    assert!(sway(&tablet.app.store).ends_with("\ninput type:keyboard xkb_layout us\n"));
}

#[test]
fn display_settings_reach_the_driver_and_the_next_start() {
    let mut tablet = Tablet::new();
    tablet.tap("Display");
    tablet.shot("display");
    let ebc = tablet.root.join("sys/devices/platform/fdec0000.ebc");
    assert_eq!((tablet.chosen("Screen"), tablet.chosen("Shown"), tablet.chosen("Drawn as"), tablet.row("The page, marked “Sleeping”").2), ("Portrait", "Balanced", "Fine grain", Tail::Tick(true)));
    // Three named choices each, written to the driver's file and kept.
    let mut seen = Vec::new();
    for choice in ["Sooner", "Later", "Balanced"] {
        tablet.tap(choice);
        seen.push((tablet.chosen("Shown").to_string(), tablet.file("sys/devices/platform/fdec0000.ebc/redraw_delay"), tablet.app.store.get("redraw_delay").to_string()));
    }
    let seen: Vec<_> = seen.iter().map(|(shown, file, kept)| (shown.as_str(), file.as_str(), kept.as_str())).collect();
    assert_eq!(seen, [("Sooner", "78", "78"), ("Later", "391", "391"), ("Balanced", "234", "234")]);
    tablet.tap("Pattern");
    assert_eq!((tablet.chosen("Drawn as"), tablet.file("sys/devices/platform/fdec0000.ebc/dithering_method").as_str(), tablet.app.store.get("dither")), ("Pattern", "0", "0"));
    tablet.tap("Grain");
    assert_eq!((tablet.chosen("Drawn as"), tablet.app.store.get("dither")), ("Grain", "1"));
    // A pause from an older version of this program, or the driver's own: the nearest of the three.
    for (frames, shown) in [("0\n", "Sooner"), ("156\n", "Sooner"), ("781\n", "Later"), ("234\n", "Balanced")] {
        fs::write(ebc.join("redraw_delay"), frames).unwrap();
        tablet.open(Page::Display);
        assert_eq!(tablet.chosen("Shown"), shown);
    }

    // Turning asks sway, by the screen's name once the compositor has told it.
    tablet.tap("Landscape");
    assert_eq!((tablet.file("sway").as_str(), tablet.app.store.get("rotation")), ("output * transform normal\n", "landscape"));
    tablet.app.screen(0, "DPI-1");
    assert_eq!(tablet.chosen("Screen"), "Landscape");
    // The one that holds already asks nothing.
    tablet.tap("Landscape");
    assert_eq!(tablet.file("sway").lines().count(), 1);
    tablet.tap("Portrait");
    assert_eq!((tablet.file("sway").lines().last(), tablet.app.store.get("rotation")), (Some("output DPI-1 transform 270"), "portrait"));
    tablet.app.screen(1, "DPI-1");

    // This computer has no screen driver: the page says what to do, not what the driver said,
    // and the choice of picture is kept all the same.
    tablet.tap("Refresh the screen");
    assert_eq!(tablet.app.said, "The screen did not refresh. Try again.");
    tablet.shot("display-error");
    tablet.tap("The page, marked “Sleeping”");
    assert!(tablet.app.said.starts_with("The screen did not take the picture.") && tablet.row("The page, marked “Sleeping”").2 == Tail::Tick(true) && tablet.row("Blank page").2 == Tail::Tick(false));
    // The person's own picture is offered when it is there.
    assert!(!tablet.labels().contains(&"Your picture"));
    fs::write(tablet.root.join("cache/mainline/settings/sleep.png"), png_file(2, 3, png::ColorType::Grayscale, &[0; 6])).unwrap();
    tablet.open(Page::Display);
    tablet.tap("Your picture");
    assert_eq!((tablet.row("Your picture").2, tablet.app.store.get("sleep_picture")), (Tail::Tick(true), "file"));

    // At the next start: the driver is back at its own values, `settings apply` hands it the
    // kept ones and reports the picture it could not hand over here; `settings sway` turns.
    fs::write(ebc.join("redraw_delay"), "234\n").unwrap();
    fs::write(ebc.join("dithering_method"), "2\n").unwrap();
    tablet.app.store.set("redraw_delay", "78").unwrap();
    let (sys, store) = (System::at(&tablet.root, ""), Store::open(tablet.root.join("cache/mainline/settings")));
    let wrong = apply(&sys, &store);
    assert_eq!((tablet.file("sys/devices/platform/fdec0000.ebc/redraw_delay").as_str(), tablet.file("sys/devices/platform/fdec0000.ebc/dithering_method").as_str()), ("78", "1"));
    assert!(wrong.len() == 1 && wrong[0].starts_with("sleep picture: "), "{wrong:?}");
    assert_eq!(sway(&store), "output DPI-1 transform 270\ninput type:keyboard xkb_layout us\n");
    // Nothing kept: the driver's files are not touched, and the one thing handed over is the
    // sleep label that tablets start with (this made-up one has no screen to take it).
    let empty = Store::open(tablet.root.join("nowhere"));
    fs::write(ebc.join("redraw_delay"), "234\n").unwrap();
    let said = apply(&sys, &empty);
    assert!(said.len() == 1 && said[0].starts_with("sleep picture") && tablet.file("sys/devices/platform/fdec0000.ebc/redraw_delay") == "234\n", "{said:?}");

    // Another screen driver: its settings are not offered, and nothing is said about it.
    fs::remove_dir_all(&ebc).unwrap();
    tablet.open(Page::Display);
    assert_eq!(tablet.labels(), ["Portrait", "Landscape", "Refresh the screen", "Blank page", "The page, marked “Sleeping”", "Your picture", "English (US)", "Hungarian"]);

    // The switch for turning with the tablet is there only while the sensor's program runs, off
    // until it is touched, and kept as the line that program reads.
    fs::create_dir_all(tablet.root.join("tmp")).unwrap();
    fs::write(tablet.root.join("tmp/autorotate"), "sensor 0x2\n").unwrap();
    tablet.open(Page::Display);
    assert_eq!((&tablet.labels()[..3], tablet.row("Auto-rotate").2), (&["Portrait", "Landscape", "Auto-rotate"][..], Tail::Switch(false)));
    tablet.tap("Auto-rotate");
    assert!(tablet.row("Auto-rotate").2 == Tail::Switch(true) && tablet.file("cache/mainline/settings/settings.txt").contains("auto_rotate=on\n"));
    tablet.tap("Auto-rotate");
    assert!(tablet.row("Auto-rotate").2 == Tail::Switch(false) && tablet.file("cache/mainline/settings/settings.txt").contains("auto_rotate=off\n"));

    // Sleeping when not used is offered only while the program that does it runs, "never" until
    // chosen, and kept as the line that program reads.
    assert!(!tablet.app.items.iter().any(|item| matches!(item, Item::Choice("When not used", ..))));
    fs::write(tablet.root.join("tmp/sleepd"), "").unwrap();
    tablet.open(Page::Display);
    assert_eq!(tablet.chosen("When not used"), "Never");
    tablet.tap("After 15 minutes");
    assert!(tablet.chosen("When not used") == "After 15 minutes" && tablet.file("cache/mainline/settings/settings.txt").contains("auto_sleep=15\n"));
    tablet.tap("Never");
    assert!(tablet.chosen("When not used") == "Never" && tablet.file("cache/mainline/settings/settings.txt").contains("auto_sleep=never\n"));
    // Staying awake on the charger: off until chosen, and a line of its own for that program.
    assert_eq!(tablet.row("Stay awake while plugged in").2, Tail::Switch(false));
    tablet.tap("Stay awake while plugged in");
    assert!(tablet.row("Stay awake while plugged in").2 == Tail::Switch(true) && tablet.file("cache/mainline/settings/settings.txt").contains("awake_plugged=on\n"));
    tablet.shot("display-sleep");
    tablet.tap("Stay awake while plugged in");
    assert!(tablet.row("Stay awake while plugged in").2 == Tail::Switch(false) && tablet.file("cache/mainline/settings/settings.txt").contains("awake_plugged=off\n"));
}

/// A PNG file of that size and kind.
fn png_file(width: u32, height: u32, kind: png::ColorType, pixels: &[u8]) -> Vec<u8> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(kind);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(pixels).unwrap();
    file
}

#[test]
fn sleep_pictures_lie_as_the_panel_does() {
    let folder = std::env::temp_dir().join(format!("settings-sleep-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    let mut store = Store::open(folder.clone());
    let (wide, high) = PANEL;
    // The box around everything that is not white.
    let dark = |panel: &[u8]| {
        let at: Vec<(usize, usize)> = panel.iter().enumerate().filter(|(_, grey)| **grey != 15).map(|(at, _)| (at % wide, at / wide)).collect();
        let (xs, ys) = (at.iter().map(|at| at.0), at.iter().map(|at| at.1));
        (xs.clone().min().unwrap(), ys.clone().min().unwrap(), xs.max().unwrap() + 1, ys.max().unwrap() + 1)
    };
    let white = sleep_picture(&store, "white").unwrap();
    assert!(white.len() == wide * high && white.iter().all(|grey| *grey == 15));
    // The word, for a tablet held upright: its line runs down the lying panel, in the middle.
    let text = sleep_picture(&store, "text").unwrap();
    let (left, top, right, bottom) = dark(&text);
    assert!(text.iter().all(|grey| [0, 5, 10, 15].contains(grey)));
    // A small label at the foot of the page, which is the lying panel's right edge.
    assert!(right - left == 96 && bottom - top == 360 && left > wide * 7 / 8 && (top + bottom).abs_diff(high) < 4, "{:?}", dark(&text));
    store.set("rotation", "landscape").unwrap();
    let (left, top, right, bottom) = dark(&sleep_picture(&store, "text").unwrap());
    assert!(right - left == 360 && bottom - top == 96 && top > high * 7 / 8, "{left} {top} {right} {bottom}");

    assert!(sleep_picture(&store, "file").is_err() && sleep_picture(&store, "else").is_err());
    // A picture of the page: its top left corner is the lying panel's bottom left.
    let mut page = vec![255u8; high * wide];
    for y in 0..20 {
        page[y * high..y * high + 10].fill(0);
    }
    fs::write(folder.join("sleep.png"), png_file(high as u32, wide as u32, png::ColorType::Grayscale, &page)).unwrap();
    assert_eq!(dark(&sleep_picture(&store, "file").unwrap()), (0, high - 10, 20, high));
    // A lying picture is taken as it is; colours become greys.
    let mut lying = vec![255u8; wide * high * 3];
    lying[..3 * 5].copy_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 128, 128, 128]);
    fs::write(folder.join("sleep.png"), png_file(wide as u32, high as u32, png::ColorType::Rgb, &lying)).unwrap();
    assert_eq!(sleep_picture(&store, "file").unwrap()[..6], [4, 9, 1, 0, 8, 15]);
    // A small one is made as large as fits, in the middle; what is see-through in it is white.
    let small = [[0, 0, 0, 255], [0, 0, 0, 0], [0, 0, 0, 255], [0, 0, 0, 255]].concat();
    fs::write(folder.join("sleep.png"), png_file(2, 2, png::ColorType::Rgba, &small)).unwrap();
    let panel = sleep_picture(&store, "file").unwrap();
    // Upright it fills the page's width (the panel's height); its see-through corner is the page's top right.
    assert_eq!(dark(&panel), ((wide - high) / 2, 0, (wide + high) / 2, high));
    assert_eq!((panel[(wide - high) / 2 + 5], panel[(high - 1) * wide + (wide - high) / 2 + 5], panel[5]), (15, 0, 15));
    fs::write(folder.join("sleep.png"), "not a picture").unwrap();
    assert!(sleep_picture(&store, "file").unwrap_err().contains("sleep.png"));
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn date_and_time() {
    let mut tablet = Tablet::new();
    tablet.tap("Date and time");
    assert_eq!((tablet.value("Now"), tablet.value("Time zone")), ("25 December 2026, 14:30", "UTC"));
    assert_eq!(tablet.chosen("Week starts on"), "Monday");
    tablet.tap("Sunday");
    assert_eq!((tablet.chosen("Week starts on"), Store::open(tablet.app.store.folder()).get("week_start")), ("Sunday", "sunday"));
    tablet.shot("time");
    // The zone is picked from a list of several sheets, and the clock is read under its rule.
    tablet.tap("Time zone");
    assert!(tablet.labels().len() > 50 && tablet.row("UTC") == ("", "", Tail::Tick(true), false) && tablet.row("New York").1 == "America");
    tablet.shot("zones");
    tablet.tap("New York");
    assert_eq!((tablet.app.store.get("timezone"), tablet.value("Time zone")), ("America/New_York", "New York"));
    // The list opens on the sheet with the tick.
    tablet.tap("Time zone");
    assert!(tablet.app.sheet > 0 && tablet.app.layout(1404, 1872).places.iter().any(|place| matches!(&tablet.app.items[place.0], Item::Row { label, .. } if label == "New York")));
    tablet.tap("Budapest");
    assert_eq!((tablet.app.page.clone(), tablet.value("Now"), tablet.value("Time zone")), (Page::Time, "25 December 2026, 15:30", "Budapest"));
    assert_eq!(zones::rule(tablet.app.store.get("timezone")), "CET-1CEST,M3.5.0,M10.5.0/3");
    assert_eq!(tablet.app.wait(), Some(Duration::from_secs(20)));

    // By hand: the fields start with the day and the time now; a wrong date is not handed to the clock.
    tablet.tap("Set by hand");
    assert_eq!((tablet.app.fields[0].text(), tablet.app.fields[1].text()), ("2026-12-25", "15:30"));
    (0..5).for_each(|_| tablet.press(Key::Backspace));
    tablet.type_text("13-02");
    tablet.tap("Set");
    assert!(tablet.app.said.starts_with("Write the date like") && tablet.file("clock-set").is_empty() && tablet.app.page == Page::ByHand);
    tablet.shot("time-by-hand-wrong");
    (0..10).for_each(|_| tablet.press(Key::Backspace));
    // A full stop between the numbers will do.
    tablet.type_text("2027.01.02");
    tablet.press(Key::Enter);
    (0..5).for_each(|_| tablet.press(Key::Backspace));
    // The keyboard went along to the time, whose sign is another.
    tablet.type_text("03:04");
    tablet.shot("time-by-hand");
    tablet.press(Key::Enter);
    assert_eq!((tablet.app.said.as_str(), tablet.file("clock-set").as_str(), tablet.app.page.clone()), ("The clock is set.", "CET-1CEST,M3.5.0,M10.5.0/3|2027-01-02 03:04:00\n", Page::Time));

    // From the network: the same question the system's start asks. Without an answer the page
    // says what to do; what the program said is not shown.
    tablet.tap("Set from the network");
    assert_eq!((tablet.app.wait(), tablet.app.message().as_str()), (Some(Duration::from_millis(300)), "Setting the clock…"));
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.file("ntp-asked").as_str()), ("The clock is set.", "-n -q -p pool.ntp.org\n"));
    fs::write(tablet.root.join("no-network"), "").unwrap();
    tablet.tap("Set from the network");
    tablet.wait();
    assert_eq!(tablet.app.said, "No connection. Turn on Wi-Fi and try again.");
    tablet.shot("time-error");
}

#[test]
fn dates_typed_by_hand() {
    assert_eq!(date_time("2026-12-25 14:30").as_deref(), Some("2026-12-25 14:30:00"));
    // Yesterday is the day before, across months, years and a leap day; no other day is.
    let clock = |day: &str| (day.to_string(), "14:32".to_string(), "24 December 2026".to_string());
    assert_eq!(["2026-12-25", "2026-12-24", "2026-12-23"].map(|day| when("2026-12-25", &clock(day))), ["Today 14:32", "Yesterday 14:32", "24 December 14:32"]);
    assert_eq!([("2027-01-01", "2026-12-31"), ("2028-03-01", "2028-02-29"), ("2027-03-01", "2027-02-28"), ("2027-03-01", "2027-02-27")].map(|(today, day)| when(today, &clock(day)).starts_with("Yesterday")), [true, true, true, false]);
    assert_eq!((day_number("soon"), when("", &clock("2025-12-24"))), (None, "24 December 2026".to_string()));
    assert_eq!((numbers(" 2026.12 25", "-"), numbers("14 30", ":"), numbers("soon", ":")), ("2026-12-25".into(), "14:30".into(), String::new()));
    assert_eq!(date_time(" 2028-02-29  00:00 ").as_deref(), Some("2028-02-29 00:00:00"));
    for wrong in ["", "2026-12-25", "2027-02-29 10:00", "2026-13-01 10:00", "2026-00-10 10:00", "2026-04-31 10:00", "2026-12-25 24:00", "2026-12-25 10:60", "26-12-25 10:00", "2026-12-25 10:00:00", "2026-12-25-1 10:00", "1999-12-25 10:00", "2026-1x-25 10:00", "2026-12-25 +1:00", "2026-12-25T10:00"] {
        assert_eq!(date_time(wrong), None, "{wrong}");
    }
}

#[test]
fn the_boot_menus_wait_is_offered_where_there_is_one() {
    let mut tablet = Tablet::new();
    tablet.open(Page::Power);
    assert!(!tablet.app.items.iter().any(|item| matches!(item, Item::Choice("Wait time", ..))));
    fs::create_dir_all(tablet.root.join("cache/mainline")).unwrap();
    fs::write(tablet.root.join("cache/mainline/boot-menu-on"), "").unwrap();
    tablet.open(Page::Power);
    assert_eq!(tablet.chosen("Wait time"), "5 s");
    tablet.tap("30 s");
    // The very line that the image's init looks for.
    assert!(tablet.chosen("Wait time") == "30 s" && tablet.file("cache/mainline/settings/settings.txt").contains("boot_wait=30\n"));
    tablet.shot("power-boot-menu");
    tablet.tap("Off");
    assert!(tablet.chosen("Wait time") == "Off" && tablet.file("cache/mainline/settings/settings.txt").contains("boot_wait=0\n"));
    assert!(tablet.app.words().contains("Linux starts without asking."));
    tablet.shot("power-boot-menu-off");
}

#[test]
fn power_asks_first_and_restarts_either_way() {
    let mut tablet = Tablet::new();
    tablet.tap("Power");
    tablet.shot("power");
    // No sleep: this system has none yet.
    assert_eq!(tablet.labels(), ["Restart", "Restart into Android", "Continue where I left off"]);
    assert_eq!(tablet.app.wait(), None);
    // A restart is asked about first; "Cancel", or a touch beside the question, lets it be.
    tablet.tap("Restart");
    assert!(tablet.app.words().contains("Restart the tablet?") && !tablet.root.join("restarts").exists());
    tablet.shot("power-ask");
    tablet.answer(false);
    assert!(tablet.app.ask.is_none() && !tablet.root.join("restarts").exists());
    tablet.tap("Restart");
    tablet.touch((700, 1800));
    assert!(tablet.app.ask.is_none() && !tablet.root.join("restarts").exists());
    // While it is asked, a touch where a row is under it does not reach the row.
    tablet.tap("Restart");
    tablet.tap("Restart into Android");
    assert!(tablet.app.ask.is_none() && !tablet.root.join("restarts").exists());
    tablet.tap("Restart");
    tablet.answer(true);
    assert_eq!(tablet.file("restarts"), "restart\n");
    // Into Android: the same program, told so.
    tablet.tap("Restart into Android");
    assert!(tablet.app.words().contains("Restart into Android?") && tablet.app.words().contains("Supernote software"));
    tablet.shot("power-ask-android");
    tablet.answer(true);
    assert_eq!(tablet.file("restarts"), "restart\nrestart android\n");
    // One that does not happen is said in the person's words.
    fs::write(tablet.root.join("bin/restart"), "#!/bin/sh\necho 'reboot: Operation not permitted'\nexit 1\n").unwrap();
    tablet.tap("Restart");
    tablet.answer(true);
    assert_eq!(tablet.app.said, "The tablet did not restart. Try again.");
}

#[test]
fn the_power_menu_shuts_down_restarts_or_lets_it_be() {
    let tablet = Tablet::new();
    let mut screen = Image::new(1404, 1872);
    let mut show = |name: &str, menu: &mut power::Menu, button: Option<usize>| {
        menu.draw(&mut screen.canvas());
        let at = button.map_or((30, 1800), |number| {
            let place = kit::ask(&mut Image::new(1404, 1872).canvas(), "Power", "Shut down or restart the tablet?", &["Cancel", "Restart", "Shut down"])[number];
            (place.x + place.w / 2, place.y + place.h / 2)
        });
        if let Some(folder) = std::env::var_os("SETTINGS_SHOTS") {
            fs::write(Path::new(&folder).join(format!("power-menu-{name}.ppm")), screen.canvas().ppm()).unwrap();
        }
        menu.touch(&mut screen.canvas(), at);
        menu.running()
    };
    let menu = || power::Menu::new(System::at(&tablet.root, tablet.root.join("bin")));
    // "Cancel", a touch beside the panel and Esc close it, and nothing else happens.
    assert!(!show("asks", &mut menu(), Some(0)) && !show("asks", &mut menu(), None));
    let mut left = menu();
    left.typed(&mut Image::new(1404, 1872).canvas(), Key::Enter);
    assert!(left.running());
    left.typed(&mut Image::new(1404, 1872).canvas(), Key::Escape);
    assert!(!left.running() && tablet.file("restarts").is_empty());
    // The other two go ahead at once, and the menu stays to say so.
    assert!(show("asks", &mut menu(), Some(1)));
    assert_eq!(tablet.file("restarts"), "restart\n");
    let mut off = menu();
    assert!(show("asks", &mut off, Some(2)));
    assert_eq!(tablet.file("restarts"), "restart\nrestart off\n");
    off.draw(&mut Image::new(1404, 1872).canvas());
    show("says", &mut off, None);
    // Not in the middle of an update, and a failure is said in the person's words.
    let sys = System::at(&tablet.root, tablet.root.join("bin"));
    fs::write(tablet.root.join("sys/power/wake_lock"), "upgrade\n").unwrap();
    assert_eq!(power::go_down(&sys, &["off"]), "Updates are being installed. Try again in a moment.");
    assert_eq!(tablet.file("restarts"), "restart\nrestart off\n");
    fs::write(tablet.root.join("sys/power/wake_lock"), "").unwrap();
    fs::write(tablet.root.join("bin/restart"), "#!/bin/sh\nexit 1\n").unwrap();
    assert_eq!(power::go_down(&sys, &["off"]), "The tablet did not shut down. Try again.");
}

#[test]
fn what_the_tablet_starts_with_is_kept_for_the_home_screen() {
    let mut tablet = Tablet::new();
    tablet.tap("Power");
    let row = "Continue where I left off";
    // On until it is switched off: nothing is kept, which the home screen reads as on.
    assert!(tablet.row(row).2 == Tail::Switch(true) && tablet.app.store.stored("open_last").is_none());
    // Off, at once and without a question, as the line the home screen reads at the next start.
    tablet.tap(row);
    assert!(tablet.row(row).2 == Tail::Switch(false) && tablet.app.ask.is_none() && tablet.app.said.is_empty());
    assert!(tablet.file("cache/mainline/settings/settings.txt").contains("open_last=off\n"));
    assert_eq!(Store::open(tablet.root.join("cache/mainline/settings")).get("open_last"), "off");
    // And on again.
    tablet.tap(row);
    assert!(tablet.row(row).2 == Tail::Switch(true) && tablet.file("cache/mainline/settings/settings.txt").contains("open_last=on\n"));
    tablet.shot("power-start");
}

#[test]
fn storage_and_system_show_no_identifiers() {
    let mut tablet = Tablet::new();
    fs::write(tablet.root.join("cache/mainline/files/Note/Work/Big.note"), vec![0; 2 << 20]).unwrap();
    fs::write(tablet.root.join("android/nomad-linux/usr/lib/libgallium.so"), vec![0; 5 << 20]).unwrap();
    tablet.tap("Storage");
    tablet.shot("storage");
    assert_eq!(tablet.labels(), ["Free", "Notebooks", "Documents", "System"]);
    assert_eq!((tablet.value("Free"), tablet.value("Notebooks"), tablet.value("Documents"), tablet.value("System")), ("1.4 GB of 1.9 GB", "2 MB", "1 KB", "5 MB"));
    tablet.back();
    // The storage chip's own word on its wear, where it gives one: the worse of its two estimates.
    fs::create_dir_all(tablet.root.join("sys/block/mmcblk0/device")).unwrap();
    fs::write(tablet.root.join("sys/block/mmcblk0/device/life_time"), "0x01 0x03\n").unwrap();
    tablet.tap("Storage");
    assert_eq!(tablet.value("Wear"), "20 to 30 % of its life used");
    assert_eq!((wear("0x01 0x01"), wear("0x0b 0x02"), wear("0x00 0x00"), wear("")), (Some("Under 10 % of its life used".into()), Some("Past its rated life".into()), None, None));
    // Storage has a row of that name.
    tablet.open(Page::System);
    tablet.shot("system");
    assert_eq!(tablet.labels(), ["Tablet", "System", "Kernel", "Updates", "Licences"]);
    assert_eq!((tablet.value("Tablet"), tablet.value("System"), tablet.value("Kernel")), ("Supernote Nomad", "Alpine Linux 3.25.0", "Linux 7.4.0"));
    tablet.tap("Licences");
    tablet.shot("licences");
    assert_eq!((tablet.value("Atkinson Hyperlegible Next"), tablet.value("Phosphor Icons"), tablet.value("The tablet’s programs")), ("SIL Open Font License 1.1", "MIT", "Apache-2.0"));
    tablet.back();
    assert_eq!(tablet.app.page, Page::System);

    // The device's serial number and network address are on no page and in no file of ours.
    for page in pages() {
        tablet.open(page);
        assert!(!tablet.app.words().contains("SN1234") && !tablet.app.words().to_lowercase().contains("aa:bb"), "{}", tablet.app.words());
    }
    assert_eq!(tablet.files_with("SN1234"), ["proc/device-tree/serial-number"]);
    assert_eq!(tablet.files_with("aa:bb"), ["sys/class/net/wlan0/address"]);
}

#[test]
fn updates_are_looked_for_and_installed() {
    let mut tablet = Tablet::new();
    fs::write(tablet.root.join("iwd/connected"), "Home\n").unwrap();
    fs::write(tablet.root.join("updates"), "").unwrap();
    // Nobody has looked yet: the page says so, and asks no server by itself.
    tablet.tap("System");
    tablet.tap("Updates");
    assert!(tablet.value("Last checked") == "Never" && tablet.app.words().contains("No updates"));
    assert_eq!((tablet.labels(), tablet.file("apk-log").as_str()), (vec!["Last checked", "Check for updates"], "apk --no-network list --upgradable\n"));
    tablet.shot("updates-none");
    // Found: our own programs first and under their own names, then the system's packages.
    tablet.tap("Check for updates");
    assert_eq!(tablet.app.message(), "Checking for updates…");
    tablet.wait();
    assert_eq!(tablet.labels(), ["Last checked", "Update all", "Check for updates", "Home", "Reader", "busybox", "libncursesw"]);
    assert_eq!((tablet.value("Reader"), tablet.value("busybox"), tablet.value("libncursesw")), ("2027.01.02.0930", "1.38.0-r13", "6.6_p20261114-r0"));
    assert!(tablet.app.store.get("updates_checked").parse::<u64>().unwrap() > 1_798_000_000 && tablet.app.said.is_empty());
    tablet.app.store.set("updates_checked", "1798205400").unwrap();
    tablet.open(Page::Updates);
    assert_eq!(tablet.value("Last checked"), "Today 13:30");
    tablet.shot("updates");
    // Without a network neither of the two goes, and both say so; what is known stays.
    fs::write(tablet.root.join("no-network"), "").unwrap();
    fs::remove_file(tablet.root.join("iwd/connected")).unwrap();
    for button in ["Check for updates", "Update all"] {
        tablet.tap(button);
        tablet.wait();
        assert_eq!((tablet.app.said.as_str(), tablet.labels().len()), (NO_CONNECTION, 7), "{button}");
    }
    assert_eq!(tablet.app.store.get("updates_checked"), "1798205400");
    // With one, a server may still be out of reach.
    fs::write(tablet.root.join("iwd/connected"), "Home\n").unwrap();
    tablet.tap("Check for updates");
    tablet.wait();
    assert_eq!(tablet.app.said, "Could not check for updates. Try again later.");
    tablet.tap("Update all");
    tablet.wait();
    assert_eq!(tablet.app.said, "The updates could not be installed. Try again later.");
    // Installed: nothing is left to do but a restart, which is asked about as on its own page.
    fs::remove_file(tablet.root.join("no-network")).unwrap();
    fs::write(tablet.root.join("hold"), "").unwrap();
    fs::write(tablet.root.join("var/log/upgrade.log"), "(9/9) Upgrading of another day\n").unwrap();
    tablet.open(Page::Updates);
    tablet.tap("Update all");
    assert!(tablet.labels().is_empty() && tablet.app.words().contains("Installing updates"));
    // The bar begins empty, whatever an earlier log says, and goes on with the packages.
    assert!(tablet.app.items.iter().any(|item| matches!(item, Item::Progress(0, 1))));
    tablet.shot("updates-begun");
    for _ in 0..1000 {
        tablet.tick();
        assert!(tablet.labels().is_empty() && tablet.app.facts.progress != Some((8, 9)));
        if tablet.app.facts.progress == Some((2, 4)) {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(tablet.app.items.iter().any(|item| matches!(item, Item::Progress(2, 4))));
    tablet.shot("updates-installing");
    fs::remove_file(tablet.root.join("hold")).unwrap();
    tablet.wait();
    assert_eq!(tablet.labels(), ["Last checked", "Restart", "Check for updates"]);
    tablet.shot("updates-installed");
    // Another run of this program finds them being installed: no buttons, no restart in the middle, and a look now
    // and then until it is over.
    fs::write(tablet.root.join("sys/power/wake_lock"), "other upgrade\n").unwrap();
    tablet.open(Page::Updates);
    assert!(tablet.labels().is_empty() && tablet.app.wait() == Some(Duration::from_secs(5)));
    fs::write(tablet.root.join("var/log/upgrade.log"), "(1/4) Upgrading one\n(2/4) Upgrading two\n(3/4) Upgrading three\n(4/4) Upgrading four\n").unwrap();
    tablet.tick();
    assert!(tablet.app.items.iter().any(|item| matches!(item, Item::Progress(3, 4))));
    tablet.tap("Power");
    tablet.tap("Restart");
    tablet.answer(true);
    assert!(tablet.app.said == "Updates are being installed. Try again in a moment." && !tablet.root.join("restarts").exists());
    tablet.open(Page::Updates);
    fs::write(tablet.root.join("sys/power/wake_lock"), "\n").unwrap();
    tablet.tick();
    tablet.tap("Restart");
    tablet.answer(true);
    assert_eq!(tablet.file("restarts"), "restart\n");
    assert!(updates("").is_empty() && updates("ERROR: Unable to lock database\nx [upgradable from: y]\n").is_empty());
}

#[test]
fn progress_of_an_upgrade_from_its_log() {
    // As apk 3 writes it when there is a newer apk too: that one comes first, with a count of its own.
    let first = "Preupgrading:\n(1/2) Upgrading libapk (3.0.9-r0 -> 3.0.15-r0)\n(2/2) Upgrading apk-tools (3.0.9-r0 -> 3.0.15-r0)\n";
    let then = "Executing busybox-1.37.0-r30.trigger\nContinuing with the main upgrade transaction:\n";
    let main = "( 1/27) Upgrading alpine-baselayout-data (3.7.2-r0 -> 3.7.2-r1)\n  Installing file to etc/hosts.apk-new\n( 2/27) Upgrading musl (1.2.5-r24 -> 1.2.6-r5)\n";
    assert_eq!((progress(""), progress(first), progress(&format!("{first}{then}"))), (None, None, None));
    assert_eq!((progress(&format!("{first}{then}{main}")), progress(main)), (Some((1, 27)), Some((1, 27))));
    assert_eq!(progress("(27/27) Upgrading pyc (3.12 -> 3.14)\n  Executing pyc.post-upgrade\n(1/0) odd\n(x/y)\n(3\nOK: 64.4 MiB in 46 packages"), Some((26, 27)));
}

#[test]
fn battery_level_health_and_the_charge_limit() {
    let mut tablet = Tablet::new();
    let supply = |tablet: &Tablet, file: &str, text: &str| fs::write(tablet.root.join("sys/class/power_supply").join(file), text).unwrap();
    let kept = |tablet: &Tablet| tablet.file("cache/mainline/settings/settings.txt");
    // The list shows the level, between storage and power: three bars of four at 73 %.
    assert_eq!(tablet.icon("Battery"), "battery-high");
    tablet.tap("Battery");
    tablet.shot("battery");
    assert_eq!(tablet.labels(), ["Level", "State", "Health", "Stop charging at 80 %"]);
    // Health: 2480 of the 2700 it held when new.
    assert_eq!((tablet.value("Level"), tablet.value("State"), tablet.value("Health"), tablet.row("Stop charging at 80 %").2), ("73 %", "On battery", "92 %", Tail::Switch(false)));
    assert_eq!(tablet.app.wait(), Some(Duration::from_secs(20)));
    // In a person's words: none of the chip's.
    let words = tablet.app.words();
    assert!(["mAh", "µ", "SoC", "threshold", "Discharging", "3912", "182"].iter().all(|word| !words.contains(word)) && words.contains("lasts more years") && words.contains("Android"), "{words}");

    // The switch: the kernel's file for now, the settings' line for the system's next start.
    assert_eq!((Store::open(tablet.root.join("cache/mainline/settings")).get("charge_limit"), kept(&tablet).contains("charge_limit")), ("100", false));
    tablet.tap("Stop charging at 80 %");
    assert_eq!((tablet.row("Stop charging at 80 %").2, tablet.file("sys/class/power_supply/rk817-battery/charge_control_end_threshold").as_str()), (Tail::Switch(true), "80"));
    assert!(kept(&tablet).contains("charge_limit=80\n") && tablet.app.said.is_empty());
    tablet.shot("battery-limit");
    // After a restart the choice is read back from the file, and the page shows what the chip was told.
    assert_eq!(Store::open(tablet.root.join("cache/mainline/settings")).get("charge_limit"), "80");
    tablet.app = Settings::new(System::at(&tablet.root, tablet.root.join("bin")), Store::open(tablet.root.join("cache/mainline/settings")));
    tablet.open(Page::Battery);
    assert_eq!(tablet.row("Stop charging at 80 %").2, Tail::Switch(true));

    // A charger goes in: seen at the page's next look, here and on the first page.
    supply(&tablet, "rk817-battery/status", "Charging\n");
    supply(&tablet, "rk817-battery/capacity", "79\n");
    supply(&tablet, "rk817-charger/online", "1\n");
    tablet.tick();
    assert_eq!((tablet.value("Level"), tablet.value("State")), ("79 %", "Charging"));
    tablet.shot("battery-charging");
    assert_eq!(tablet.icon("Battery"), "battery-charging");
    // The limit holds: the charger is in and nothing flows, whichever way the chip words that.
    for status in ["Not charging\n", "Discharging\n"] {
        supply(&tablet, "rk817-battery/status", status);
        supply(&tablet, "rk817-battery/capacity", "80\n");
        tablet.open(Page::Battery);
        assert_eq!((tablet.value("Level"), tablet.value("State"), tablet.row("Stop charging at 80 %").2), ("80 %", "Plugged in, not charging", Tail::Switch(true)));
    }
    tablet.shot("battery-holding");
    assert_eq!(tablet.icon("Battery"), "battery-high");
    // Off again: both say 100, and the battery fills.
    tablet.tap("Battery");
    tablet.tap("Stop charging at 80 %");
    assert_eq!((tablet.row("Stop charging at 80 %").2, tablet.file("sys/class/power_supply/rk817-battery/charge_control_end_threshold").as_str()), (Tail::Switch(false), "100"));
    assert!(kept(&tablet).contains("charge_limit=100\n") && !kept(&tablet).contains("charge_limit=80"));
    supply(&tablet, "rk817-battery/status", "Full\n");
    supply(&tablet, "rk817-battery/capacity", "100\n");
    tablet.tick();
    assert_eq!((tablet.value("Level"), tablet.value("State")), ("100 %", "Full"));
    // A chip that refuses: said in a person's words, and not kept.
    fs::set_permissions(tablet.root.join("sys/class/power_supply/rk817-battery/charge_control_end_threshold"), fs::Permissions::from_mode(0o444)).unwrap();
    tablet.tap("Stop charging at 80 %");
    assert_eq!((tablet.app.said.as_str(), tablet.row("Stop charging at 80 %").2, kept(&tablet).contains("charge_limit=100\n")), ("This could not be changed. Try again.", Tail::Switch(false), true));

    // Health only from two numbers that make sense: a chip that has not learned yet says 0 or
    // nothing; a battery that holds more than when new is at 100 %.
    for (full, health) in [("0\n", None), ("\n", None), ("soon\n", None), ("2751000\n", Some("100 %")), ("1350000\n", Some("50 %")), ("13499\n", Some("0 %"))] {
        supply(&tablet, "rk817-battery/charge_full", full);
        tablet.open(Page::Battery);
        assert_eq!(tablet.labels().contains(&"Health").then(|| tablet.value("Health")), health, "{full:?}");
    }
    fs::remove_file(tablet.root.join("sys/class/power_supply/rk817-battery/charge_full")).unwrap();
    supply(&tablet, "rk817-battery/status", "Unknown\n");
    tablet.open(Page::Battery);
    assert_eq!(tablet.labels(), ["Level", "Stop charging at 80 %"]);
    supply(&tablet, "rk817-battery/charge_full", "2480000\n");
    supply(&tablet, "rk817-battery/charge_full_design", "0\n");
    tablet.open(Page::Battery);
    assert_eq!(tablet.labels(), ["Level", "Stop charging at 80 %"]);
    // An older driver without the limit: no switch, and no words about one.
    fs::remove_file(tablet.root.join("sys/class/power_supply/rk817-battery/charge_control_end_threshold")).unwrap();
    tablet.open(Page::Battery);
    assert!(tablet.labels() == ["Level"] && !tablet.app.words().contains("harging"), "{}", tablet.app.words());
    tablet.shot("battery-bare");
    // The picture in the list at the left follows the level, a bar a quarter.
    assert_eq!([(Some(100), false), (Some(88), false), (Some(87), false), (Some(62), false), (Some(37), false), (Some(12), false), (Some(0), false), (None, false), (Some(5), true)].map(|(level, charging)| battery_icon(level, charging)), ["battery-full", "battery-full", "battery-high", "battery-medium", "battery-low", "battery-empty", "battery-empty", "battery-empty", "battery-charging"]);

    // No driver for the power chip: no row in the list, and nothing to say.
    fs::remove_dir_all(tablet.root.join("sys/class/power_supply")).unwrap();
    tablet.open(Page::Display);
    tablet.tick();
    assert_eq!(tablet.app.side().iter().map(|(_, page)| page.title()).collect::<Vec<_>>(), ["Wi-Fi", "Bluetooth", "Display", "Side strips", "Date and time", "Cloud", "Storage", "Power", "System"]);
    tablet.shot("no-battery");
    tablet.open(Page::Battery);
    assert!(tablet.app.items.is_empty());
}

#[test]
fn koreaders_sync_logs_in_and_out() {
    let mut tablet = Tablet::new();
    tablet.tap("Cloud");
    assert_eq!(tablet.value("KOReader sync"), "Not logged in");
    tablet.tap("KOReader sync");
    tablet.shot("reading-logged-out");
    // Another server, and with nothing typed the usual one.
    let usual = store::default("kosync_server");
    for (typed, kept) in [("books.example.com", "books.example.com"), ("", usual)] {
        tablet.tap("Server");
        tablet.app.fields[0].clear();
        tablet.type_text(typed);
        tablet.tap("Use");
        assert_eq!((tablet.app.page.clone(), tablet.value("Server")), (Page::Reading, kept));
    }
    tablet.tap("Log in");
    // What the reader says is shown if it is meant for people.
    for (name, password, said) in [("", "x", "Type the name and the password."), ("ann", "wrong", "The name or the password is wrong."), ("", "broken", "Could not log in. Try again later.")] {
        tablet.app.focus = 0;
        tablet.type_text(name);
        tablet.press(Key::Enter);
        tablet.type_text(password);
        tablet.press(Key::Enter);
        assert!(tablet.app.message() == "Logging in…" && tablet.app.fields[1].text().is_empty());
        tablet.wait();
        assert_eq!((tablet.app.page.clone(), tablet.app.said.as_str()), (Page::ReadingLogin, said));
    }
    tablet.app.focus = 1;
    tablet.type_text("right horse");
    tablet.press(Key::Enter);
    tablet.wait();
    assert_eq!((tablet.app.page.clone(), tablet.app.said.as_str(), tablet.value("Logged in as"), tablet.value("Server")), (Page::Reading, "Logged in.", "ann", usual));
    tablet.shot("reading-logged-in");
    // Nothing that was typed is among the program's arguments; the password is nowhere, the key in one place.
    assert!(!tablet.file("reading").contains("ann") && tablet.files_with("right horse").is_empty());
    assert_eq!(tablet.files_with("made-up-key"), ["cache/mainline/settings/kosync.txt"]);
    tablet.open(Page::Cloud);
    assert_eq!(tablet.value("KOReader sync"), "ann");
    tablet.tap("KOReader sync");
    tablet.tap("Log out");
    tablet.answer(true);
    tablet.wait();
    assert_eq!((tablet.app.page.clone(), tablet.app.said.as_str(), tablet.files_with("made-up-key").len()), (Page::Reading, "Logged out.", 0));
}

#[test]
fn cloud_logs_in_syncs_and_logs_out() {
    let mut tablet = Tablet::new();
    fs::write(tablet.root.join("iwd/connected"), "Home\n").unwrap();
    tablet.tap("Cloud");
    tablet.shot("cloud-logged-out");
    assert_eq!((tablet.value("Log in"), tablet.value("Last sync"), tablet.labels().contains(&"Result")), ("Not logged in", "Never", false));
    // Without a login no sync is started.
    tablet.tap("Sync now");
    assert!(tablet.app.said == "Log in to sync." && tablet.app.job.is_none() && !tablet.file("cloud").contains("sync"));

    tablet.tap("Log in");
    tablet.tap("Log in");
    assert!(tablet.app.said == "Type your e-mail and your password." && tablet.app.job.is_none());
    tablet.type_text("me@example.com");
    tablet.press(Key::Enter);
    tablet.type_text("wrong");
    tablet.shot("login");
    tablet.tap("Log in");
    assert!(tablet.app.fields[1].text().is_empty() && tablet.app.message() == "Logging in…");
    tablet.wait();
    // What the cloud said about it is not shown; the e-mail stays for another try.
    assert_eq!((tablet.app.page.clone(), tablet.app.said.as_str(), tablet.app.fields[0].text()), (Page::Login, "Could not log in. Check the e-mail and the password.", "me@example.com"));
    tablet.shot("login-wrong");

    // The account and password are typed to the program: they are not among its arguments.
    // The password is in no file afterwards, the account only where it is kept to be shown.
    tablet.type_text("right horse");
    tablet.press(Key::Enter);
    tablet.wait();
    assert_eq!((tablet.app.page.clone(), tablet.app.said.as_str(), tablet.value("Logged in as")), (Page::Cloud, "Logged in.", "me@example.com"));
    assert!(tablet.file("cloud").contains("login --stdin\n") && tablet.files_with("right horse").is_empty());
    assert_eq!(tablet.files_with("me@example.com"), ["cache/mainline/settings/settings.txt"]);
    assert!(!tablet.app.words().contains("right horse") && !tablet.app.words().contains("made-up-key") && !tablet.labels().contains(&"Log in"));
    // The key is kept by the cloud program, in the state folder, where it survives a restart.
    assert_eq!(tablet.files_with("made-up-key"), ["cache/mainline/settings/sncloud/token"]);

    // First what would change, as a list of names; then the sync itself, and what it did.
    tablet.tap("Preview");
    assert_eq!(tablet.app.message(), "Checking…");
    tablet.wait();
    assert_eq!((tablet.app.page.clone(), tablet.labels()), (Page::Changes, vec!["Plan.note", "b.notes", "Old paper.pdf"]));
    assert_eq!((tablet.row("Plan.note"), tablet.row("b.notes"), tablet.row("Old paper.pdf")), (("download-simple", "Download", Tail::None, false), ("upload-simple", "Upload", Tail::None, false), ("trash", "Delete here", Tail::None, false)));
    tablet.shot("cloud-changes");
    tablet.back();
    assert_eq!((tablet.app.page.clone(), tablet.value("Last sync")), (Page::Cloud, "Never"));
    tablet.tap("Sync now");
    assert_eq!(tablet.app.message(), "Syncing…");
    // Meanwhile nothing else is started.
    tablet.tap("Sync now");
    assert_eq!(tablet.app.said, "Still busy. Try again in a moment.");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.value("Last sync"), tablet.value("Result")), ("13 downloaded.", "Today 14:32", "13 downloaded"));
    // Until the owner says otherwise a sync changes nothing in the cloud, and fetches the notebooks only.
    let folder = tablet.files();
    assert!(tablet.file("cloud").contains(&format!("sync --dry-run --download-only {folder} Note\n")) && tablet.file("cloud").contains(&format!("\nsync --download-only {folder} Note\n")), "{}", tablet.file("cloud"));
    assert_eq!(tablet.chosen("Direction"), "Download only");
    tablet.tap("Both ways");
    assert_eq!((tablet.chosen("Direction"), tablet.app.store.get("sync_direction")), ("Both ways", "both"));
    tablet.tap("Sync now");
    tablet.wait();
    assert!(tablet.file("cloud").contains(&format!("\nsync {folder} Note\n")), "{}", tablet.file("cloud"));
    tablet.shot("cloud");

    // When it last went well, as a person says it: today, another day, another year.
    let status = tablet.root.join("cache/mainline/settings/sncloud/status");
    for (at, shown) in [(1798153920, "Yesterday 23:12"), (1798016700, "23 December 09:05"), (1766673000, "25 December 2025")] {
        fs::write(&status, format!("state=ok\nlast_ok={at}\ndownloaded=0\nuploaded=2\nconflicts=1\n")).unwrap();
        tablet.open(Page::Cloud);
        assert_eq!((tablet.value("Last sync"), tablet.value("Result")), (shown, "2 uploaded, 1 kept twice"));
        tablet.shot(&format!("cloud-{}", shown.split(' ').next().unwrap().to_lowercase()));
    }
    // Files of a kind the cloud does not take stay here: said in plain words, and no failure.
    fs::write(tablet.root.join("cloud-picky"), "").unwrap();
    tablet.tap("Sync now");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.value("Result"), tablet.value("Last sync")), ("2 uploaded, 1 kept on this tablet.", "2 uploaded, 1 kept on this tablet", "Today 14:32"));
    assert!(!tablet.app.words().contains("notes") && !tablet.app.words().contains("kind") && !tablet.app.words().contains("skipped"), "{}", tablet.app.words());
    tablet.shot("cloud-kept-here");
    fs::remove_file(tablet.root.join("cloud-picky")).unwrap();
    fs::write(tablet.root.join("cloud-same"), "").unwrap();
    tablet.tap("Sync now");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.value("Result")), ("Nothing new.", "Nothing new"));
    tablet.tap("Preview");
    tablet.wait();
    assert!(tablet.app.page == Page::Changes && tablet.app.words().contains("Nothing would change") && tablet.labels().is_empty());
    tablet.shot("cloud-no-changes");
    tablet.back();

    // A sync that fails: the page says what to do. What the cloud program said is for the log.
    fs::write(tablet.root.join("cloud-broken"), "").unwrap();
    tablet.tap("Sync now");
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.value("Result"), tablet.value("Last sync")), ("Sync did not finish. Try again later.", "Did not finish", "Today 14:32"));
    assert!(!tablet.app.words().contains("listed") && !tablet.app.words().contains("sncloud"));
    tablet.shot("cloud-error");
    tablet.tap("Preview");
    tablet.wait();
    assert_eq!((tablet.app.page.clone(), tablet.app.said.as_str()), (Page::Cloud, "Could not check. Try again later."));
    fs::remove_file(tablet.root.join("iwd/connected")).unwrap();
    tablet.tap("Sync now");
    tablet.wait();
    assert_eq!(tablet.app.said, "No connection. Turn on Wi-Fi and try again.");
    fs::remove_file(tablet.root.join("cloud-broken")).unwrap();

    // Logging out asks first.
    tablet.tap("Log out");
    assert!(tablet.app.words().contains("Log out?") && tablet.app.job.is_none());
    tablet.shot("cloud-log-out");
    tablet.answer(false);
    assert_eq!(tablet.value("Logged in as"), "me@example.com");
    tablet.tap("Log out");
    tablet.answer(true);
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.value("Log in"), tablet.app.store.get("cloud_account")), ("Logged out.", "Not logged in", ""));
    assert!(tablet.files_with("made-up-key").is_empty() && tablet.files_with("me@example.com").is_empty());

    // An account the cloud wants a code for: the program asks, a page for the code opens, a
    // wrong code is asked for again, the right one logs in.
    let tick_until = |tablet: &mut Tablet, what: &str, came: &dyn Fn(&Tablet) -> bool| {
        for _ in 0..400 {
            thread::sleep(Duration::from_millis(5));
            tablet.app.tick(&mut tablet.screen.canvas());
            if came(tablet) {
                return;
            }
        }
        panic!("never came: {what}; the page says {:?}", tablet.app.message());
    };
    let begin = |tablet: &mut Tablet| {
        tablet.type_text("new@example.com");
        tablet.press(Key::Enter);
        tablet.type_text("right horse");
        tablet.press(Key::Enter);
    };
    tablet.tap("Log in");
    begin(&mut tablet);
    tick_until(&mut tablet, "the page for the code", &|tablet| tablet.app.page == Page::Code);
    assert!(tablet.app.job.is_some() && tablet.app.message().is_empty() && tablet.app.words().contains("sent a code to your e-mail"));
    tablet.shot("login-code");
    // Going back gives the login up: nothing waits behind the page.
    tablet.back();
    assert!(tablet.app.page == Page::Login && tablet.app.job.is_none());
    begin(&mut tablet);
    tick_until(&mut tablet, "the page for the code", &|tablet| tablet.app.page == Page::Code);
    tablet.type_text("111111");
    tablet.tap("Log in");
    assert!(tablet.app.fields[0].text().is_empty() && tablet.app.message() == "Logging in…");
    tick_until(&mut tablet, "the wrong code", &|tablet| tablet.app.said == "That code was not right. Type it again.");
    tablet.type_text("740213");
    tablet.press(Key::Enter);
    tablet.wait();
    assert_eq!((tablet.app.said.as_str(), tablet.app.page.clone(), tablet.value("Logged in as")), ("Logged in.", Page::Cloud, "new@example.com"));
    assert!(tablet.files_with("740213").is_empty() && tablet.files_with("right horse").is_empty());
    // A login without a connection says so.
    tablet.tap("Log out");
    tablet.answer(true);
    tablet.wait();
    tablet.tap("Log in");
    tablet.type_text("me@example.com");
    tablet.press(Key::Enter);
    tablet.type_text("no horse");
    tablet.press(Key::Enter);
    tablet.wait();
    assert_eq!(tablet.app.said, "No connection. Turn on Wi-Fi and try again.");
}

#[test]
fn cloud_folders_are_ticked() {
    let mut tablet = Tablet::new();
    tablet.log_in();
    tablet.tap("Cloud");
    assert_eq!(tablet.value("Folders"), "Note");
    tablet.tap("Folders");
    let ticks = |tablet: &Tablet| FOLDERS.iter().filter(|name| tablet.row(name).2 == Tail::Tick(true)).copied().collect::<Vec<_>>();
    assert_eq!((tablet.labels(), ticks(&tablet)), (FOLDERS.to_vec(), vec!["Note"]));
    // A touch ticks a folder or takes its tick away; what is ticked is kept in `sync_folders`.
    tablet.tap("Document");
    tablet.tap("MyStyle");
    assert_eq!((ticks(&tablet), tablet.app.store.get("sync_folders")), (vec!["Note", "Document", "MyStyle"], "Note Document MyStyle"));
    assert!(tablet.file("cache/mainline/settings/settings.txt").contains("sync_folders=Note Document MyStyle\n"));
    tablet.shot("cloud-folders");
    tablet.tap("Note");
    tablet.tap("Document");
    assert_eq!((ticks(&tablet), tablet.app.store.get("sync_folders")), (vec!["MyStyle"], "MyStyle"));
    // The last tick stays: with no folder named, the cloud program would sync them all.
    tablet.tap("MyStyle");
    assert_eq!((tablet.app.said.as_str(), tablet.app.store.get("sync_folders")), ("One folder has to stay ticked.", "MyStyle"));
    tablet.tap("EXPORT");
    tablet.back();
    assert_eq!(tablet.value("Folders"), "MyStyle, EXPORT");
    // The ticked ones are what a sync is asked for.
    tablet.tap("Sync now");
    tablet.wait();
    assert!(tablet.file("cloud").contains(&format!("sync --download-only {} MyStyle EXPORT\n", tablet.files())));

    // An install from before the folder was fixed keeps the one it chose; the page does not show it.
    tablet.app.store.set("sync_folder", "/somewhere/else").unwrap();
    tablet.open(Page::Cloud);
    assert!(!tablet.app.words().contains("somewhere") && sync_folder(&tablet.app.sys, &tablet.app.store) == "/somewhere/else");
    tablet.tap("Sync now");
    tablet.wait();
    assert!(tablet.file("cloud").contains("sync --download-only /somewhere/else MyStyle EXPORT\n"));
}

#[test]
fn automatic_sync_starts_and_stops() {
    let mut tablet = Tablet::new();
    tablet.log_in();
    let number = |tablet: &Tablet| tablet.file("run/nomad-sync.pid").trim().parse::<u32>().ok();
    let folder = tablet.files();
    tablet.tap("Cloud");
    assert_eq!((tablet.chosen("Sync automatically"), tablet.app.store.get("sync_every"), number(&tablet)), ("Off", "off", None));

    // Every 15 minutes: the cloud program is left running with the kept direction and folders,
    // and its number is written down.
    tablet.tap("15 minutes");
    let first = number(&tablet).expect("a number");
    assert_eq!((tablet.chosen("Sync automatically"), tablet.app.store.get("sync_every")), ("15 minutes", "15"));
    let asked = |tablet: &Tablet, what: &str| tablet.file("cloud").lines().filter(|line| *line == what.replace("DIR", &folder)).count();
    soon("the first sync", || asked(&tablet, "sync --every 15 --download-only DIR Note") == 1);
    assert!(alive(first));
    tablet.shot("cloud-automatic");
    // Every hour: the old one is stopped and a new one started.
    tablet.tap("1 hour");
    let second = number(&tablet).expect("a number");
    soon("the second sync", || asked(&tablet, "sync --every 60 --download-only DIR Note") == 1);
    assert!(second != first && !alive(first) && alive(second) && tablet.app.store.get("sync_every") == "60");
    // Another direction, other folders: it is started anew with them.
    tablet.tap("Both ways");
    soon("the sync in both directions", || asked(&tablet, "sync --every 60 DIR Note") == 1);
    tablet.tap("Folders");
    tablet.tap("Document");
    let third = number(&tablet).expect("a number");
    soon("the sync of two folders", || asked(&tablet, "sync --every 60 DIR Note Document") == 1);
    assert!(!alive(second) && alive(third));
    tablet.back();
    // Off: stopped, and no number left behind.
    tablet.tap("Off");
    assert_eq!((tablet.chosen("Sync automatically"), tablet.app.store.get("sync_every"), number(&tablet)), ("Off", "off", None));
    assert!(!alive(third));

    // `settings apply`, at the tablet's start, begins it if it is asked for, in place of one
    // that runs already; with the setting off it stops what runs.
    tablet.app.store.set("sync_every", "15").unwrap();
    // This made-up tablet has no screen to hand the sleep label to: a blank page needs none.
    tablet.app.store.set("sleep_picture", "white").unwrap();
    let (sys, store) = (System::at(&tablet.root, tablet.root.join("bin")), |tablet: &Tablet| Store::open(tablet.root.join("cache/mainline/settings")));
    assert!(apply(&sys, &store(&tablet)).is_empty());
    let fourth = number(&tablet).expect("a number");
    soon("the sync at start", || asked(&tablet, "sync --every 15 DIR Note Document") == 1 && alive(fourth));
    assert!(apply(&sys, &store(&tablet)).is_empty());
    let fifth = number(&tablet).expect("a number");
    soon("the old one's end and the new one's start", || !alive(fourth) && asked(&tablet, "sync --every 15 DIR Note Document") == 2);
    assert!(fifth != fourth && alive(fifth));
    tablet.app.store.set("sync_every", "off").unwrap();
    assert!(apply(&sys, &store(&tablet)).is_empty() && number(&tablet).is_none());
    soon("the last one's end", || !alive(fifth));
    // A number left by a run long gone may be another program's by now: it is let be.
    fs::write(tablet.root.join("run/nomad-sync.pid"), std::process::id().to_string()).unwrap();
    assert!(apply(&sys, &store(&tablet)).is_empty() && number(&tablet).is_none() && alive(std::process::id()));
}

#[test]
fn settings_sync_says_one_line() {
    let tablet = Tablet::new();
    let (sys, folder) = (&tablet.app.sys, tablet.files());
    let store = || Store::open(tablet.root.join("cache/mainline/settings"));
    // The line for a person, and the number the program ends with.
    assert_eq!(sync_once(sys, &store()), ("Not logged in".to_string(), 3));
    tablet.log_in();
    assert_eq!(sync_once(sys, &store()), ("13 downloaded".to_string(), 0));
    assert!(tablet.file("cloud").contains(&format!("\nsync --download-only {folder} Note\n")));
    // The same direction and folders as the page's "Sync now".
    let mut kept = store();
    kept.set("sync_direction", "both").unwrap();
    kept.set("sync_folders", "Note Document").unwrap();
    fs::write(tablet.root.join("cloud-same"), "").unwrap();
    assert_eq!(sync_once(sys, &kept), ("Nothing new".to_string(), 0));
    assert!(tablet.file("cloud").contains(&format!("\nsync {folder} Note Document\n")));
    assert_eq!(sync_args(sys, &kept, &["--dry-run"]), ["sync", "--dry-run", folder.as_str(), "Note", "Document"]);
    // A failure: without Wi-Fi it is the connection, with it the sync.
    fs::write(tablet.root.join("cloud-broken"), "").unwrap();
    assert_eq!(sync_once(sys, &kept), ("No connection".to_string(), 1));
    fs::write(tablet.root.join("iwd/connected"), "Home\n").unwrap();
    assert_eq!(sync_once(sys, &kept), ("Sync did not finish".to_string(), 1));
    let busy = Output { ok: false, text: "sncloud: another sync of this folder is running\n".into() };
    assert_eq!(outcome(sys, "state=failed\n", &busy), ("Already syncing".to_string(), 1));
    // Files of a kind the cloud does not take are no failure: they are counted, in plain words.
    fs::remove_file(tablet.root.join("cloud-broken")).unwrap();
    fs::write(tablet.root.join("cloud-picky"), "").unwrap();
    assert_eq!(sync_once(sys, &kept), ("2 uploaded, 1 kept on this tablet".to_string(), 0));
    // No cloud program at all.
    assert_eq!(sync_once(&System::at(&tablet.root, ""), &kept).1, 1);

    let status = "state=ok\ndownloaded=2\nuploaded=1\nmoved=1\nconflicts=1\nwaiting=5\ndeleted_here=3\ndeleted_cloud=4\nskipped=0\nfailed=0\n";
    assert_eq!(counted(status), "2 downloaded, 1 uploaded, 7 deleted, 1 moved, 1 kept twice, 5 waiting");
    assert_eq!((counted("skipped=3\n"), counted("state=ok\nskipped=0\n"), value(status, "state"), value(status, "last_ok")), ("3 kept on this tablet".into(), "Nothing new".into(), "ok", ""));
}

#[test]
fn no_page_shows_a_path_or_what_a_program_said() {
    let mut tablet = Tablet::new();
    tablet.log_in();
    fs::write(tablet.root.join("iwd/connected"), "Cafe Corner 2\n").unwrap();
    fs::write(tablet.root.join("iwd/known/Cafe Corner 2"), "").unwrap();
    fs::write(tablet.root.join("cloud-broken"), "").unwrap();
    fs::write(tablet.root.join("no-network"), "").unwrap();
    fs::write(tablet.root.join("cache/mainline/settings/sleep.png"), "not a picture").unwrap();
    tablet.app.store.set("sync_folder", "/cache/mainline/old").unwrap();
    tablet.app.store.set("timezone", "America/Argentina/Buenos_Aires").unwrap();
    let root = tablet.root.to_string_lossy().into_owned();
    // No slash at all: every path has one, and so has a zone's name in the database.
    let plain = |tablet: &Tablet, at: &str| {
        let words = tablet.app.words();
        let raw = ["/", root.as_str(), "sncloud", "iwctl", "ntpd", "swaymsg", "Operation failed", "E0019", "listed 6", "bad address", "os error", "settings.txt", ".png", "cache", "sync_", "ebc", "driver", "apk", "nomad-"];
        assert!(raw.iter().all(|raw| !words.contains(raw)), "{at}: {words}");
    };
    // Every page as it opens.
    for page in pages() {
        tablet.open(page.clone());
        plain(&tablet, &format!("{page:?}"));
    }
    // And after everything that can go wrong on it.
    let wrong: [(Page, &[&str]); 7] = [
        (Page::Wifi, &["Home"]),
        (Page::Display, &["Refresh the screen", "Your picture", "Sooner", "Landscape"]),
        (Page::Time, &["Set from the network"]),
        (Page::Cloud, &["Sync now", "Preview", "1 hour", "Log out"]),
        (Page::Power, &["Restart", "Restart into Android"]),
        (Page::Login, &["E-mail"]),
        (Page::Network("Cafe Corner 2".into()), &["Forget"]),
    ];
    // The made-up programs fail the way the real ones word it.
    fs::write(tablet.root.join("bin/restart"), "#!/bin/sh\necho 'reboot: Operation not permitted'\nexit 1\n").unwrap();
    fs::write(tablet.root.join("bin/swaymsg"), "#!/bin/sh\necho 'Error: Unable to connect to /run/user/0/sway-ipc.sock'\nexit 1\n").unwrap();
    fs::set_permissions(tablet.root.join("sys/devices/platform/fdec0000.ebc/redraw_delay"), fs::Permissions::from_mode(0o444)).unwrap();
    let mut said = Vec::new();
    for (page, touches) in wrong {
        for label in touches {
            tablet.open(page.clone());
            tablet.tap(label);
            match page {
                Page::Wifi => tablet.type_text("not the password"),
                Page::Login => {
                    tablet.type_text("me@example.com");
                    tablet.press(Key::Enter);
                    tablet.type_text("wrong");
                }
                _ => {}
            }
            plain(&tablet, label);
            if tablet.app.ask.is_some() {
                tablet.answer(*label != "Log out" && *label != "Forget");
            }
            if !tablet.app.fields.is_empty() {
                tablet.press(Key::Enter);
            }
            tablet.wait();
            plain(&tablet, label);
            said.push(tablet.app.said.clone());
        }
    }
    // Each of them said something a person can act on.
    assert_eq!(said, [
        "Could not join Home. Check the password, or move closer and try again.",
        "The screen did not refresh. Try again.",
        "Your picture cannot be read. It has to be a PNG picture.",
        "This could not be changed. Try again.",
        "The screen did not turn. Try again.",
        "No connection. Turn on Wi-Fi and try again.",
        "Sync did not finish. Try again later.",
        "Could not check. Try again later.",
        "",
        "",
        "The tablet did not restart. Try again.",
        "The tablet did not restart. Try again.",
        "Could not log in. Check the e-mail and the password.",
        "",
    ]);
}

/// The rows of the list at the left that are on the screen.
fn shown_side(tablet: &Tablet, size: (i32, i32)) -> Vec<Rect> {
    tablet.app.layout(size.0, size.1).side
}

#[test]
fn every_screen_fits_both_ways_in_four_greys() {
    let mut tablet = Tablet::new();
    let side = tablet.app.side();
    assert_eq!(side.iter().map(|(_, page)| page.title()).collect::<Vec<_>>(), ["Wi-Fi", "Bluetooth", "Display", "Side strips", "Date and time", "Cloud", "Storage", "Battery", "Power", "System"]);
    assert!(side.iter().all(|(icon, page)| !icon.is_empty() && page.back().is_none()));
    tablet.log_in();
    fs::create_dir_all(tablet.root.join("cache/mainline/settings/sncloud")).unwrap();
    fs::write(tablet.root.join("cache/mainline/settings/sncloud/status"), "state=ok\nlast_ok=1798209120\ndownloaded=13\n").unwrap();
    tablet.app.store.set("cloud_account", "a.long.name.of.a.person@a-long-domain.example.com").unwrap();
    tablet.app.changes = vec![("download".into(), "Plan.note".into()), ("conflict".into(), "Budget.note".into()), ("waiting".into(), "Diary.note".into()), ("move-cloud".into(), "Renamed.pdf".into()), ("delete-cloud".into(), "Old.pdf".into())];
    for size in [(1404, 1872), (1872, 1404)] {
        tablet.screen = Image::new(size.0, size.1);
        tablet.app.screen(if size.0 < size.1 { 1 } else { 0 }, "DPI-1");
        for page in pages() {
            tablet.open(page.clone());
            tablet.app.said = if tablet.app.fields.is_empty() { String::new() } else { "A Wi-Fi password has 8 to 63 characters.".into() };
            let name = format!("{}{}", if size.0 > size.1 { "lying-" } else { "all-" }, format!("{page:?}").split('(').next().unwrap().to_lowercase());
            let layout = tablet.app.layout(size.0, size.1);
            // Every page can be reached, but for what the keyboard covers.
            assert!(layout.side.len() == side.len() || layout.keys.is_some(), "{name}");
            for sheet in (0..layout.starts.len()).step_by(layout.beside) {
                tablet.app.sheet = sheet;
                tablet.shot(&if sheet == 0 { name.clone() } else { format!("{name}-{}", sheet / layout.beside + 1) });
                // Only the panel's four quick greys, and every icon named is one the font has.
                assert!(tablet.screen.pixels().iter().all(|pixel| GREYS.contains(pixel)), "{page:?}");
                // The chosen page's box in the list is black to its edges, top and bottom.
                if let Some(row) = tablet.app.side().iter().position(|(_, this)| *this == page.top()).and_then(|at| shown_side(&tablet, size).get(at).copied()) {
                    let black = |y: i32| (row.x..row.x + row.w).all(|x| tablet.screen.pixels()[(y * size.0 + x) as usize] == BLACK);
                    assert!(black(row.y - kit::RULE) && black(row.y) && black(row.y + row.h - 1), "{page:?} {size:?}");
                }
                // Everything on the sheet is whole, above the keyboard and the pager.
                let shown = tablet.app.layout(size.0, size.1);
                let foot = shown.keys.map_or(size.1 - 32, |keys| keys.y) - shown.pager.map_or(0, |_| PAGER);
                assert!(shown.places.iter().all(|(_, place)| place.y >= kit::BAR && place.y + place.h <= foot), "{page:?} {size:?}");
                // What is to be touched is a centimetre high or more.
                let parts = |(number, place): &(usize, Rect)| tablet.app.items[*number].parts(*place).into_iter().map(|part| part.0).collect::<Vec<_>>();
                assert!(shown.places.iter().flat_map(parts).all(|part| part.h >= 104 && part.w >= 118 && part.x + part.w <= size.0 - MARGIN), "{page:?} {size:?}");
            }
            // A page with fields has the keyboard, and all of it on one sheet above it.
            assert!(layout.keys.is_some() != tablet.app.fields.is_empty() && (layout.keys.is_none() || layout.starts.len() == 1), "{page:?} {size:?}");
            // Only the list of time zones is long enough to be turned, whichever way the tablet is held.
            assert!(layout.pager.is_some() == (page == Page::Zones) && layout.starts.len() <= 8, "{page:?} {size:?}");
        }
    }
    // Lying, a page too long for the short screen goes on beside itself, all of it there at once.
    // The side strips' second group is not cut in two: it is the second column, whole.
    tablet.open(Page::Strips);
    let layout = tablet.app.layout(1872, 1404);
    assert!(layout.starts.len() == 2 && layout.beside == 2 && matches!(tablet.app.items[layout.starts[1]], Item::Heading("In a document")));
    assert!(layout.places.len() == tablet.app.items.len() && layout.places.iter().all(|(_, place)| place.x >= SIDE && place.x + place.w <= 1872));
    // The cloud's second column begins with a group's heading too.
    tablet.open(Page::Cloud);
    let layout = tablet.app.layout(1872, 1404);
    assert!(layout.beside == 2 && matches!(tablet.app.items[layout.starts[1]], Item::Heading("What syncs")));
    // Upright there is one column, as wide as the page.
    assert!(tablet.app.layout(1404, 1872).beside == 1);
}

#[test]
fn pages_are_drawn_before_the_system_answers() {
    let mut tablet = Tablet::new();
    tablet.log_in();
    fs::write(tablet.root.join("iwd/connected"), "Home\n").unwrap();
    // Every program takes a third of a second to answer.
    for name in tablet.app.sys.names("/bin") {
        let script = tablet.file(&format!("bin/{name}"));
        fs::write(tablet.root.join("bin").join(&name), script.replacen('\n', "\n/bin/sleep 0.3\n", 1)).unwrap();
    }
    let draws = |tablet: &mut Tablet| {
        // As the window's loop does it: a look every few milliseconds while an answer is out.
        let (started, mut draws) = (Instant::now(), 0);
        while tablet.app.waiting > 0 {
            assert_eq!(tablet.app.wait(), Some(Duration::from_millis(20)));
            thread::sleep(Duration::from_millis(5));
            let mut canvas = tablet.screen.canvas();
            tablet.app.tick(&mut canvas);
            draws += canvas.damage().is_some() as u32;
        }
        (draws, started.elapsed())
    };

    // The first page is there at once, with what is known without asking: the settings kept.
    let started = Instant::now();
    tablet.app = Settings::new(System::at(&tablet.root, tablet.root.join("bin")), Store::open(tablet.root.join("cache/mainline/settings")));
    tablet.screen = Image::new(1404, 1872);
    tablet.app.draw(&mut tablet.screen.canvas());
    let first = started.elapsed();
    assert!(first < Duration::from_millis(100), "the first page took {first:?}");
    let side = |tablet: &Tablet| tablet.app.side().into_iter().map(|(icon, page)| (icon, page.title())).collect::<Vec<_>>();
    assert_eq!(side(&tablet).iter().map(|row| row.1.as_str()).collect::<Vec<_>>(), ["Wi-Fi", "Bluetooth", "Display", "Side strips", "Date and time", "Cloud", "Storage", "Battery", "Power", "System"]);
    // Nothing of the battery either: its files are read with the other answers, not before the picture.
    assert!(tablet.app.page == Page::Wifi && side(&tablet)[7].0 == "battery-empty" && !tablet.labels().contains(&"Cafe Corner 2"));
    assert!(!tablet.app.words().contains("Loading"));
    tablet.shot("at-once-home");
    // The answers come together, the questions having gone out side by side, and are drawn at once.
    let (drawn, filled) = draws(&mut tablet);
    assert!(drawn == 1 && filled < Duration::from_millis(900), "{drawn} draws in {filled:?}");
    assert!(side(&tablet)[7].0 == "battery-high" && tablet.labels().contains(&"Cafe Corner 2"), "{:?}", tablet.labels());
    eprintln!("first page drawn after {first:?}, complete {filled:?} later");
    // Asked again, the same answers change nothing on the screen.
    tablet.app.tick(&mut tablet.screen.canvas());
    assert_eq!((tablet.app.waiting, draws(&mut tablet).0), (1, 0));

    // The pages behind it: drawn first, filled in after, once.
    for (page, label, value) in [(Page::Cloud, "Last sync", "Never"), (Page::Storage, "Free", "1.4 GB of 1.9 GB"), (Page::Battery, "Health", "92 %"), (Page::System, "Kernel", "Linux 7.4.0"), (Page::Updates, "Reader", "2027.01.02.0930"), (Page::Time, "Time zone", "UTC"), (Page::Wifi, "Cafe Corner 2", "")] {
        let started = Instant::now();
        tablet.app.open(page.clone());
        let mut canvas = tablet.screen.canvas();
        tablet.app.draw(&mut canvas);
        let (opened, changed, before) = (started.elapsed(), canvas.damage().is_some(), tablet.app.words());
        assert!(opened < Duration::from_millis(100) && changed, "{page:?} took {opened:?}");
        tablet.shot(&format!("at-once-{page:?}").to_lowercase());
        let (drawn, filled) = draws(&mut tablet);
        assert!(drawn <= 1 && (drawn == 1) == (tablet.app.words() != before) && tablet.value(label) == value, "{page:?}: {drawn} draws, {}", tablet.app.words());
        eprintln!("{page:?} drawn after {opened:?}, complete {filled:?} later");
    }
    // What was heard once is there at once the next time: a page comes back whole.
    tablet.app.open(Page::Storage);
    assert_eq!(tablet.value("Free"), "1.4 GB of 1.9 GB");
    assert_eq!(draws(&mut tablet).0, 0);

    // An answer older than one already taken is let be: it would bring back what was.
    let stale = Facts { station: Some(String::new()), ..Facts::default() };
    tablet.app.look(&Page::Wifi);
    tablet.app.waiting += 1;
    tablet.app.answers.0.send((tablet.app.question - 1, stale)).unwrap();
    assert!(!tablet.app.hear() && tablet.app.waiting == 0 && tablet.app.side()[0].0 == "wifi-high");
}

#[test]
fn side_strips_are_chosen_and_put_back() {
    let mut tablet = Tablet::new();
    let kept = |tablet: &Tablet| tablet.file("cache/mainline/settings/settings.txt");
    let values = |tablet: &Tablet| tablet.app.items.iter().filter_map(|item| if let Item::Row { value, .. } = item { Some(value.clone()) } else { None }).collect::<Vec<_>>();
    assert_eq!(tablet.icon("Side strips"), "arrows-down-up");
    tablet.tap("Side strips");
    // The page asks nobody: it is whole as it opens. Two groups of four swipes, each saying what it does now.
    assert!(tablet.app.page == Page::Strips && tablet.app.waiting == 0 && tablet.app.wait().is_none());
    let swipes = ["Left, up", "Left, down", "Right, up", "Right, down"];
    assert_eq!(tablet.labels(), [&swipes[..], &swipes[..], &["Set all to default"]].concat());
    assert_eq!(values(&tablet), ["Redo", "Undo", "Refresh", "Menu", "Previous page", "Next page", "Refresh", "Show bar"]);
    assert!(tablet.app.items.iter().filter(|item| matches!(item, Item::Heading("In a notebook" | "In a document"))).count() == 2 && kept(&tablet).is_empty());
    tablet.shot("strips");

    // A swipe in a notebook: everything a notebook can do, in the order `ui` gives, the one that holds ticked.
    tablet.tap("Left, down");
    assert_eq!(tablet.app.page, Page::Strip("notes", Strip::LeftDown));
    assert_eq!(tablet.labels(), ["Undo", "Redo", "Menu", "Next page", "Previous page", "Refresh", "Nothing"]);
    assert!(tablet.row("Undo").2 == Tail::Tick(true) && tablet.row("Next page").2 == Tail::Tick(false) && tablet.app.words().contains("In a notebook"));
    tablet.shot("strips-choice");
    // Chosen is kept under the name and the word the programs read, and the page before is back.
    tablet.tap("Next page");
    assert_eq!((tablet.app.page.clone(), values(&tablet)[1].as_str()), (Page::Strips, "Next page"));
    assert!(kept(&tablet).contains(&format!("{}={}\n", strips::setting("notes", Strip::LeftDown), Does::Next.word())) && kept(&tablet).contains("strip_notes_left_down=next\n"));
    assert_eq!(strip_does(&Store::open(tablet.root.join("cache/mainline/settings")), "notes", Strip::LeftDown), Does::Next);
    // The arrow in the corner changes nothing.
    tablet.tap("Right, up");
    tablet.back();
    assert!(tablet.app.page == Page::Strips && !kept(&tablet).contains("right_up"));
    // A document has its own four, and no undo; its bar is what the menu is there.
    let (width, height) = tablet.screen.size();
    let place = tablet.app.layout(width, height).places.iter().find(|place| place.0 == 10).unwrap().1;
    tablet.touch((place.x + place.w / 2, place.y + place.h / 2));
    assert_eq!(tablet.app.page, Page::Strip("reader", Strip::RightDown));
    assert_eq!(tablet.labels(), ["Next page", "Previous page", "Show bar", "Refresh", "Nothing"]);
    assert!(tablet.row("Show bar").2 == Tail::Tick(true) && tablet.app.words().contains("In a document"));
    tablet.shot("strips-choice-document");
    tablet.tap("Show bar");
    assert_eq!(values(&tablet), ["Redo", "Next page", "Refresh", "Menu", "Previous page", "Next page", "Refresh", "Show bar"]);
    assert!(kept(&tablet).contains("strip_reader_right_down=menu\n"));
    tablet.shot("strips-chosen");

    // It asks first; then the lines are gone from the file, which is the default.
    tablet.tap("Set all to default");
    assert!(tablet.app.ask.is_some() && kept(&tablet).contains("strip_"));
    tablet.shot("strips-ask");
    tablet.answer(false);
    assert!(kept(&tablet).contains("strip_notes_left_down=next\n"));
    tablet.tap("Set all to default");
    tablet.answer(true);
    assert!(!kept(&tablet).contains("strip_") && tablet.app.said.is_empty());
    assert_eq!(values(&tablet), ["Redo", "Undo", "Refresh", "Menu", "Previous page", "Next page", "Refresh", "Show bar"]);

    // A line from other days, or nonsense: what a program cannot do is the usual, here as there.
    fs::write(tablet.root.join("cache/mainline/settings/settings.txt"), "strip_reader_left_down=undo\nstrip_notes_left_up=sing\nstrip_notes_right_down = nothing \nstrip_home_left_up=refresh\n").unwrap();
    tablet.app.store = Store::open(tablet.root.join("cache/mainline/settings"));
    tablet.open(Page::Strips);
    assert_eq!(values(&tablet), ["Redo", "Undo", "Refresh", "Nothing", "Previous page", "Next page", "Refresh", "Show bar"]);
    tablet.open(Page::Strip("notes", Strip::LeftUp));
    assert_eq!(tablet.row("Redo").2, Tail::Tick(true));
    // What is read is what `ui` gives every program: its usual is among its choices.
    for program in strips::PROGRAMS {
        assert!(Strip::ALL.iter().all(|&swipe| strip_does(&Store::open(tablet.root.join("nowhere")), program, swipe) == strips::usual(program, swipe)));
    }
}

#[test]
fn taps_swipes_and_a_hovering_pen() {
    let mut tablet = Tablet::new();
    tablet.tap("Power");
    // A pen that hovers, moves or lifts changes nothing and runs nothing.
    let picture = tablet.screen.pixels().to_vec();
    let mut canvas = tablet.screen.canvas();
    for event in [Pen::Move { x: 700.0, y: 200.0 }, Pen::Up, Pen::Device("/dev/input/event2".into()), Pen::Move { x: 55.0, y: 55.0 }, Pen::Up] {
        tablet.app.pen(&mut canvas, event);
    }
    assert!(canvas.damage().is_none() && tablet.app.page == Page::Power && tablet.app.ask.is_none());
    assert!(tablet.screen.pixels() == picture.as_slice());
    // Its tip is a finger: down and up on a row is a touch on it.
    let mut canvas = tablet.screen.canvas();
    tablet.app.pen(&mut canvas, Pen::Down { x: 700.0, y: 200.0, eraser: false });
    assert!(canvas.damage().is_none() && tablet.app.ask.is_none());
    tablet.app.pen(&mut canvas, Pen::Move { x: 702.0, y: 203.0 });
    tablet.app.pen(&mut canvas, Pen::Up);
    assert!(canvas.damage().is_some() && tablet.app.ask.is_some());
    tablet.answer(false);
    // Down, a long way across, and up is no touch on the row it began on.
    let mut canvas = tablet.screen.canvas();
    for event in [Pen::Down { x: 900.0, y: 200.0, eraser: false }, Pen::Move { x: 300.0, y: 210.0 }, Pen::Up] {
        tablet.app.pen(&mut canvas, event);
    }
    assert!(tablet.app.ask.is_none() && canvas.damage().is_none());
    // The same screen again is no change at all.
    let mut canvas = tablet.screen.canvas();
    tablet.app.draw(&mut canvas);
    assert!(canvas.damage().is_none());

    // Only what changed is handed to the panel: a tick in its own row.
    tablet.open(Page::Folders);
    tablet.app.draw(&mut tablet.screen.canvas());
    let changed = tablet.tap("Document").unwrap();
    assert!(changed.y >= kit::BAR + kit::ROW && changed.y + changed.h <= kit::BAR + 2 * kit::ROW && changed.x > 1100, "{changed:?}");

    // The time zones: sheets of a long list, turned with the pager or a swipe. A swipe that
    // begins on a row does not choose it.
    tablet.open(Page::Zones);
    tablet.app.draw(&mut tablet.screen.canvas());
    let layout = tablet.app.layout(1404, 1872);
    let (sheets, pager) = (layout.starts.len(), layout.pager.unwrap());
    let (back, on) = ((pager.x + 40, pager.y + 50), (pager.x + pager.w - 40, pager.y + 50));
    assert!(sheets >= 4 && layout.starts[1] >= 10);
    tablet.touch(on);
    assert_eq!(tablet.app.layout(1404, 1872).sheet, 1);
    (0..9).for_each(|_| _ = tablet.touch(on));
    assert_eq!(tablet.app.layout(1404, 1872).sheet, sheets - 1);
    tablet.shot("zones-last");
    (0..9).for_each(|_| _ = tablet.touch(back));
    assert_eq!(tablet.app.layout(1404, 1872).sheet, 0);
    let swipe = |tablet: &mut Tablet, from: (i32, i32), to: (i32, i32)| {
        let mut canvas = tablet.screen.canvas();
        tablet.app.touch(&mut canvas, from);
        tablet.app.release(&mut canvas, from, to, Duration::from_millis(200));
    };
    swipe(&mut tablet, (1000, 700), (400, 730));
    assert_eq!((tablet.app.layout(1404, 1872).sheet, tablet.app.page.clone(), tablet.app.store.get("timezone")), (1, Page::Zones, "UTC"));
    swipe(&mut tablet, (400, 700), (1000, 730));
    swipe(&mut tablet, (400, 700), (1000, 730));
    assert_eq!(tablet.app.layout(1404, 1872).sheet, 0);
    swipe(&mut tablet, (700, 400), (720, 1200));
    assert_eq!((tablet.app.layout(1404, 1872).sheet, tablet.app.page.clone(), tablet.app.store.get("timezone")), (0, Page::Zones, "UTC"));
    // A touch beside everything is nothing.
    assert!(tablet.touch((700, 1700)).is_none() && tablet.app.page == Page::Zones);
    // Back from a page under one of the list, where the cross closes.
    tablet.back();
    assert!(tablet.app.page == Page::Time && tablet.app.running());
    tablet.back();
    assert!(!tablet.app.running());
}

#[test]
fn a_real_keyboard_types_turns_and_goes_back() {
    let mut tablet = Tablet::new();
    fn press(tablet: &mut Tablet, keys: &[Key]) -> Option<Rect> {
        let mut canvas = tablet.screen.canvas();
        keys.iter().for_each(|&key| App::typed(&mut tablet.app, &mut canvas, key));
        tablet.app.settle();
        canvas.damage()
    }
    // A long list: its sheets turn, not past its ends; letters and Enter are nothing here.
    tablet.open(Page::Zones);
    tablet.app.draw(&mut tablet.screen.canvas());
    let sheet = |tablet: &Tablet| tablet.app.layout(1404, 1872).sheet;
    for (on, off) in [(Key::PageDown, Key::PageUp), (Key::Right, Key::Left), (Key::Down, Key::Up)] {
        assert!(press(&mut tablet, &[on]).is_some() && sheet(&tablet) == 1, "{on:?}");
        press(&mut tablet, &[off, off]);
        assert_eq!(sheet(&tablet), 0, "{off:?}");
    }
    assert_eq!((press(&mut tablet, &[Key::Char('x'), Key::Enter, Key::Tab, Key::Delete]), &tablet.app.page), (None, &Page::Zones));
    // Two fields: Tab and the arrows go from one to the other, the rest is the field's.
    tablet.open(Page::Hidden);
    press(&mut tablet, &[Key::Char('ő'), Key::Char('b'), Key::Left, Key::Backspace, Key::Char('ű'), Key::Tab, Key::Char('1'), Key::Up, Key::End, Key::Char('c'), Key::Down, Key::Char('2')]);
    assert_eq!((tablet.app.fields[0].text(), tablet.app.fields[1].text()), ("űbc", "12"));
    // Esc goes back a page at a time, and from a page of the list out of Settings.
    press(&mut tablet, &[Key::Escape]);
    assert_eq!((&tablet.app.page, tablet.app.running), (&Page::Wifi, true));
    // A question: Esc lets it be, Enter goes ahead, and nothing else reaches what is under it.
    tablet.open(Page::Power);
    for (key, restarted) in [(Key::Escape, false), (Key::Enter, true)] {
        tablet.tap("Restart");
        press(&mut tablet, &[Key::Char('x'), Key::PageDown]);
        assert!(tablet.app.ask.is_some());
        press(&mut tablet, &[key]);
        assert_eq!((tablet.app.ask.is_some(), tablet.app.said.contains("Restarting")), (false, restarted));
    }
    press(&mut tablet, &[Key::Escape]);
    assert!(!tablet.app.running);
}

#[test]
fn small_things() {
    assert_eq!((size(512).as_str(), size(2048).as_str(), size(1_507_152).as_str()), ("512 KB", "2 MB", "1.4 GB"));
    let df = |ok, text: &str| disk(&Output { ok, text: text.into() });
    assert_eq!(df(true, "Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/a 100 40 60 40% /cache\n"), Some((100, 60)));
    // A long device name pushes the numbers onto the next line; a failure or other words are nothing.
    assert_eq!(df(true, "Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/a-very-long-name\n   100 40 60 40% /cache\n"), Some((100, 60)));
    assert_eq!((df(false, "x\n/dev/a 100 40 60 40% /cache\n"), df(true, "df: /cache: No such file or directory\n"), df(true, "")), (None, None, None));
    // The bytes in a folder and the folders in it; one that is not there weighs nothing.
    let folder = std::env::temp_dir().join(format!("settings-weight-{}", std::process::id()));
    fs::create_dir_all(folder.join("a/b")).unwrap();
    fs::write(folder.join("one"), [0; 10]).unwrap();
    fs::write(folder.join("a/b/two"), [0; 5]).unwrap();
    assert_eq!((weight(&folder, 8), weight(&folder, 1), weight(&folder.join("none"), 8)), (15, 10, 0));
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn what_the_shutter_asks_of_settings() {
    let mut tablet = Tablet::new();
    let store = |tablet: &Tablet| Store::open(tablet.root.join("cache/mainline/settings"));
    // `settings status`: no network joined, never synced, the kept zone (UTC) not ahead at all.
    assert_eq!(for_shutter(&tablet.app.sys, &store(&tablet)), "wifi=\nlast_ok=\nzone=0\n");
    // On a network, after a sync, in central Europe: every line says so.
    fs::write(tablet.root.join("iwd/connected"), "Cafe Corner 2\n").unwrap();
    tablet.log_in();
    assert_eq!(sync_once(&tablet.app.sys, &store(&tablet)).1, 0);
    tablet.app.keep("timezone", "Europe/Budapest");
    assert_eq!(for_shutter(&tablet.app.sys, &store(&tablet)), "wifi=Cafe Corner 2\nlast_ok=1798209120\nzone=3600\n");
    assert_eq!((seconds_ahead("+0100"), seconds_ahead("-0930"), seconds_ahead("+0545"), seconds_ahead("later"), seconds_ahead("")), (Some(3600), Some(-34200), Some(20700), None, None));
    // With the radio off nothing is said of a network, and the rest is still said.
    fs::remove_file(tablet.root.join("iwd/powered")).unwrap();
    assert_eq!(for_shutter(&tablet.app.sys, &store(&tablet)), "wifi=\nlast_ok=1798209120\nzone=3600\n");

    // `settings wifi off` and `on`: kept, and done the way the Wi-Fi page's switch does it.
    fs::write(tablet.root.join("iwd/powered"), "").unwrap();
    let mut kept = store(&tablet);
    assert!(wifi_power(&tablet.app.sys, &mut kept, false) && !tablet.root.join("iwd/powered").exists());
    assert_eq!((store(&tablet).get("wifi"), tablet.file("iwd/log").lines().last()), ("off", Some("device wlan0 set-property Powered off")));
    assert!(wifi_power(&tablet.app.sys, &mut kept, true) && tablet.root.join("iwd/powered").exists() && tablet.root.join("iwd/started").exists());
    assert_eq!((store(&tablet).get("wifi"), store(&tablet).get("timezone")), ("on", "Europe/Budapest"));
    // It did not go well without the programs, and that is said.
    assert!(!wifi_power(&System::at(&tablet.root, ""), &mut kept, false));
}

/// `settings` as the shutter reaches it. The program under test is not on the made-up tablet,
/// so this one says what `settings status` says there and keeps a setting where `Store` reads it.
const SETTINGS: &str = r#"#!/bin/sh
R=${0%/*}/..
case "$1" in
status) echo "wifi=Cafe Corner 2"; echo "last_ok=1798208400"; echo "zone=3600" ;;
set) echo "$2=$3" >> "$R/cache/mainline/settings/settings.txt" ;;
esac
"#;

/// The settings as their window holds them, under the shutter, on a screen of this size.
fn under_shutter(tablet: &Tablet, width: i32, height: i32) -> (ui::shutter::Stage<Settings>, Image) {
    use ui::shutter::{Shutter, Stage, Tablet as Where};
    fs::create_dir_all(tablet.root.join("tmp")).unwrap();
    fs::write(tablet.root.join("tmp/autorotate"), "").unwrap();
    fs::write(tablet.root.join("bin/settings"), SETTINGS).unwrap();
    fs::set_permissions(tablet.root.join("bin/settings"), fs::Permissions::from_mode(0o755)).unwrap();
    let state = tablet.root.join("cache/mainline/settings");
    let mut app = Settings::new(System::at(&tablet.root, tablet.root.join("bin")), Store::open(state.clone()));
    app.open(Page::Display);
    app.settle();
    let place = Where { root: tablet.root.clone(), state, path: Some(tablet.root.join("bin").into()), sway: false, clock: || (1_798_209_120, 3600) };
    let (mut stage, mut screen) = (Stage::new(Box::new(app), Shutter::new(place, "settings")), Image::new(width, height));
    stage.with(&mut screen.canvas(), |app, canvas| app.draw(canvas));
    (stage, screen)
}

/// A finger down at the first place, along the others, and up.
fn finger(stage: &mut ui::shutter::Stage<Settings>, screen: &mut Image, path: &[(i32, i32)]) {
    let mut canvas = screen.canvas();
    stage.down(&mut canvas, 1, path[0]);
    path[1..].iter().for_each(|at| stage.motion(&mut canvas, 1, *at));
    stage.up(&mut canvas, 1);
}

#[test]
fn the_shutter_over_the_settings() {
    let tablet = Tablet::new();
    for (width, height) in [(1404, 1872), (1872, 1404)] {
        let (mut stage, mut screen) = under_shutter(&tablet, width, height);
        let page = screen.pixels().to_vec();
        finger(&mut stage, &mut screen, &[(width / 2, 12), (width / 2 + 10, 150), (width / 2 + 10, 300)]);
        stage.shutter.settle();
        stage.tick(&mut screen.canvas());
        let below = (ui::shutter::HEIGHT * width) as usize;
        assert!(stage.shutter.open() && screen.pixels()[below..] == page[below..] && screen.pixels()[..below] != page[..below]);
        assert!(screen.pixels().iter().all(|pixel| GREYS.contains(pixel)));
        if let Some(folder) = std::env::var_os("SETTINGS_SHOTS") {
            fs::write(Path::new(&folder).join(format!("shutter-{}.ppm", if width > height { "lying" } else { "upright" })), screen.canvas().ppm()).unwrap();
        }
        // A tap on a row beside the shutter puts it away and does nothing else.
        finger(&mut stage, &mut screen, &[(width - 200, height - 300)]);
        assert!(!stage.shutter.open() && screen.pixels() == page && stage.app.page == Page::Display);
    }
}

#[test]
fn a_switch_in_the_shutter_is_the_same_setting_as_on_the_page() {
    let tablet = Tablet::new();
    let (mut stage, mut screen) = under_shutter(&tablet, 1404, 1872);
    let turning = |app: &Settings| app.items.iter().find_map(|item| match item {
        Item::Row { label, tail, .. } if label == "Auto-rotate" => Some(*tail),
        _ => None,
    });
    assert_eq!(turning(&stage.app), Some(Tail::Switch(false)));
    // In the settings the shutter has no way to the settings: Wi-Fi, auto-rotate and refresh
    // share its row, and auto-rotate is the one in the middle.
    finger(&mut stage, &mut screen, &[(700, 12), (700, 300)]);
    finger(&mut stage, &mut screen, &[(702, 310)]);
    assert!(stage.shutter.open() && tablet.file("cache/mainline/settings/settings.txt").ends_with("auto_rotate=on\n"));
    // The page under it has read the file again: its own switch is on, and is drawn so.
    assert_eq!((stage.app.store.get("auto_rotate"), turning(&stage.app)), ("on", Some(Tail::Switch(true))));
    finger(&mut stage, &mut screen, &[(700, 1700)]);
    let mut alone = Image::new(1404, 1872);
    stage.app.draw(&mut alone.canvas());
    assert!(!stage.shutter.open() && screen.pixels() == alone.pixels());
    // What is kept on a page afterwards does not write the old value back.
    stage.app.keep("sleep_minutes", "30");
    assert_eq!(Store::open(tablet.root.join("cache/mainline/settings")).get("auto_rotate"), "on");

    // The settings' own touches: the arrow in the bar is at the top edge and answers a tap
    // there (where fingers were measured to land), and a swipe across a long list turns its
    // sheet, also one that begins at the very top.
    stage.app.open(Page::Zones);
    stage.app.settle();
    stage.with(&mut screen.canvas(), |app, canvas| app.draw(canvas));
    finger(&mut stage, &mut screen, &[(1000, 20), (700, 28), (400, 40)]);
    assert!(stage.app.layout(1404, 1872).sheet == 1 && !stage.shutter.open());
    finger(&mut stage, &mut screen, &[(400, 700), (1000, 730)]);
    assert_eq!(stage.app.layout(1404, 1872).sheet, 0);
    finger(&mut stage, &mut screen, &[(kit::BAR / 2, 27)]);
    assert_eq!(stage.app.page, Page::Time);
}

#[test]
fn koreader_is_offered_for_documents_where_it_is() {
    let mut tablet = Tablet::new();
    let row = "Open with KOReader";
    tablet.tap("Storage");
    assert!(!tablet.labels().iter().any(|label| *label == row));
    fs::write(tablet.root.join("cache/mainline/koreader.sqfs"), "").unwrap();
    tablet.tap("Power");
    tablet.tap("Storage");
    assert!(tablet.row(row).2 == Tail::Switch(false));
    tablet.tap(row);
    assert!(tablet.row(row).2 == Tail::Switch(true) && tablet.file("cache/mainline/settings/settings.txt").contains("documents=koreader\n"));
}

/// Only the Wi-Fi page, before there is a desktop: join, then on to the download.
#[test]
fn the_first_start_asks_for_a_network() {
    let mut tablet = Tablet::new();
    let made = |tablet: &Tablet, again| Settings::first(System::at(&tablet.root, tablet.root.join("bin")), Store::open(tablet.root.join("cache/mainline/settings")), again);
    tablet.app = made(&tablet, false);
    tablet.app.settle();
    tablet.app.draw(&mut tablet.screen.canvas());
    // No other page to go to, and without a network only the way through the PC.
    assert_eq!(tablet.app.side().len(), 1);
    assert!(!tablet.app.joined());
    assert_eq!(tablet.labels()[..3], ["Wi-Fi", "Download through the PC", "Home"]);
    tablet.shot("first-asks");
    // The corner leads to the other system, after a question; "Cancel" stays.
    let corner = tablet.app.hot.back.unwrap();
    tablet.touch((corner.x + corner.w / 2, corner.y + corner.h / 2));
    assert!(tablet.app.words().contains("Restart into Android?") && tablet.app.running());
    tablet.answer(false);
    assert!(tablet.app.ask.is_none() && tablet.app.running() && tablet.file("restarts").is_empty());

    tablet.tap("Home");
    tablet.type_text("Hunter2.wifi");
    tablet.tap("Join");
    tablet.wait();
    assert!(tablet.app.joined() && tablet.app.running());
    assert_eq!((tablet.app.said.as_str(), &tablet.labels()[..3]), ("Joined Home.", &["Wi-Fi", "Download", "Home"][..]));
    tablet.shot("first-joined");
    tablet.tap("Download");
    assert!(!tablet.app.running());
    if let Some(folder) = std::env::var_os("SETTINGS_SHOTS") {
        fs::write(PathBuf::from(folder).join("first-coming.ppm"), coming().canvas().ppm()).unwrap();
    }

    // After a download that failed it says so, on a network or not.
    tablet.app = made(&tablet, true);
    tablet.app.settle();
    assert!(tablet.app.said.contains("did not finish") && tablet.labels()[1] == "Download");
}
