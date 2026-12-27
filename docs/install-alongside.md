# Installing next to Android

This is the setup I use and the only one that is tested. The Linux image goes into the tablet's `recovery`
partition. The stock `boot` partition and Android are not touched. A menu at power-on asks "Linux or Android".

It has run on one tablet, mine. You do this at your own risk. A mistake here can leave the tablet not starting,
and I cannot help you get it back.

## What you need

- A Supernote Nomad with an unlocked boot loader and root through Magisk on the stock system. How to get
  there is not covered here.
- A PC with Linux, `adb`, and the tools from [building.md](building.md).
- A USB cable that carries data.
- Time to read this page to the end first.

## What changes on the tablet

- The `recovery` partition (128 MiB) holds our image instead of the stock recovery. While it does, Android has no
  recovery system: a factory reset or a system update that Android hands to recovery will not happen, because our
  start-up script erases the request. I have not tried either. Put the stock recovery back before you want one
  ([back-to-stock.md](back-to-stock.md)).
- The first block of the `misc` partition is written and erased at every start once the boot menu is on.
- A folder `mainline` on the `cache` partition (`/cache/mainline` in both systems) holds settings, logs,
  downloaded packages, the Wi-Fi passwords you type under Linux and the cloud login.
- One script in `/data/adb/service.d/` (Magisk runs it at every start of Android).
- Linux writes to Android's own storage (`/data/media/0`), so that both systems see the same notebooks.

## Read these first

### Never start the stock recovery while a recovery command may be waiting in `misc`

The boot loader starts the recovery partition for as long as `misc` says so, and the stock recovery then does what
the command says. On my tablet `misc` held an old command to wipe everything (`recovery --wipe_all`), left there
by something before my time, at the old Rockchip position 16 KiB into the partition. The boot loader does not look
there for this Android version, so it never ran. I do not know what the stock recovery reads. So: look at your
`misc` before anything else (step 2), and before you ever put the stock recovery back, switch the boot menu off
and erase the command first. The order is in [back-to-stock.md](back-to-stock.md).

### The boot loader takes over device tree nodes it knows

The vendor's boot loader reads the kernel's device tree and, for a chip it has its own driver for, uses our node
instead of its own description. I once described the power chip (RK817) under its usual name without its full
list of supply rails. The boot loader's driver refused it, and the tablet did not start Linux at all: nothing on
USB, no log, until a forced restart. Our device tree therefore never uses the vendor's name for that chip. If you
change the device tree, read "The boot loader and the device tree" in [hardware.md](hardware.md) first.

### Do not use the hardware watchdog under this kernel

I armed it once as a safety net. It reset the processor as it should, and the tablet did not come back: nothing
on USB, the old picture on the screen, until I held the power button. Do not open `/dev/watchdog` and do not
install anything that does.

### Do not force the tablet off while it runs Linux

Linux has Android's data partition mounted for writing. After a forced power-off (power button held) it is
Android's much older kernel that has to repair that file system. I have not tested how that goes. Leave Linux
through Settings, Power, "Restart into Android", or with `restart android` in a shell. Both unmount first.

### Sleep is new

Deep sleep works on my tablet since 26 December 2026, and I have no measurements of the battery use yet. If yours does not
wake up, hold the power button until it restarts, and create the file `/cache/mainline/light-sleep`: Linux then
uses the light sleep, which needs nothing from the firmware.

### Anyone with a USB cable is root

The Linux system offers a root shell without a password on its USB network and USB serial port. There is no
lock screen either.

## 1. Back up every partition

Do this before anything else, and keep the files somewhere safe. The names are in `/dev/block/by-name/`:

```sh
adb shell su -c 'ls -l /dev/block/by-name/'
```

A loop like this copies each one to the PC and prints the checksum from both sides. Check that the two agree
on every line.

