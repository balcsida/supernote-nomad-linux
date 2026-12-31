# Trying barebox

An experiment, not part of the install. I would like to get rid of the vendor's boot loader (u-boot) in the
long run, and [barebox](https://barebox.org) is the candidate. This is the first step: barebox is started by
the vendor's boot loader from the `recovery` partition, as if it were our kernel, and then starts the Linux
image itself. Nothing outside `recovery` and the first block of `misc` is written, so the `uboot` partition
and Android stay as they are.

It answers two questions without any risk to the boot chain: does barebox come up on the Nomad with our
device tree, and can it start our kernel.

State: the scripts start a Linux kernel with an initramfs under QEMU. I have not tried them on the tablet yet.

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

Nobody can see barebox's console on this tablet (the serial port is inside), which is why it leaves that line
in the partition. If barebox cannot start the kernel, it restarts the tablet. A plain restart is answered
with Android.

## Building

```sh
sh nomad/build.sh       # the Linux image, if you have not built it yet
sh barebox/build.sh     # makes out-7.4/nomad-barebox.img
```

It needs a cross gcc (`aarch64-linux-gnu-gcc`), `bison`, `flex`, `lz4` and `mkbootimg` on top of what the
image needs. barebox's source does not fit a file system that ignores case (macOS).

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
then on barebox would be started at every power-on. If it then hangs even once, there is no way out without
opening the tablet. Leave it off until barebox has run for a while.

What can happen:

| What you see | What it means |
|---|---|
| Linux comes up, and `cat /proc/device-tree/chosen/barebox-version` prints a version | It worked |
| The tablet restarts by itself and Android comes up | barebox ran, but could not start the kernel |
| The screen does not change for more than a minute | barebox or the kernel hangs. Hold the power button until the tablet restarts. Android comes up |

In the last two cases the line barebox left says how far it got. As root under Android:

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
