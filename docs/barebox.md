# Trying barebox

An experiment, not part of the install. I would like to get rid of the vendor's boot loader (u-boot) in the
long run, and [barebox](https://barebox.org) is the candidate. This is the first step: barebox is started by
the vendor's boot loader from the `recovery` partition, as if it were our kernel, and then starts the Linux
image itself. Nothing outside `recovery` and the first block of `misc` is written, so the `uboot` partition
and Android stay as they are.

It answers two questions without any risk to the boot chain: does barebox come up on the Nomad with our
device tree, and can it start our kernel.

State: it works. On 2026-12-31 barebox v2026.12.0 started the 7.4 image on my Nomad this way, on the fourth
try. [What went wrong before](#what-went-wrong-before) is at the end.

## How it works

During the trial the `recovery` partition (128 MiB) looks like this:

| From | What |
|---|---|
| 0 | barebox, packed as an Android boot image (header version 2) with the device tree of the Linux image |
| 64 MiB | the Linux image, unchanged |
| 127 MiB | one line of 64 bytes, where barebox says how far it got |

The vendor's boot loader loads barebox like a kernel and hands it the device tree, with the memory layout
and the command line filled in. barebox passes that same device tree on, so the kernel gets what it always
got, plus `/chosen/barebox-version`. Kernel and initramfs are read straight from the kept image.

Nobody can see barebox's console on this tablet (the serial port is inside). So it leaves word in two places:
that line in the partition, and its whole console in the RAM area that the kernel keeps for crash logs
(ramoops), which survives a restart. If barebox cannot start the kernel, it restarts the tablet. A plain
restart is answered with Android.

## Building

```sh
sh nomad/build.sh       # the Linux image, if you have not built it yet
sh barebox/build.sh     # makes out-7.4/nomad-barebox.img
```

It needs a cross gcc (`aarch64-linux-gnu-gcc`), `bison` and `flex` on top of what the image needs. barebox's
source does not fit a file system that ignores case (macOS).

The build applies the patches in `barebox/` to barebox's source: `crumb.patch` is the console in RAM,
`emmc-max-clock.patch` is a fix the eMMC needs.

The barebox image fits exactly one Linux image: the places of that image's kernel and initramfs are built
into it. `barebox/try` refuses it for any other image.

## Trying it

Read this to the end first. The Linux image in `recovery` has to be the one the tablet is running, and it has
to be the one `barebox/build.sh` was run for.

Copy `out-7.4/nomad-barebox.img`, `out-7.4/reboot-recovery`, `barebox/try` and `barebox/back` to the tablet
(see [shell.md](shell.md)), then as root:

```sh
ONCE=./reboot-recovery sh try nomad-barebox.img
```

`try` copies the Linux image 64 MiB into the partition, erases a waiting `boot-recovery` in `misc`, switches
the boot menu off (it moves `/cache/mainline/boot-menu-on` to `boot-menu-on.trial`), writes barebox to the
start of the partition, checks all of it by reading it back, and restarts into `recovery` once.

The boot menu is off on purpose. With it on, the first good start would write `boot-recovery` again, and from
then on barebox would be started at every power-on. Keep it off until you have seen barebox start Linux.

After that you can have the menu back, under Linux as root:

```sh
mv /cache/mainline/boot-menu-on.trial /cache/mainline/boot-menu-on
```

barebox's start-up script erases `boot-recovery` before it does anything else, and Linux writes it again half a minute
after its desktop is up. So if barebox cannot start the kernel, or the kernel hangs, the next start is Android's, as
without barebox. One risk stays: if barebox hangs before its script runs (before the letter `l` in the table below),
the order is still there and every start ends in the same hang. The only way out is then to open the tablet. I have
not seen this happen.

What can happen:

| What you see | What it means |
|---|---|
| Linux comes up, and `cat /proc/device-tree/chosen/barebox-version` prints a version | It worked |
| The tablet restarts by itself and Android comes up | barebox ran, but could not start the kernel |
| The screen does not change for more than a minute | barebox or the kernel hangs. Hold the power button until the tablet restarts. Android comes up |

In the last two cases barebox's console says what happened. As root under Android:

```sh
cat /sys/fs/pstore/console-ramoops-0
```

The first line is a row of letters, one for each stage barebox reached and a dot for each it did not. Below
it is everything barebox printed.

| Place | Letter | Stage |
|---|---|---|
| 1 to 8 | `a` to `h` | barebox's first code: entered, moved, memory found, started, MMU on, unpacked, linked, device tree handed on |
| 9 to 11 | `i` `j` `k` | barebox itself: entered, drivers starting, drivers done |
| 12 | `l` | the start-up script runs |
| 13 | `M` or `m` | the eMMC is there, or not |
| 14 | `R` or `r` | the `recovery` partition is there, or not |
| 15, 16 | `K` `W` | the place for the status line was found (`k` if not), the line was written (`w` if not) |
| 17 | `n` | the script that starts the kernel runs |
| 18 | `S` or `s` | kernel and initramfs were found in the kept image, or not |
| 19, 20 | `g` `x` | barebox gave up, and is about to restart the tablet |

`abcdefghijklMRKWnS......` and Android means barebox started the kernel and the kernel did not come up. Our
own kernel does not show this file, so after a good start there is nothing to read.

The line in the partition says the same in short, and is still there when the RAM is not:

```sh
dd if=/dev/block/by-name/recovery bs=512 skip=260096 count=1 2>/dev/null | head -c 63
```

An empty line means barebox never got to its own scripts, or did not find the eMMC.

With the boot menu off, every later restart ends in Android too. To get into barebox again from there, run
`/data/local/tmp/reboot-recovery` as root, like `dev/cycle.sh` does.

## Going back

Under Linux, however it was started:

```sh
sh back
```

It prints the line barebox left, copies the Linux image back to the start of the partition, checks it, and
switches the boot menu back on if `try` switched it off.

From Android, flash the image as usual: `sh dev/cycle.sh` ([updating.md](updating.md)). Then move
`/cache/mainline/boot-menu-on.trial` back to `boot-menu-on` by hand, and remove `/cache/mainline/barebox-trial`.

## What went wrong before

The first three tries ended in Android after about 15 seconds, with an empty status line.

barebox itself ran every time, up to its scripts. It just had no eMMC. Its driver for the eMMC controller
takes the highest clock rate from `max-frequency` in the device tree and from nowhere else. Our device tree
has no such line, because Linux takes the limit from the controller's clock. barebox then ran the eMMC at
0 Hz, so every command timed out. `barebox/emmc-max-clock.patch` makes the driver do what Linux does. I think
this should go to barebox upstream.

I only found this after barebox could tell me. That is what `barebox/crumb.patch` is for.

Two smaller things came up under QEMU already. barebox refuses a second slice inside a partition if it
lies before the first one, so `barebox/build.sh` names the slices from the highest offset down. And a boot
script whose last command fails is not started, so the status line is written first.