```sh
mkdir backup && cd backup
for p in $(adb shell "su -c 'ls /dev/block/by-name'" | tr -d '\r'); do
  [ "$p" = userdata ] && continue
  adb exec-out "su -c 'dd if=/dev/block/by-name/$p bs=1M 2>/dev/null'" > "$p.img"
  echo "$p  tablet $(adb shell "su -c 'sha256sum /dev/block/by-name/$p'" | cut -c1-64)  file $(sha256sum "$p.img" | cut -c1-64)"
done
```

`userdata` is left out because it is as large as the rest of the storage and changes while Android runs.
Copy your notebooks and documents off the tablet the usual way as well (cloud, USB).

You need at least `recovery.img` to go back, and you want `misc.img` for the next step.

## 2. Look at `misc`

```sh
strings -t d backup/misc.img
```

No output means `misc` is idle (all zeros). Anything that reads `boot-recovery` or `recovery` with options is a
command for the recovery system. If it sits at the very start (offset 0), the boot loader will act on it at the
next start. If it sits further in (16384 on mine), it is an old one that the boot loader ignores, but read the
first warning above again: it must not meet the stock recovery.

Our scripts only ever write and erase the first 2048 bytes, and only when those are empty or hold their own
plain `boot-recovery`.

## 3. Build the image

[building.md](building.md). The result is `out-7.4/nomad-recovery.img`.

## 4. Flash it and start it once

`dev/cycle.sh` does this from the PC, with the tablet in Android:

```sh
adb push dev/reboot-recovery-once.sh /data/local/tmp/     # once, and again whenever the file changes
sh dev/cycle.sh
```

With more than one device on adb: `ANDROID_SERIAL=<serial from adb devices> sh dev/cycle.sh`.

What it does, in order:

1. If the tablet is in our Linux, it sends it back to Android and waits until Android has started.
2. It erases a waiting `boot-recovery` at the start of `misc`, removes the proof of the old image
   (`/cache/mainline/boot-menu-image`) and sets the menu's own choice to Linux for this start.
3. It pushes the image, writes it to `recovery` with `dd`, reads it back and compares the checksum.
4. It checks that the start of `misc` is empty and that the helper on the tablet is the one in this repository.
   If any check fails it stops with "CHECK FAILED, not restarting".
5. It runs the helper, which restarts the tablet into `recovery` once.
6. It waits for the Linux system's USB network (`dev/testnet.sh`).

The helper, `dev/reboot-recovery-once.sh`, is the careful part. It asks the kernel directly for a restart "into
recovery", which sets only a register that the boot loader reads once. `misc` stays empty. If the new image
does not start, hold the power button until the tablet restarts, and it starts Android.

