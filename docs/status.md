# What works and what does not

State of the code in this repository. "Works" means it runs on my Nomad. "On the PC" means it has tests that
pass but I have not seen it on the tablet. Nobody else has run any of this yet, as far as I know.

The programs have their own, longer lists next to the stock software's features:
[notes](../nomad/notes/PARITY.md), [settings](../nomad/settings/PARITY.md),
[cloud sync](../nomad/sncloud/PARITY.md).

## System

| | State | Notes |
|---|---|---|
| Start from the `recovery` partition, Android untouched | works | |
| Boot menu, Linux or Android | works | touch or pen; the last choice after 5 s. Settings, Power has other times, and "Off" |
| Restart into either system from Linux | works | Settings, Power |
| Deep sleep | works | since 26 December 2026. Longest so far about 99 minutes. Measured once, over 5 minutes: about 39 mA. Light sleep is the fallback: create `/cache/mainline/light-sleep` |
| Deepest sleep ("ultra") | works, off by default | create `/cache/mainline/ultra-sleep` and restart. Measured once, over 5 minutes: about 13 mA |
| Battery use awake | measured once | a still page in the reader with Wi-Fi connected, 40 seconds each on 2 January 2027: 113 mA with Bluetooth off, 105 mA with Wi-Fi off as well, 144 mA with the processor at full speed all the time. Before that day it was 230 mA: the processor always ran at full speed, and the kernel kept clocks and power domains on that nothing uses. The light sleep took 152 mA then, so it saved little; not measured since |
| Light sleep on the charger | works | with a charger plugged in the tablet sleeps lightly. Pulling it out wakes the tablet, and about two seconds later it goes into the deep sleep. After the one real pull looked at, Wi-Fi hung at the login for 71 s, with a weak signal (-72 dBm). With a good one (-48 dBm) it was back in about 2 s after each of 6 light and deep sleeps in a row, ended by the clock's alarm |
| Plugging the charger in wakes the tablet | works | it stays awake, unless the cover is closed |
| Power off from Linux | works | hold the power key for a second and a half, then "Shut down"; `restart off` in a shell. With the charger plugged in the charging screen comes first. Wi-Fi was there in the one start after it that was looked at |
| Picture while switched off | works | points at the power button and says how full the battery was at shutdown; that number does not change while it is off |
| Charging screen | works | after "Shut down" with the charger plugged in: the battery's level, kept up to date. Pulling the charger switches the tablet off, holding the power key starts it. The tablet is not really off until then; the disks are read-only. A charger plugged in later starts the tablet; it then comes to the same screen, if Linux had switched the tablet off |
| Power key, cover sensor | works | both put it to sleep and wake it. Pressing the key again within about a second only calls the sleep off |
| Power menu: shut down, restart | works | hold the power key for a second and a half. Needs the desktop: before it is up nothing happens |
| Clock | works | the power chip's clock, shared with Android; corrected from the network |
| Lock screen | not done | |
| Notebooks locked in the stock software | works | they ask for the password set there and open with it. Locked folders and documents stay shut, and nothing can be locked or unlocked here |
| Replacing Android altogether | not tested | [replace-android.md](replace-android.md) |

## Screen

| | State | Notes |
|---|---|---|
| Picture, 16 greys, right way round | works | Rust driver `ebc_rs` |
| Fast black-and-white path, greys in a second pass | works | |
| Pen ink drawn by the driver itself | works | black ink; greys and white go the slower way |
| Full refresh | works | a swipe up the right side strip, or Settings, Display |
| Cleaning only the area where something was removed | works | used by the notes app |
| Ghosting | partly | there is a cleaning step after changes, but I still see clearly more ghosting than under Android |
| Turning the screen, by hand and by the sensor | works | |
| A hovering pen changes nothing on screen | works | on purpose |
| The PineNote C driver as a fallback | builds, switchable | needs a converted waveform, see `fw/README.md` |
| Other panels, other waveform versions | not done | timings and sizes are the Nomad's, fixed in the source |

## Input

