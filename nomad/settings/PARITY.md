# Settings: what the Supernote offers and what is here

What Ratta's own software for the Nomad and Manta ("Chauvet") offers in its settings, described
in our own words, and the state of each in this program. This is a list of abilities, not of
looks or wording: nothing of Ratta's is copied.

Sources, read 2026-12-25: Ratta's user manual for the X2 series (V3.24.38, through a text
mirror; the pictures in it, which hold most lists of values, could not be read), Ratta's
support articles and change log on support.supernote.com up to firmware 3.32.46, and one
third-party review for the order of the sections. Lines marked (?) could not be checked
against Ratta's own text.

State: **done**, **partly**, **not done** with the reason.

## Wi-Fi

| Setting | What the Supernote does | State here |
|---|---|---|
| Wi-Fi switch | turns the radio on or off | **done**: on the Wi-Fi page; kept for the next start (`wifi=`, needs the line for `init` below) |
| Network list | lists the networks in reach; one is picked and its password typed | **done**: list with a strength picture and a lock on protected ones, join with the on-screen keyboard, the network in use, its address; "look again" is the icon in the bar |
| Add network | joins a network that hides its name: name, kind of security, password | **done**: name and password (empty for an open one); iwd finds out the kind itself |
| Forget, disconnect | (?) not described in what was read; any Wi-Fi settings have it | **done**; forgetting asks first |
| Certificate for a network | offers to install a certificate where a network wants one | **not done**: networks with a company login (802.1X) are listed as not supported; iwd can do them from a hand-written file |
| WPA3 | (?) | **done**, with our change to the Wi-Fi driver |

## Bluetooth

| Setting | What the Supernote does | State here |
|---|---|---|
| Bluetooth switch | (?) not described in what was read | **done** as far as a PC can show: off until switched on, kept for the next start (`bluetooth=`); the `bluetooth` script of the system does the work |
| Devices | (?) headphones, page turners | **done** as far as a PC can show: search finds every device that says its name; pair (the code to type or to compare is shown), connect, disconnect, forget after a question; one that is paired comes back by itself |
| Keyboard layout | (?) | **done**, ours, on the "Display" page: English (US) or Hungarian (`keyboard_layout=`), for every program at once, on real keyboards and on the one on the screen (`ui::LAYOUTS`) |
| Receive files | over Wi-Fi, from a browser | **done** as far as a PC can show, ours, over Bluetooth: "Receive files", then a question for each file; notebooks go to `Note`, all else to `Document` |
| Send files | (?) | **done** as far as a PC can show, ours: "Send" among what is ticked in Home opens this program with the paired devices that take files |

## Display

| Setting | What the Supernote does | State here |
|---|---|---|
| Full refresh | a swipe up on a side bar redraws the screen to clear shadows | **done**: a row on the Display page; the side-strip swipe was there already (`desktop`) |
| Auto refresh | a switch for refreshing by itself (what sets it off is not described) | **partly**: how soon greys follow black and white, three named choices (sooner, balanced, later: 1, 3 and 5 s in the driver); no timed full refresh |
| Grey rendering | none: the Supernote has no such setting | **done** beyond parity: the driver's three dither patterns as "Pattern", "Grain", "Fine grain" |
| Rotation | a switch in the pull-down menu turns the screen with the device | **done**: "Portrait" or "Landscape" by hand, kept for the next start, and "Auto-rotate", which follows the tablet's turn sensor (the `autorotate` program) |
| Sleep screen: built-in | two built-in pictures | **partly**: a blank page, or the word "Sleeping"; handed to the driver, kept, set again by `settings apply` |
| Sleep screen: own picture | a picture from storage, moved and scaled, fill or fit; PNG, JPG, WEBP | **partly**: `sleep.png` in the state folder, fitted and centred, offered as "Your picture" when the file is there; no picker, PNG only |
| Sleep screen: last page | keeps the page that was open on screen while asleep | **not done**: the driver can skip the picture for one sleep only (`no_off_screen`), so whoever starts sleep has to ask each time; nothing starts sleep yet |
| Font size | system font size | **not done**: one font, one size per kind of row |

