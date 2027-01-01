# Running without Android: notes, not a guide

I have not done this. Nobody has, as far as I know. Nothing on this page is tested, and there are no commands
here on purpose. If you try it, you are the first, and a mistake can leave you with a tablet that starts
nothing and has no way back that I know of.

"Replacing Android" would mean putting our kernel image into the `boot` partition, so that the boot loader
starts Linux directly and the stock system is gone or never started.

## What you get today without doing this

The tested setup already behaves like "Linux first" if you want it to. The boot menu starts the last choice by
itself after 5 seconds, so a tablet that was last in Linux comes up in Linux. Android stays in `boot` as the
way back, and that way back is what has saved my tablet every time a test image did not start. I would keep it.

## What Linux still gets from Android

These work today only because Android runs now and then, or because flashing goes through it:

- Flashing and updating: every image so far was written from rooted Android with `adb` and `dd`. Without
  Android there has to be another way: writing the partition from the running Linux (possible in principle,
  never tried), or Rockchip's USB download mode (I do not know how to enter it on this tablet and have never
  used it).
- The way back: a forced restart before the desktop is up lands in Android today. With Linux in `boot` there is nothing behind it.
- The Wi-Fi chip's clock: its 32 kHz clock comes from the power chip (RK817). Android
  leaves it on and a restart does not reset the chip. Started cold, straight into Linux, our driver turns it on, but
  perhaps too late for that start, and Wi-Fi may not come up. Fixing it means describing more of the RK817 to Linux, which has its own trap
  ([hardware.md](hardware.md), "The boot loader and the device tree").
- The battery gauge's kept values: our driver reads the charge counter and the learned capacity and never
  writes them, because Android's driver keeps them. Without Android nobody keeps them. I do not know how far
  the level reading drifts then.
- The files folder: the programs use Android's storage (`userdata`, f2fs, Android's folder layout). Without
  Android that partition could be formatted as something simpler, but the start-up script would need to change,
  and the fallback today is the small `cache` partition.
- Wi-Fi firmware: it is copied from the stock system once, at build time. Keep your backups.

## What is not there yet and would hurt

- Power off. It is written (hold the power key, "Shut down") but not tried yet.
- A lock screen.
- System updates from Ratta, and all of Ratta's apps, would be gone for good unless you restore your backups.

## What is unknown about the boot loader

- Whether it treats an image in `boot` exactly like one in `recovery`. The image format is the same (Android boot
  image, header version 2), and `build.sh` already writes the header the way the stock images have it. The boot
  loader is unlocked, and it has accepted our image in `recovery`. That is all I know.
- How many bytes of `boot` it loads. For `recovery` the image has to stay under the stock image's size. The limit
  for `boot` would have to be found the same way, from your own stock `boot` image.
- What it does with `misc` then. From reading Ratta's published u-boot source, it takes the Android version from
  the header of the image in `boot` to decide where in `misc` it looks for commands. Our build writes version 11,
  as stock has. If that ever differed, the boot loader could start reading the old position, where my tablet
  holds a wipe command ([install-alongside.md](install-alongside.md), first warning). I have not tested any of
  this.
- What the start-up script should do. Today it erases the recovery request and asks "Linux or Android". In
  `boot` neither makes sense as it is.

## If you want to work on this

The order I would go in, none of it done:

1. Power off, while Android is still there. (Sleep and the clock work now.)
2. The RK817 described fully enough that Linux owns the Wi-Fi clock, tested with the image still in `recovery`.
3. A way to flash from Linux itself, tested on the `recovery` partition while Android in `boot` is the way back.
4. Only then an image in `boot`, with every partition backed up off the tablet first.

If you get further than this page, please write it down and open a pull request.
