# Linux for the Supernote Nomad

A self-built Linux system for the Supernote Nomad (A6 X2) e-ink tablet. It runs next to the stock
Android system ("Chauvet"): a menu at power-on asks "Linux or Android", and both systems use the same
notebooks folder.

This is a personal project. It is not affiliated with, endorsed by or supported by Ratta. "Supernote",
"Nomad" and "Chauvet" are Ratta's names and are used here only to say which device this is for.
Nothing of Ratta's software, firmware or artwork is in this repository.

Flashing a tablet can leave it not starting. You do this at your own risk. Read
[docs/install-alongside.md](docs/install-alongside.md) to the end before you flash anything, and back up
every partition first.

## What it is

- Mainline Linux 7.4 with a small patch, a device tree for the Nomad, and kernel modules written in Rust:
  the e-ink screen driver (`ebc_rs`), touchscreen, side strips and pen (`truetouch_rs`, `wacom_pen_rs`),
  battery, charger, power key and clock (`rk817_rs`), and deep sleep (`rockchip_pm_rs`).
- Programs written in Rust for the e-ink screen: a home screen, a notes app that reads and writes Supernote
  `.note` files, a PDF and EPUB reader, a planner, settings, Supernote Cloud sync, and the boot menu.
  Handwriting search and conversion run offline on the tablet.
- What is needed to run KOReader on it, and Firefox as a browser, in black and white and with
  page turns in place of scrolling.
- A build script that packs it into one image for the tablet's `recovery` partition. The stock `boot`
  partition and Android stay as they are.

There is no ready-made image to download: it needs firmware files that only your own tablet can give you.

## State

It works on my own Nomad, and that is the only unit it has run on. Screen, pen, touch, side strips, Wi-Fi,
battery and deep sleep work. The weak spot is ghosting: I still see more of it than under Android, and I'm
working on it. The full list is in [docs/status.md](docs/status.md).

Only the "alongside Android" setup is tested. Replacing Android altogether is not: see
[docs/replace-android.md](docs/replace-android.md) for what is known about it.

## Screenshots

Drawn by the programs' own tests from made-up files, notes and networks. They are what the programs draw, not
photos of the panel.

| | | |
|---|---|---|
| ![Boot menu](docs/screenshots/bootmenu.png) | ![Home screen](docs/screenshots/home.png) | ![The panel pulled down from the top](docs/screenshots/shutter.png) |
| Boot menu | Home | Pulled down from the top edge |
| ![Notes](docs/screenshots/notes.png) | ![Lasso tools](docs/screenshots/lasso.png) | ![Search in handwriting](docs/screenshots/search.png) |
| Notes | Lasso | Search |
| ![EPUB page](docs/screenshots/reader.png) | ![Calendar](docs/screenshots/calendar.png) | ![To-dos](docs/screenshots/todos.png) |
| Reader | Calendar | To-dos |
| ![Display settings](docs/screenshots/display.png) | ![Battery settings](docs/screenshots/battery.png) | ![Bluetooth settings](docs/screenshots/bluetooth.png) |
| Display | Battery | Bluetooth |

## Guides

| | |
|---|---|
| [docs/status.md](docs/status.md) | What works and what does not |
| [docs/install-alongside.md](docs/install-alongside.md) | Install next to Android, with the traps I ran into |
| [docs/building.md](docs/building.md) | Build the image |
| [docs/updating.md](docs/updating.md) | Flash a newer image |
| [docs/back-to-stock.md](docs/back-to-stock.md) | Remove it again |
| [docs/shell.md](docs/shell.md) | Get a shell and the logs |
| [docs/architecture.md](docs/architecture.md) | How the pieces fit |
| [docs/hardware.md](docs/hardware.md) | What is inside the tablet, as far as I know it |
| [docs/replace-android.md](docs/replace-android.md) | Notes on running without Android (untested) |
| [docs/barebox.md](docs/barebox.md) | An experiment: barebox started from `recovery` |
| [fw/README.md](fw/README.md) | The files you have to copy from your own tablet |

## Layout

| Folder | What | License |
|---|---|---|
| `nomad/ebc-rs`, `nomad/input-rs`, `nomad/pmic-rs`, `nomad/pm-rs` | Kernel modules in Rust | GPL-2.0 |
| `nomad/patches-7.4`, `nomad/patches` | Patch on Linux 7.4 (and the older one on the 6.19 PineNote tree) | GPL-2.0 |
| `nomad/rk3566-supernote-nomad.dts` | Device tree | GPL-2.0+ or MIT |
| `nomad/strip-swipe`, `nomad/autorotate` | Two small userspace tools | GPL-2.0 |
| `nomad/ui`, `home`, `notes`, `reader`, `planner`, `recognise`, `settings`, `sncloud`, `snformat`, `bootmenu`, `keyboard`, `browser` | The programs and their shared crates | Apache-2.0 |
| `nomad/koreader`, `dev/koreader-from-android.lua` | What makes KOReader fit the tablet | AGPL-3.0 |
| `nomad/sleepd` | Puts the tablet to sleep | Apache-2.0 |
| `nomad/initramfs`, `nomad/build.sh`, `nomad/nomad.config` | Start-up scripts, the build, the kernel config fragment | Apache-2.0 |
| `tools`, `dev` | Small test tools; scripts for the PC and for Android's side | Apache-2.0 |
| `barebox/env`, `barebox/*.patch` | Start-up scripts that are built into barebox, and our changes to barebox | GPL-2.0 |
| `barebox/build.sh`, `barebox/barebox.config`, `barebox/try`, `barebox/back` | The barebox experiment: its build, config fragment and the scripts for the tablet | Apache-2.0 |

A file's own `SPDX-License-Identifier` line wins over this table. One file, `nomad/ebc-rs/ink.rs`, is
"GPL-2.0 OR Apache-2.0" because the screen driver and the notes app both build it in. The license texts are in
[LICENSE](LICENSE) (Apache-2.0), [LICENSES/](LICENSES) and the `COPYING` and `LICENSE` files of the folders.
Fonts and other people's work are listed in [NOTICE](NOTICE), the Rust crates the programs link in
[docs/dependencies.md](docs/dependencies.md).

## Thanks

The screen works because of the PineNote community's open e-ink driver (Samuel Holland, Maximilian Weigand,
hrdl). The kernel patch here carries their C driver, and the Rust driver follows its register layout.
The `.note` format and the cloud's interface are known from the open-source projects named in
`nomad/snformat/src/lib.rs` and `nomad/sncloud/src/cloud.rs`.

Thank you so much to [lowhopena](https://www.reddit.com/user/lowhopena) from Reddit for the help and for all the
info about the Nomad. Stopping the charge at 80% and showing the battery's health were lowhopena's ideas as well.