## Date and time

| Setting | What the Supernote does | State here |
|---|---|---|
| Time from the network | a switch; on by default | **partly**: "Set from the network" on the page; at start `desktop` does it whenever there is a network; no switch to stop that |
| Time zone | picked from a list | **done**: 58 zones, kept; reaches other programs through `TZ` (line for `desktop` below) |
| First day of the week | (?) | **done**: Monday, Sunday or Saturday, for the planner's months (`week_start=`) |
| Date and time by hand | set when network time is off | **done**: two fields, date as `2026-12-25` and time as `14:30` (any sign between the numbers will do); lost at the next restart, the tablet's clock chip has no driver yet |
| 24-hour clock | switch between 24 and 12 hours | **not done**: always 24 hours |
| Date format | a choice of formats | **not done**: always year-month-day |

## Power

| Setting | What the Supernote does | State here |
|---|---|---|
| Battery level | shows the percentage | **done** where the power chip's driver is there (`/sys/class/power_supply/rk817-battery`): a "Battery" row with the level, and a page with level, state and health (what it holds now against when new); no row without the driver |
| Charge limit | not offered | **done**, ours: "Stop charging at 80 %" writes the driver's `charge_control_end_threshold` and keeps `charge_limit=80` (or `100`) for the system's start, which hands it to the chip again |
| Auto sleep | time without use before sleep; a list with "never" (values not readable) | **done** where `sleepd` runs: "When not used" under "Display", never, after 5 or after 15 minutes (`auto_sleep=`); ours: "Stay awake while plugged in" (`awake_plugged=on`), with which these minutes do not pass on a charger. The power key and the cover still put it to sleep |
| Auto power off | time without use before shutting down | **not done**: `restart off` would do it, nothing counts the time yet |
| No-load shutdown | a power-saving switch (meaning not readable) | **not done**: unknown what it does |
| Power menu | not looked up | **done**, ours: the power key held for a second and a half (`sleepd`) shows "Restart" and "Shut down" (`settings power`) |
| Restart | restart with a question first | **done**: "Restart" (`restart`) and "Restart into Android" (`restart android`), each after a question |
| Boot menu | not there | **done**, ours: "Wait time" under "Boot menu" on "Power": off, 3, 5, 10 or 30 seconds (`boot_wait=`), where the menu is switched on |
| What a start opens | not looked up | **done**, ours: "Continue where I left off" under "At start", on unless switched off (`open_last=`); the home screen reads it when the tablet starts and opens the notebook or document that `notes` or `reader` opened last, in place of the recent files |

## Storage, system

| Setting | What the Supernote does | State here |
|---|---|---|
| Storage (?) | a review says device information is shown under System | **done**: free and total of `/cache`; what notebooks, documents and the system's packages take |
| Version | shows the software version, checks for and installs updates | **done**: tablet name, system and kernel version, the licences of font, icons and programs; "Updates" looks for newer packages of the system and of our programs and installs them, with a progress bar. The kernel comes with the image, which is built on a PC |
| Serial number, certificates | shows regulatory pictures | **not done** on purpose: no identifiers of the device are shown or kept |
| Backup and restore | saves and restores digests and stickers | **not done**: no such data here |
| Factory reset | wipes data and the account | **not done**: would mean deleting `/cache/mainline`; too dangerous for a row in a list for now |
| Language, region | four languages, a region | **not done**: English only |
| User manual, feedback | opens the manual, sends feedback to Ratta | **not done**: nothing to open or to send to |

## Account and sync

