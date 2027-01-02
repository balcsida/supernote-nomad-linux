# Building the image

`nomad/build.sh` builds the kernel, the Rust modules and the programs, and packs them into
`out-7.4/nomad-recovery.img`. It does not flash anything.

I build on x86-64 Arch Linux with clang 23 and Rust 1.99. Other distributions should work if they have the
same tools, but I have not tried them.

## What you need on the PC

- `git`, `make`, `curl`, `cpio`, `gzip`, `lz4`, `tar`, `depmod` (kmod)
- clang, lld and the LLVM tools. The kernel is built with `LLVM=1`, so no cross gcc is needed.
- Rust with `cargo`, the `rust-src` component and the target `aarch64-unknown-linux-musl`:

  ```sh
  rustup component add rust-src
  rustup target add aarch64-unknown-linux-musl
  ```

- `bindgen` (the kernel's Rust support needs it; `rust-bindgen` on Arch)
- `mkbootimg` (in `android-tools` on Arch)
- `adb`, for flashing later

Once you have the kernel source (next section), the kernel can tell you if it is happy with your Rust setup:

```sh
make -C linux-7.4 ARCH=arm64 LLVM=1 rustavailable
```

## What you bring yourself

1. The kernel source, as a git checkout of the plain `v7.4` tag in a folder called `linux-7.4` at the top
   of this repository:

   ```sh
   git clone --depth 1 --branch v7.4 https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git linux-7.4
   ```

   Use a checkout that is only for this build. Every run of `build.sh` resets it (`git reset`, `git checkout`,
   `git clean -fd`) and applies `nomad/patches-7.4/*.patch` again. Anything else in that folder is lost.

2. The Wi-Fi and Bluetooth firmware from your own tablet, in `fw/brcm/`. See [fw/README.md](../fw/README.md).
   The build stops with a message if it is missing.

3. Your unit's VCOM value in the device tree, if it is not 1.70 V. See [hardware.md](hardware.md), "VCOM".

The waveform is not needed for the build. The tablet's own copy is read at every start.

## What the script downloads

- Alpine's minirootfs 3.25.1 for aarch64 (the base of the initramfs and of the installed system), into `dl/`.
- The Alpine packages that the first start installs without a network (OpenRC, iwd, dbus and what they need) and
  musl's headers, with pinned versions, into `dl/apk/`.
  Alpine removes old package versions from its mirrors. If a download fails with a 404, take the current
  version numbers from Alpine's package index and change the list in `build.sh`.
- Alpine's package program as one static file, into `dl/`. It makes the packages of our programs, which are packed into
  the image ([updating.md](updating.md)).
- The Rust crates of the programs, through cargo (`Cargo.lock` files are in the repository).

## Build

```sh
sh nomad/build.sh
```

The first run takes a while because it builds the whole kernel. At the end it prints the image's size and
stops with "image too large" if the image is 65,000,000 bytes or more. The boot loader may load only as many
bytes as the stock recovery image had, so the image has to stay below that. Mine is about 55 MB.

The folders it makes (`build-7.4/`, `out-7.4/`, `dl/`, the crates' `target/`) are in `.gitignore`.

## Built by GitHub

`.github/workflows/image.yml` builds the image at every push that changes it. What a public repository builds anybody can
download, so that image has no Wi-Fi and Bluetooth firmware (`NO_FIRMWARE=1`). Download it, then put in the firmware
from `fw/brcm/`. This needs `mkbootimg`, `unpack_bootimg`, `cpio` and `lz4`:

```sh
gh run download -n image-without-firmware
sh nomad/add-firmware.sh nomad-recovery.img nomad-recovery-complete.img
```

## Two things that do not fit into the image

Both go to the tablet's cache partition over USB, with Linux running (`dev/testnet.sh` first). Without them the
rest works the same.

```sh
sh dev/to-tablet.sh nomad/recognise/model recognise   # handwriting recognition, 14 MB
sh nomad/koreader/pack.sh                             # makes out-7.4/koreader.sqfs, 58 MB (needs mksquashfs)
```

`koreader.sqfs` belongs at `/cache/mainline/koreader.sqfs`. On the tablet run `nc -l -p 5000 > /cache/mainline/koreader.sqfs`,
then on the PC `nc -N 172.16.42.1 5000 < out-7.4/koreader.sqfs`.

## Tests on the PC

The crates have tests that run without a tablet:

```sh
for c in snformat ui bootmenu home notes reader planner recognise settings sncloud keyboard; do (cd nomad/$c && cargo test); done
```

One test in `settings` (`pages_are_drawn_before_the_system_answers`) measures time and can fail on a busy
PC. It passes when run alone.

The browser has a test of its own, in a container (podman, docker or Apple's `container`), to run for every new
Firefox ESR as well:

```sh
sh nomad/browser/test.sh
```

The pure parts of the kernel modules are plain Rust files with their own tests, for example:

```sh
rustc --edition 2021 --test nomad/ebc-rs/wbf.rs -o /tmp/wbf-test && /tmp/wbf-test
```

The same works for `ebc-rs/ink.rs`, `ebc-rs/fast.rs`, `ebc-rs/hint.rs`, `input-rs/pip.rs`, `input-rs/pen.rs`,
`pmic-rs/gauge.rs`, `sleepd/sleepd.rs`, `strip-swipe/strip_swipe.rs` and `autorotate/autorotate.rs`.

## The older 6.19 path

The port started on hrdl's PineNote tree (6.19). `build.sh` can still be pointed at it
(`L=linux B=build P=nomad/patches O=out sh nomad/build.sh`), but that path is not kept up: the Rust modules
and the newer fixes are only in the 7.4 patch.
