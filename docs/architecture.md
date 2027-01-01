# How the pieces fit

## From power-on to the home screen

1. The vendor's boot loader (u-boot) is untouched. It starts the `boot` partition (Android), or the `recovery`
   partition when the first block of `misc` says `boot-recovery` or when a boot-mode register asks for it once.
2. Our image in `recovery` is an Android boot image (header version 2) with the kernel, the device tree (twice,
   as the boot loader wants it) and an initramfs. `nomad/build.sh` makes it.
3. The kernel is mainline 7.4 plus `nomad/patches-7.4`. Everything a start needs is built in. Everything for the
   screen and the input devices is a module.
4. `/init` (`nomad/initramfs/init`, a shell script) runs from the initramfs, in memory. In order, it
   - finds the partitions by name and erases a `boot-recovery` in `misc`, so the tablet cannot loop into this image;
   - mounts the `cache` partition at `/cache` and keeps its state and logs in `/cache/mainline`;
   - sets up the USB device (serial shell, network shell);
   - loads the modules one by one, with a line in the kernel log before each: GPIO, the CPU's regulator and
     frequency scaling (the CPU runs at full speed, the screen driver needs it), the e-ink power chip, the
     panel, the screen driver, touch and pen, the battery gauge. The waveform is copied from the `waveform`
     partition to where the screen driver asks for it;
   - shows the boot menu (`bootmenu`), which draws straight to the frame buffer.
5. "Android": a plain restart. `misc` is empty, so the boot loader starts Android.
6. "Linux": init mounts Android's `userdata` partition at `/android` and hands over to the system that is installed
   there, in the folder `nomad-linux` (`/data/nomad-linux` in Android). At the first start there is none: `install-system` copies
   Alpine's base out of the image and adds OpenRC and iwd, without a network. Without a system to start, the tablet
   goes back to Android after three minutes.
7. The installed system is an ordinary Alpine Linux, run by OpenRC. What starts by itself is in
   `nomad/system/etc/local.d/nomad.start`: Wi-Fi (`wifi`: `brcmfmac`, then the service `iwd`), Bluetooth if it is
   switched on, `desktop` and `sleepd`. It also notes the checksum of the recovery partition in
   `/cache/mainline/boot-menu-image` (the proof that this image can ask the question) and sets the clock from the
   network when there is one.
8. `desktop` (`nomad/initramfs/desktop`) fetches the desktop's packages if they are not installed yet, writes the
   e-ink settings for fonts and the compositor, starts sway, the side-strip reader
   (`strip-swipe`), the rotation watcher (`autorotate`) and the home screen (`home`).

The other half of the boot menu runs on Android: `dev/android-boot-menu.sh`, started by Magisk, writes
`boot-recovery` again at every start of Android, under the conditions listed in
[install-alongside.md](install-alongside.md). On the Linux side `ask-next-start` does the same: it runs 30 seconds
after a desktop that is still there, and in `restart` in case it has not run yet.

## What belongs to the image and what to the installed system

The kernel's modules, the chips' firmware, our scripts and the small tools that talk to the drivers stay in the image,
in memory. The installed system sees them at `/lib/modules`, `/usr/local` and, for the firmware, two folders in
`/lib/firmware`. So they always fit the kernel that runs, and flashing a new image updates all of them at once.
`/usr/local` and `/lib/modules` are read-only for that reason.

The programs with a screen are Alpine packages (`nomad-home` and so on, files in `/usr/bin`). The image carries the
packages of its own build in `/usr/local/share/apps`, and `/etc/local.d/nomad.start` installs them once per image, if
there are none or older ones. Newer ones come from this project's GitHub releases ([updating.md](updating.md)).

