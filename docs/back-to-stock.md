# Going back to stock

The stock `boot` partition and Android were never changed, so going back means: switch the boot menu off,
make sure nothing is waiting in `misc`, and only then put the stock recovery image back.

The order matters. With the boot menu on, the start of `misc` says "start recovery" most of the time. If the
stock recovery is in the partition when the boot loader follows that, it is the stock recovery that starts,
with whatever it finds in `misc`. See the first warning in [install-alongside.md](install-alongside.md).

Do all of this from Android, as root (`adb shell`, then `su`).

## 1. Switch the boot menu off

```sh
rm -f /cache/mainline/boot-menu-on /cache/mainline/boot-menu-image
rm -f /data/adb/service.d/nomad-boot-menu.sh
```

## 2. Erase the command the menu left in `misc`

This is the same line `dev/cycle.sh` runs before every flash. It only writes if the block starts with
`boot-recovery`:

```sh
[ "$(dd if=/dev/block/by-name/misc bs=13 count=1 2>/dev/null)" = boot-recovery ] && dd if=/dev/zero of=/dev/block/by-name/misc bs=2048 count=1 conv=fsync
```

Check that the first block is empty now. This must print 0:

```sh
dd if=/dev/block/by-name/misc bs=2048 count=1 2>/dev/null | tr -d '\000' | wc -c
```

## 3. Look at the rest of `misc`

Copy the partition to the PC and look for text in it:

```sh
adb exec-out "su -c 'dd if=/dev/block/by-name/misc 2>/dev/null'" > misc-now.img
strings -t d misc-now.img
```

No output is what you want. On my tablet there is an old wipe command 16384 bytes in (see the warning). The
boot loader ignores that position, and I do not know whether the stock recovery does. I have left mine alone. If
yours has one too and you want it gone, zeroing that block would be
`dd if=/dev/zero of=/dev/block/by-name/misc bs=2048 seek=8 count=1 conv=fsync`. I have not run that line on
my tablet.

## 4. Write the stock recovery back

Use your own backup from before the install:

```sh
adb push backup/recovery.img /data/local/tmp/recovery.img
adb shell "su -c 'dd if=/data/local/tmp/recovery.img of=/dev/block/by-name/recovery bs=1M conv=fsync'"
adb shell "su -c 'sha256sum /dev/block/by-name/recovery'"     # compare with: sha256sum backup/recovery.img
adb shell rm /data/local/tmp/recovery.img
```

The backup is the whole partition, so the two checksums must be equal.

## 5. Clean up, if you want

- `/cache/mainline` holds the Linux side's settings, its logs, the Wi-Fi passwords typed under Linux and the
  cloud login. Before the shared storage existed it also held notebooks (`/cache/mainline/files`). Look
  before you delete it.
- `/data/nomad-linux` is the installed Linux system, about 310 MB. Your own files in it (`root/`) go with it.
- `/data/local/tmp/reboot-recovery`, which `dev/cycle.sh` put there.
- Notebooks and documents written under Linux are ordinary files in the tablet's storage and stay.

## About Android putting the recovery back by itself

Stock Android has a service that rewrites the recovery partition from the `boot` partition at every start. On my
tablet it fails as long as `boot` is patched by Magisk, which is why our image stays where it is. If you put the
unpatched `boot` image back (for example by uninstalling Magisk) while our image is still in `recovery`,
expect Android to overwrite it with the stock recovery at its next start. Do steps 1 to 3 before that.