| Setting | What the Supernote does | State here |
|---|---|---|
| Log in, log out | ties the device to an account; a code confirms a new device | **done** through the `sncloud` program: account, password and e-mailed code are typed here and handed to it through a pipe (`sncloud login --stdin`), the password and the code are kept nowhere, the e-mail address is kept to show "Logged in as" (`cloud_account=`); logging out asks first (`sncloud logout`) |
| Sign up, reset password | makes an account or a new password on the device | **not done**: done on Ratta's website |
| Sync now | a button in the pull-down menu | **done** as far as a stand-in for `sncloud` can show: "Sync now", "Preview" (a list of names and what happens to each), when the last sync was ("Today 14:32", "Yesterday 23:12") and what it did in one line, files of a kind the cloud does not take counted as "kept on this tablet"; `settings sync` does the same from a command line. Not yet run against the real cloud |
| Auto sync | syncs by itself when the file list is opened | **done**: off, every 15 minutes or every hour (`sync_every=`); `settings apply` and a change of the setting start `sncloud sync --every MINUTES` in the background and stop the one before (its number is in `/run/nomad-sync.pid`) |
| Which folders | ticks the folders that sync | **done**: a tick list of Note, Document, EXPORT, SCREENSHOT, INBOX and MyStyle (`sync_folders=`); they land in the tablet's files folder (`$NOMAD_FILES`), or where an older `sync_folder=` line says |
| What syncs (to-dos, digests) | switches per kind of data | **not done**: only notebooks exist here |
| KOReader's progress sync | nothing like it | **ours**: name, password and server for the reader's sync with KOReader on other devices, handed to `reader sync login --stdin` through a pipe; the reader keeps the key in `kosync.txt`, the password is kept nowhere |
| Other clouds | Dropbox, Google Drive, OneDrive; a private Supernote cloud | **not done** |
| Server region | picks the cloud's region | **not done**: `sncloud` talks to the one server it knows |

## Pen, touch and gestures

| Setting | What the Supernote does | State here |
|---|---|---|
| Pen calibration | touch crosses on the screen to line the tip up with the ink | **not done**, not needed so far: pen and ink are one pixel grid in the drivers; revisit if a unit shows an offset |
| Writing without touching | sliders against ink that starts before the tip lands | **not done**: the pen driver reports "down" from the pen's own switch; no complaint yet |
| Side button | what the button on some pens does while held | **not done** here: the notes app's business (it gets the button) |
| Pen and eraser kind | modes for Ratta's eraser pen and for other makers' pens | **not done**: the notes app treats a pen's other end as an eraser |
| Hand, writing posture | which side bar does what; eight ways of holding the pen | **partly**: the "Side strips" page chooses what each of the four swipes (left or right strip, up or down) does in a notebook and in a document, from what each program can do (`ui::strips`; kept as `strip_PROGRAM_SWIPE=WORD`, read by the programs at every swipe), and sets them all to default; nothing about how the pen is held |
| Eraser and lasso gestures | what two fingers held on a bar or the screen do | **not done**: the notes app's business |
| Finger touch on or off | none found in what was read | not offered |

No page for the others: none of them has a meaning in this system yet.

## Not in this system at all

Screen lock, setting the password that locks files, the app store and plugins, sideloading,
the sidebar's contents, handwriting recognition, sending files from a browser, the internet through a phone's Bluetooth,
screen mirroring, screenshots, search, the usage-report switch.

## Unfinished in what is here

- Nothing of this program has run on the tablet. Every page was drawn and looked at on a PC,
  upright and lying; the programs it runs (`iwctl`, `date`, `sncloud`, `restart`) are
  stand-ins in the tests.
- `iwctl`'s tables are read by column position, taken from iwd 3.12's source, not from a
  real run.
- Dates on the cloud page come from `date -d @SECONDS`; busybox's `date` on the tablet has
  not been asked yet.
- A page is drawn before the system is asked anything and filled in when the answers are
  in; while one is out the program looks for it every 20 ms, because `ui` cannot yet be woken
  from a thread. What was heard is remembered while the program runs, not from run to run.
- No picker for the sleep picture: it is a file put into the state folder.
- What the automatic sync says is thrown away; the cloud page shows what `sncloud status`
  kept of it.
