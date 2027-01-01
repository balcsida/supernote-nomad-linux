# Updating to a newer image

Build the new image ([building.md](building.md)), then flash it the same way as the first one:

```sh
sh dev/cycle.sh
```

The tablet may be in Linux or in Android when you start it. The script sends a running Linux back to Android
first.

What matters for an update:

- The script erases a waiting `boot-recovery` and removes `/cache/mainline/boot-menu-image` before it flashes.
  So the boot menu is off for the new image until that image has shown the menu once and was told "Linux".
  After that the menu arms itself again. You do not have to do anything, but the first restart after an
  update can land in Android.
- If the new image does not start, hold the power button until the tablet restarts. It starts Android. Flash
  the previous image again, or the stock recovery.
- Nothing in `/cache/mainline`, in the notebooks folder or in the installed system is touched by an update, except
  the few files of ours in its `/etc` ([architecture.md](architecture.md)).
- When the list of desktop packages in `nomad/initramfs/desktop` changes, the new ones are fetched at the next
  start. Without a network the desktop starts as it was and tries again next time.

If you flash by hand instead (the `dd` lines in [install-alongside.md](install-alongside.md)), the checksum
kept in `boot-menu-image` no longer matches the partition, so neither side arms the menu until the new image
has proven itself. That is on purpose. Do erase a waiting `boot-recovery` first, as the script does: otherwise
the boot loader is sent into an image that has never run.

Keep the image you are replacing until the new one has started.

## Alpine's packages

The installed system is updated like any Alpine, in a shell ([shell.md](shell.md)):

```sh
apk update && apk upgrade
```

The kernel is not one of its packages, it comes with the image.

## Starting over with a fresh system

Delete the folder in Android, as root, and the next start of Linux installs a new one. Your notebooks, settings and
Wi-Fi networks are elsewhere and stay:

```sh
adb shell "su -c 'rm -rf /data/nomad-linux'"
```

## From an image before 2027

Older images ran from memory and kept the desktop's packages in `/cache/mainline/desktop.sqfs`. The new ones do not use
it. Once you are sure you will not go back to an old image, delete it to get about 110 MB of the small cache
partition back:

```sh
rm -rf /cache/mainline/desktop.sqfs /cache/mainline/desktop.sqfs.for /cache/mainline/apk
```
