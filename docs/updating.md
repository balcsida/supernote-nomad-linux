# Updating to a newer image

Build the new image ([building.md](building.md)), then flash it the same way as the first one:

```sh
sh dev/cycle.sh
```

The tablet may be in Linux or in Android when you start it. The script sends a running Linux back to Android
first (after unmounting Android's storage).

What matters for an update:

- The script erases a waiting `boot-recovery` and removes `/cache/mainline/boot-menu-image` before it flashes.
  So the boot menu is off for the new image until that image has shown the menu once and was told "Linux".
  After that the menu arms itself again. You do not have to do anything, but the first restart after an
  update can land in Android.
- If the new image does not start, hold the power button until the tablet restarts. It starts Android. Flash
  the previous image again, or the stock recovery.
- Nothing in `/cache/mainline` or in the notebooks folder is touched by an update.
- When the list of desktop packages in `nomad/initramfs/desktop` or the Alpine release changes, the kept
  desktop image (`/cache/mainline/desktop.sqfs`) is made again at the next start. That needs Wi-Fi (or the
  kept package files) and takes a minute or so.

If you flash by hand instead (the `dd` lines in [install-alongside.md](install-alongside.md)), the checksum
kept in `boot-menu-image` no longer matches the partition, so neither side arms the menu until the new image
has proven itself. That is on purpose. Do erase a waiting `boot-recovery` first, as the script does: otherwise
the boot loader is sent into an image that has never run.

Keep the image you are replacing until the new one has started.