Everything else is on the data partition and stays: packages you install with `apk`, your files in `/root`, your
changes in `/etc`. The exceptions are the files of ours in `nomad/system`, which the image copies over at every start,
and what `desktop` writes (sway's, GTK's and the fonts' settings).

OpenRC starts only what `install-system` put into its runlevels. Alpine's usual boot services are left out on purpose:
they would load every driver the device tree names, untested ones too. At a restart it ends all programs and makes
both partitions read-only before the tablet goes down. After an update of BusyBox or musl it cannot do that for the data
partition, because init itself still has the old files open. So `/etc/inittab` lets the kernel do it as the last step.

## The kernel side

| Part | Where | What it does |
|---|---|---|
| Kernel patch | `nomad/patches-7.4` | The PineNote community's C e-ink driver brought to 7.4, the panel's timings, small fixes to the SY7636A and cyttsp5 drivers, WPA3 for the Wi-Fi driver, and the C headers our Rust modules need |
| Device tree | `nomad/rk3566-supernote-nomad.dts` | Describes only what Linux uses. Supply rails stay as the boot loader set them |
| Config | `nomad/nomad.config` | Added on top of `pinenote_defconfig` from the patch |
| `ebc_rs` | `nomad/ebc-rs` | The screen driver. A change is first shown in black and white on a fast path, greys follow in a second pass after a pause. It can draw the pen's ink itself, before any program has seen the stroke. It also answers the requests of the C driver (`rockchip_ebc`) it replaces |
| `truetouch_rs`, `wacom_pen_rs` | `nomad/input-rs` | Touchscreen and side strips (one driver, two chips), and the pen |
| `rockchip_pm_rs` | `nomad/pm-rs` | Tells the firmware how to sleep and what may wake the tablet, and the power chip which supplies stay on |
| `rk817_rs` | `nomad/pmic-rs` | Battery level, charging state, a charge limit, the clock and the power key. Of the battery's values it writes only the charging voltage while the limit holds, and the zero of the current measurement, which it learns while no current flows. It leaves the chip's other values alone because Android uses them too |

The C screen driver is still built and can be switched to (`screen-driver c`) for comparison.

## The programs

All of them are Rust, full-screen Wayland clients, built for `aarch64-unknown-linux-musl` as static files. `home`,
`notes`, `reader`, `planner` and `settings` (with `sncloud`) are packages, the rest is copied into the initramfs.

| Program | Where | What it is |
|---|---|---|
| `ui` | `nomad/ui` | The shared crate: canvas, typeface and icons, on-screen keyboard, the parts screens are made of, the window. The rules for how things look are in `nomad/ui/DESIGN.md` |
| `home` | `nomad/home` | The first screen: the notebooks and documents opened last, and the way to all files and to the others |
| `notes` | `nomad/notes` | The notebook. Its own format is `.notes`; it opens Supernote `.note` files and writes them through `snformat` |
| `snformat` | `nomad/snformat` | Library that reads and writes `.note` files |
| `reader` | `nomad/reader` | PDF and EPUB |
| `planner` | `nomad/planner` | To-dos, calendar and digests |
| `recognise` | `nomad/recognise` | Library that reads handwriting, used by `notes` |
| `settings` | `nomad/settings` | Wi-Fi, Bluetooth, display, date and time, side strips, battery, storage, cloud, power |
| `sncloud` | `nomad/sncloud` | Command-line sync with Supernote Cloud; `settings` runs it |
| `bootmenu` | `nomad/bootmenu` | The question at power-on; at a shutdown the charging screen, and the picture that stays while the tablet is off |
| `strip-swipe`, `autorotate` | `nomad/strip-swipe`, `nomad/autorotate` | Single-file tools: swipes on the side strips become key presses (F13 to F16) for the program in front; the screen turns with the tablet |

`sleepd` (`nomad/sleepd`) puts the tablet to sleep: the power key, the cover, or some minutes without use. Held for a
second and a half, the power key brings up the power menu (`settings power`), on a workspace of its own in sway.
On the charger it uses the light sleep, otherwise the deep one.
KOReader (`nomad/koreader`) runs next to these as an unchanged package with our device files.

### The browser

`nomad/browser` makes Alpine's unchanged `firefox-esr` fit the tablet. It is a package of its own, `nomad-browser`,
which is not in the image: Settings, System, "Install browser" gets it, and then `home` has a button for it.

- `browser` starts it. The desktop runs as root, and a program that shows strangers' pages must not, so Firefox has a
  user of its own. It reaches the screen and the network; the notebooks, Android's storage and the settings are not
  even there for it. What it downloads is moved to `$NOMAD_FILES/Download` when it closes.
- `firefox/prefs.js` are the defaults: black on white with greys only in pictures, nothing that moves by itself.
  `firefox/nomad.cfg` loads the rest at Firefox's start: a swipe or a side strip turns a page in one change in place
  of scrolling (`Pages*.sys.mjs`), and one bar with large buttons (`browser.css`). It also locks the port of the root
  shell on the USB cable (2323), which a web page could otherwise send commands to.
- Advertisements are blocked by uBlock Origin, Alpine's package `ublock-origin`: what blinks and reloads leaves
  shadows on e-ink. It is in Firefox's menu under "Extensions".
- `keyboard` (`nomad/keyboard`) is the on-screen keyboard of `ui` for programs that have none. It comes when a text
  field is touched, and runs only as long as the browser does.

These parts use Firefox's insides, which may change with every yearly ESR. `nomad/browser/test.sh` tells.

They find each other through a few fixed things:

- `$NOMAD_FILES`: the person's files, with `Note/` and `Document/`. `/android/media/0` when Android's storage is
  mounted, else `/cache/mainline/files`.
- `$NOMAD_STATE`: what the programs keep, as plain text files. `/cache/mainline/settings`.
- Programs start each other through the compositor (`swaymsg exec`), and `home` asks `notes` and `reader` for the
  picture of a first page (`notes thumb ...`).
- The screen driver's requests (full refresh, pen ink, clean an area) are ioctls on `/dev/dri/card0`, and its
  settings are files under `/sys/devices/platform/fdec0000.ebc/`. Both are described in `nomad/ebc-rs/ebc_rs.rs`.

## What lives where on the tablet

| Place | Content |
|---|---|
| `recovery` partition | The image: kernel, device tree, initramfs |
| `misc` partition, first 2048 bytes | The boot loader's "start recovery" switch |
| `waveform` partition | The panel's waveform, read at every start, never written |
| `/cache/mainline/` | `settings/`, `iwd/` (Wi-Fi networks with passwords), `bluetooth/` (paired keyboards with their keys), `dmesg.txt`, `state.txt`, `install.log` and `apps.log` (logs), `boot-choice`, `boot-menu-on`, `boot-menu-image`, `light-sleep` and `ultra-sleep` (which sleep to use) |
| `/android/media/0/` | Notebooks and documents, shared with Android (`/data/media/0` there) |
| `/android/nomad-linux/` | The installed system, which sees itself as `/` (`/data/nomad-linux` in Android). About 310 MB |
| memory | The image's own files: modules, firmware, our scripts and tools; `/tmp` and `/run` |