| | State | Notes |
|---|---|---|
| Pen: position, pressure, tilt, eraser end | works | the pen's side button is not mapped |
| Touchscreen, several fingers | works | |
| Hand on the glass ignored while the pen is near | works | tested with replayed input more than by hand |
| Side strips: swipes, with what each does chosen in Settings | works | in our own programs |

## Power and radio

| | State | Notes |
|---|---|---|
| Battery level and charging state | works | |
| Charging lights | works | two green lights breathe while charging, one is lit steadily when the battery is full or held at 80 %, none without a cable or asleep. The breathing was started by hand, not watched during a real charge yet |
| Stop charging at 80 % | works | not watched over a whole discharge and recharge yet |
| Wi-Fi, WPA2 | works | |
| Wi-Fi, WPA3 | works | with a change to the driver; tested against one access point, not while roaming; after a deep sleep it logs in from scratch |
| Wi-Fi, company logins (802.1X) | not working | there is no page for it |
| Bluetooth, pairing | works | tried with an Android phone. Settings finds and pairs every kind of device. After a deep sleep Bluetooth is started again |
| Bluetooth keyboards, mice, page turners | page turner works, mouse not tried | an Android phone turns pages with an app that acts as a keyboard. An arrow shows where a mouse is while it moves, a click is a tap, the wheel turns pages |
| Bluetooth headphones and speakers | not tried with a device | through BlueALSA; none of our programs plays sound yet |
| Files over Bluetooth, to and from a phone | not tried with a phone | tried on a PC with BlueZ's own file program. Each file is asked about before it comes. iPhones do not offer this |
| USB | device mode only | shell and network to the PC; no host mode, no file transfer mode |

## Programs

| | State | Notes |
|---|---|---|
| Home screen with the recent files, and all files behind a button | works | |
| Notes: pens, erasers, lasso, layers, templates, pages, undo, export to PNG and PDF | works | details in its PARITY list |
| Notes: open Supernote `.note` files | works | |
| Notes: write a notebook of ours as a `.note` | works | the stock notes app opened one, wrote on it and erased parts of our lines |
| Notes: write into an existing `.note` what was written on it here | works, little tested | done when the notebook is closed; keep a backup, I have not opened the result in the stock app yet. If a page cannot be written faithfully, the file is left alone and the writing stays in our own file next to it |
| Handwriting: search and conversion to text | works, rough | offline. A draft to be corrected, not a transcript |
| Planner: to-dos, calendar, digests | works | no reminders, no sync of to-dos and digests |
| KOReader | works | packed separately, see [building.md](building.md) |
| Reader: PDF and EPUB, contents, bookmarks, how pages look (size, margins, spacing, two columns in landscape) | works | no pen notes on documents (marked parts go to the digests), no search, no text selection; DRM books do not open |
| Reader: the place kept in step with KOReader on other devices | works, little tested | through KOReader's own progress sync (Settings, Cloud, KOReader sync). Places were compared with KOReader's engine on five books, the server only with a stand-in. Both devices need the same file; accounts are made in KOReader |
| Settings: Wi-Fi, display, date and time, side strips, battery, storage, cloud login, power | works | |
| Cloud sync with Supernote Cloud | works with limits | download-only is the default and what I use. Two-way sync is written and tested against a stand-in server; look at the "What would change" page in Settings before trusting it with your account. The cloud's interface is not documented and can change |
| Shared notebooks folder with Android | works | needs the Magisk script, see the install guide |
| Other stock apps (mail and so on) | not done | |
| Languages | English only | |

## Known rough edges

- The first start needs a network, or a PC that passes the download on ([install-alongside.md](install-alongside.md), step 5).
- The system lies on Android's data partition, so a factory reset of Android deletes it. The next start of Linux
  installs it again.
- A forced power-off under Linux leaves Android's file system to be repaired by Android. Untested.
- There is a root shell without a password on USB.
- After deep sleep the PC does not get an answer from the tablet over USB until the connection is taken off and on
  again. `sleepd` does that by itself.
- In the night to 31 December 2026 Linux restarted by itself while asleep. I do not know why. `dev/night.sh` records the
  kernel log and the battery over a night, in case it happens again.