The helper has a requirement that you may not meet: it calls `python3` inside a Linux root folder at
`/data/linux/alpine` on the Android side (it needs two system calls that Android's own tools do not offer).
I had such a folder from earlier experiments. Setting one up is not scripted here, and replacing this with a
small program of its own is on my list.

Without the helper there is `adb reboot recovery`. I used it for the first test images. Android then writes
`boot-recovery` into `misc`, and the boot loader starts the recovery partition at every start until
something erases that. Our start-up script erases it first thing, so with an image that works this is fine.
With an image that does not get that far, the tablet starts the same image again at every power-on, a forced
restart included, and I know no way out of that from software. For a first flash I would not take that
risk; decide for yourself. The flashing itself is then the middle of `cycle.sh` by hand:

```sh
adb push out-7.4/nomad-recovery.img /data/local/tmp/nomad-recovery.img
adb shell "su -c 'dd if=/data/local/tmp/nomad-recovery.img of=/dev/block/by-name/recovery bs=1M conv=fsync'"
# compare: sha256sum out-7.4/nomad-recovery.img   with
adb shell "su -c 'head -c $(stat -c %s out-7.4/nomad-recovery.img) /dev/block/by-name/recovery | sha256sum'"
adb shell rm /data/local/tmp/nomad-recovery.img
```

A good start looks like this: a few seconds after Android disappears from USB, the PC sees a new USB device
(`lsusb` shows `1d6b:0104`), and the screen shows two boxes, "Linux" and "Android". After 10 seconds without
a touch the last choice starts. `cycle.sh` sets that to Linux for this start.

`testnet.sh` wants NetworkManager's `nmcli` and `sudo` without a password. If your PC has neither, set the
address by hand: [shell.md](shell.md).

## 5. The first start of the desktop

The image holds the kernel, the drivers and our programs. The Wayland compositor (sway) and what it needs are
Alpine packages, about 300 MB unpacked, and are fetched on the first start. That needs a network, and on the
first start the tablet knows no Wi-Fi network yet, so the first start needs a shell ([shell.md](shell.md)).

Either join your Wi-Fi from the shell and start the desktop:

```sh
iwctl station wlan0 scan; iwctl station wlan0 get-networks
iwctl --passphrase PASSWORD station wlan0 connect NAME
desktop
```

Or, without Wi-Fi, let the tablet fetch through the PC over USB. On the PC run `python3 dev/apk-proxy.py`
(it forwards to Alpine's package mirror and nothing else), then on the tablet `desktop UNIXTIME`, with the
PC's `date +%s` as the number: so that the downloads see the right date.

After the first start the packages are kept on the cache partition as one image
(`/cache/mainline/desktop.sqfs`), and every later start takes it from there. Wi-Fi networks you joined are kept
too (`/cache/mainline/iwd`). From then on Settings, Wi-Fi does the same from the screen.

Wi-Fi limits: WPA2 only. WPA3-only networks and company logins (802.1X) do not work.

## 6. The menu at every power-on

Until now a restart always lands in Android. To have the menu at every power-on:

```sh
adb push dev/android-boot-menu.sh /data/local/tmp/
adb shell "su -c 'cp /data/local/tmp/android-boot-menu.sh /data/adb/service.d/nomad-boot-menu.sh && chmod 755 /data/adb/service.d/nomad-boot-menu.sh && touch /cache/mainline/boot-menu-on'"
```

Then restart Android. From now on, at every start of Android the script tells the boot loader to start the
recovery partition next time, and our Linux erases that again the moment it runs and asks its question.
The script writes only when all three of these hold:

- the switch file `/cache/mainline/boot-menu-on` is there;
- the recovery partition holds exactly the image that last showed the menu and was told "Linux". That image
  writes its checksum to `/cache/mainline/boot-menu-image`. So an image that never got that far is never
  started again and again, and neither is the stock recovery;
- the start of `misc` is empty. Somebody else's command there is left alone.

Under Linux, Settings, Power, "Restart" and the `restart` command follow the same three rules.

To have Android start directly again, delete the switch file. The next start may still ask once.

The same script has a second job, see below. Install it even if you do not want the menu, and leave the
switch file away.

## The shared notebooks

After you choose Linux, the start-up script mounts Android's data partition (f2fs) for writing at `/android`,
and the programs use `/android/media/0` as their files folder. That is the storage you see under Android,
with its `Note` and `Document` folders, so a notebook is the same file in both systems.

Files that Linux creates there belong to root and lack Android's SELinux label, and Android's apps are refused
them. `android-boot-menu.sh` puts that right at every start of Android: everything owned by root under
`/data/media/0` gets the owner and the label of the folder it lies in.

If the data partition cannot be mounted, the programs fall back to `/cache/mainline/files`.

## If the tablet does not come back

- Wait. Without a screen the start-up script restarts into Android by itself after three minutes.
- Hold the power button until the tablet restarts. If you came through the helper, or the image had already
  erased `misc`, the next start is Android.
- From Android, read what the Linux side wrote: `/cache/mainline/dmesg.txt` and `/cache/mainline/state.txt`.
  If they are older than your attempt, the kernel never reached the start-up script.
- Put the stock recovery back: [back-to-stock.md](back-to-stock.md).

I have not needed the Rockchip USB download mode and cannot tell you how to reach it on this tablet.
