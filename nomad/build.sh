#!/bin/sh
# Builds the Nomad test image: kernel + device tree + initramfs, packed the way Ratta's bootloader expects
# (Android boot image v2; the device tree goes in twice, as "second" and as the header's dtb).
# Result: $O/nomad-recovery.img, to be flashed to the "recovery" partition (not done by this script).
# What it needs and what you have to bring yourself: docs/building.md.
set -e
cd "$(dirname "$0")/.."                      # the repository's top folder
# Default: kernel 7.4. The 6.19 PineNote tree the port came from: L=linux B=build P=nomad/patches O=out sh nomad/build.sh
L=${L:-linux-7.4} B=${B:-build-7.4} P=${P:-nomad/patches-7.4} O=${O:-out-7.4}
K="make -s -C $L ARCH=arm64 LLVM=1 O=../$B"
die() { echo "build.sh: $*" >&2; exit 1; }
for t in git make clang rustc cargo bindgen curl cpio lz4 depmod mkbootimg; do command -v $t >/dev/null || die "$t is not installed (docs/building.md lists what is needed)"; done
# The kernel source is not in this repository. $L must be a git checkout of it, kept for this build alone:
# the next line throws away every change and every untracked file in it.
[ -d $L/.git ] || die "no kernel source in $L: git clone --depth 1 --branch v7.4 https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git $L"
# The Wi-Fi chip's firmware is Broadcom's and comes from your own tablet (fw/README.md says how); it is not in this repository.
# NO_FIRMWARE=1 builds without it, for an image that others can download: nomad/add-firmware.sh puts it in later.
if [ -z "$NO_FIRMWARE" ]; then
  for f in bin clm_blob txt; do [ -s fw/brcm/brcmfmac43456-sdio.$f ] || die "fw/brcm/brcmfmac43456-sdio.$f is missing: copy it from your own tablet, see fw/README.md"; done
  [ -s fw/brcm/BCM4345C5.hcd ] || die "fw/brcm/BCM4345C5.hcd (Bluetooth) is missing: copy it from your own tablet, see fw/README.md"
fi
# Everything from the network comes first: a file that is no longer there stops the build here, not after the kernel.
mkdir -p dl
[ -s dl/alpine-minirootfs.tar.gz ] || curl -fsS -o dl/alpine-minirootfs.tar.gz https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/aarch64/alpine-minirootfs-3.25.1-aarch64.tar.gz ||
  die "could not fetch Alpine's minirootfs for aarch64: put it at dl/alpine-minirootfs.tar.gz by hand"
# Wi-Fi has to work before the tablet can fetch packages by itself, so what it needs comes with the image, and OpenRC,
# which runs the system: as Alpine's package files, which install-system installs at the first start (apk checks their
# signatures then).
# shortcut: a fixed list with the dependencies written out and the versions pinned (Alpine removes old versions: on a
# 404, take the current ones from its APKINDEX). The installed system updates them like any other package.
mkdir -p dl/apk
APKS=
for p in main/openrc-0.64.3-r1 main/openrc-user-0.64.3-r1 main/busybox-ifupdown-1.38.0-r13 main/libcap2-2.78-r1 community/iwd-3.12-r0 community/iwd-openrc-3.12-r0 \
    main/dbus-1.16.6-r0 main/dbus-openrc-1.16.6-r0 main/dbus-libs-1.16.6-r0 main/libexpat-2.11.0-r0 main/readline-8.3.3-r1 \
    main/libncursesw-6.6_p20261114-r0 main/ncurses-terminfo-base-6.6_p20261114-r0 main/wireless-regdb-2025.10.07-r0; do
  f=dl/apk/${p#*/}.apk
  [ -s $f ] || curl -fsS -o $f https://dl-cdn.alpinelinux.org/alpine/v3.25/${p%%/*}/aarch64/${p#*/}.apk
  APKS="$APKS $f"
done
# musl's headers, for the C parts of our programs (see below). Pinned, and checked.
MUSL=dl/apk/musl-dev-1.2.6-r9.apk
[ -s $MUSL ] || curl -fsS -o $MUSL https://dl-cdn.alpinelinux.org/alpine/v3.25/main/aarch64/musl-dev-1.2.6-r9.apk
echo "27fa499db0309fe7e44be2e60491fcd70b4011b52c4ec3dc92714c7e043c511c  $MUSL" | sha256sum -c --quiet
APK=dl/apk.static   # Alpine's package program, which makes the packages of our own programs
[ -s $APK ] || curl -fsS -o $APK https://gitlab.alpinelinux.org/api/v4/projects/5/packages/generic/v3.0.15/x86_64/apk.static
echo "77d2ce97f739b54eb82162b34c66275df37add1c02c2c6a51c0a130d8f198c41  $APK" | sha256sum -c --quiet && chmod 755 $APK
DTS=$L/arch/arm64/boot/dts/rockchip
git -C $L reset -q && git -C $L checkout -q -- . && git -C $L clean -fdq && git -C $L apply "$PWD"/$P/*.patch   # tree = upstream + our patches, every build
cp nomad/rk3566-supernote-nomad.dts $DTS/
if ! cmp -s nomad/nomad.config $B/.nomad.config; then
  $K pinenote_defconfig
  $L/scripts/kconfig/merge_config.sh -m -O $B $B/.config nomad/nomad.config >/dev/null
  $K olddefconfig
  for o in $(grep -o '^CONFIG_[A-Za-z0-9_]*=[ym]' nomad/nomad.config); do grep -q "^$o" $B/.config || { echo "config lost: $o"; exit 1; }; done
  cp nomad/nomad.config $B/.nomad.config
fi
$K -j"$(nproc)" Image modules rockchip/rk3566-supernote-nomad.dtb
mkdir -p $O && rm -rf $O/rootfs && mkdir $O/rootfs
tar xzf dl/alpine-minirootfs.tar.gz -C $O/rootfs 2>/dev/null   # device nodes can't be made without root; devtmpfs provides them
cp nomad/initramfs/init nomad/initramfs/install-system $O/rootfs/
cp -r nomad/system $O/rootfs/   # what of the installed system's settings is ours
mkdir -p $O/rootfs/usr/local/bin && cp nomad/initramfs/desktop nomad/initramfs/screen-driver nomad/initramfs/wifi nomad/initramfs/bluetooth nomad/initramfs/restart nomad/initramfs/upgrade nomad/initramfs/ask-next-start nomad/initramfs/charging-light nomad/initramfs/sleep-test nomad/initramfs/resolvconf $O/rootfs/usr/local/bin/
mkdir -p $O/rootfs/apks && cp $APKS $O/rootfs/apks/
# The Wi-Fi chip's own firmware: Broadcom's files from the tablet's vendor partition, see fw/README.md; and that
# of its Bluetooth half.
mkdir -p $O/rootfs/lib/firmware/brcm
[ -n "$NO_FIRMWARE" ] || cp fw/brcm/brcmfmac43456-sdio.* fw/brcm/BCM4345C5.hcd $O/rootfs/lib/firmware/brcm/
for t in nomad/strip-swipe/strip_swipe nomad/autorotate/autorotate nomad/sleepd/sleepd tools/ebc-refresh tools/i2cxfer tools/evinject; do   # our small tools, no dependencies
  rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld -C strip=symbols -o $O/rootfs/usr/local/bin/$(basename $t | tr _ -) $t.rs
done
# For Android's side, not in the image: dev/cycle.sh puts it on the tablet to start the image once.
rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld -C strip=symbols -o $O/reboot-recovery tools/reboot-recovery.rs
# Two things our programs use are C: mimalloc (every program's allocator, in nomad/ui) and libdeflate (under
# oxipng, in notes). There is no gcc for the tablet here, but clang builds for any target once it has the C
# library's headers: Alpine's musl-dev, as the programs are linked against musl.
mkdir -p dl/musl-dev && tar xzf $MUSL -C dl/musl-dev usr/include 2>/dev/null
export CC_aarch64_unknown_linux_musl=clang AR_aarch64_unknown_linux_musl=llvm-ar
export CFLAGS_aarch64_unknown_linux_musl="--target=aarch64-linux-musl -nostdlibinc -isystem $PWD/dl/musl-dev/usr/include"
# Side by side: the last step of each program takes one core alone for a long time.
printf '%s\n' bootmenu home notes reader planner settings sncloud keyboard | xargs -P 0 -I @ sh -c 'cd nomad/@ && exec cargo build -q --release --target aarch64-unknown-linux-musl'
# Linux or Android, asked at power-on
cp nomad/bootmenu/target/aarch64-unknown-linux-musl/release/bootmenu $O/rootfs/usr/local/bin/
# The programs with a screen are packages, so that a tablet can have newer ones without a new image (dev/release.sh,
# docs/updating.md). The image has those of its own build with it, and local.d/nomad.start installs them where there
# are none or older ones. Their version is the time of the build: a later build is always the newer one.
# shortcut: a package does not say which image it needs. Give it a dependency once a program needs a driver's newer
# request and cannot do without.
APPS=$O/rootfs/usr/local/share/apps V=$(date -u +%Y.%m.%d.%H%M)
mkdir -p $APPS
pack() {   # pack DESCRIPTION PROGRAM...: makes the package nomad-(the first one's name)
  rm -rf $O/pack && mkdir -p $O/pack/usr/bin; about=$1 name=$2; shift
  for app; do
    cp nomad/$app/target/aarch64-unknown-linux-musl/release/$app $O/pack/usr/bin/
  done
  package $APPS
}
package() {   # package FOLDER [MORE]: makes nomad-$name of what lies in $O/pack, MORE being for mkpkg
  to=$1; shift
  # unshare: as root in name only, whose the files then are. deflate: Alpine's own apk reads no zstd here
  unshare -r $APK mkpkg --compression deflate:9 -F $O/pack -I name:nomad-$name -I version:$V -I "description:$about" -I arch:aarch64 \
    -I license:Apache-2.0 -I origin:nomad -I url:https://github.com/balcsida/supernote-nomad-linux "$@" -o $to/nomad-$name-$V.apk
}
pack "The Nomad's first screen, with the files" home
pack "Notebooks for the Nomad" notes
pack "Reader for PDF and EPUB on the Nomad" reader
pack "To-dos, calendar and digests for the Nomad" planner
# With Supernote Cloud sync, whose TLS library has C and assembly in it, which clang builds (sncloud/.cargo/config.toml).
pack "The Nomad's settings, and its sync with Supernote Cloud" settings sncloud
$APK mkndx -q --allow-untrusted -o $APPS/packages.adb $APPS/nomad-*.apk
# The browser is not in the image: it needs Firefox from Alpine's servers, and a tablet that starts without a network
# could then install none of ours. dev/release.sh publishes it with the others; Settings, System installs it.
rm -rf $O/extra $O/pack; mkdir -p $O/extra $O/pack/usr/bin $O/pack/usr/share/nomad-browser $O/pack/usr/lib/firefox-esr/browser/defaults/preferences $O/pack/usr/lib/mozilla/managed-storage
install -m 755 nomad/browser/browser nomad/keyboard/target/aarch64-unknown-linux-musl/release/keyboard $O/pack/usr/bin/
for f in nomad/browser/firefox/*; do
  case $f in */prefs.js) to=lib/firefox-esr/browser/defaults/preferences/nomad.js ;; */nomad.cfg) to=lib/firefox-esr/nomad.cfg ;;
    */ublock.json) to=lib/mozilla/managed-storage/uBlock0@raymondhill.net.json ;; *) to=share/nomad-browser/${f##*/} ;; esac
  install -m 644 $f $O/pack/usr/$to
done
# Alpine puts the ad blocker where its other Firefox looks.
mkdir -p $O/pack/usr/lib/firefox-esr/browser/extensions
ln -s ../../../firefox/browser/extensions/uBlock0@raymondhill.net.xpi $O/pack/usr/lib/firefox-esr/browser/extensions/
about="Firefox for the Nomad's screen" name=browser; package $O/extra -I "depends:firefox-esr ublock-origin"
# KOReader itself is too large for this image: nomad/koreader/pack.sh puts it on the cache partition. Its start
# script and what makes it fit the tablet are ours and come with the image.
cp nomad/koreader/koreader $O/rootfs/usr/local/bin/
mkdir -p $O/rootfs/usr/local/share/koreader && cp -r nomad/koreader/device $O/rootfs/usr/local/share/koreader/
$K modules_install INSTALL_MOD_PATH="$PWD/$O/rootfs" INSTALL_MOD_STRIP=1 DEPMOD=depmod >/dev/null
INPUT=cyttsp5                                # the kernel's C driver for the side strips
if grep -q '^CONFIG_RUST=y' $B/.config; then  # our own Rust drivers (screen; touch and pen), built against this kernel
  for d in nomad/ebc-rs nomad/input-rs nomad/pmic-rs nomad/pm-rs; do
    $K M="$PWD/$d" modules
    $K M="$PWD/$d" modules_install INSTALL_MOD_PATH="$PWD/$O/rootfs" INSTALL_MOD_STRIP=1 DEPMOD=depmod >/dev/null
  done
  INPUT="truetouch_rs wacom_pen_rs ebc_rs rk817_rs rockchip_pm_rs"
fi
# The panel's waveform is not in the image: init copies it from the tablet's own waveform partition at every start,
# and that .wbf is all our Rust screen driver needs. The C driver (rockchip_ebc, the fallback of "screen-driver c")
# needs it a second time, converted to its own format.
# shortcut: the converted file is made on the PC from your tablet's waveform (fw/README.md says how) and is left
# out when it is not there. Convert on the tablet instead once the root filesystem has Python and numpy, so one
# image fits every unit.
mkdir -p $O/rootfs/lib/firmware/rockchip
if [ -s fw/custom_wf.bin ]; then cp fw/custom_wf.bin $O/rootfs/lib/firmware/rockchip/; else echo "build.sh: no fw/custom_wf.bin: the C screen driver will not work in this image (the Rust one does not need it)"; fi
for m in gpio-rockchip fan53555 cpufreq-dt simple-mfd-i2c sy7636a-regulator sy7636a-hwmon panel-simple rockchip_ebc brcmfmac hci_uart uhid hidp $INPUT; do   # the ones init loads
  grep -q "/$m\.ko" $O/rootfs/lib/modules/*/modules.dep || { echo "module missing: $m"; exit 1; }
done
# lz4: the kernel unpacks this on one core at the bootloader's CPU speed, and everything else waits for it. Measured
# there on 2027-01-01, unpacking alone: lz4 0.37 s, gzip 1.46 s, zstd 1.01 to 1.57 s depending on its level. It packs
# worst of the three, so mind the size check below. -l: the format the kernel reads (nomad.config has what it needs).
(cd $O/rootfs && find . | cpio -o -H newc -R 0:0 2>/dev/null | lz4 -q -l -9 -c) > $O/initramfs.cpio.lz4
DTB=$B/arch/arm64/boot/dts/rockchip/rk3566-supernote-nomad.dtb
# Console as paper: palette entry 0 (background) white, 7 and 15 (text, bold text) black; the other colours stay.
PAPER="vt.default_red=255,170,0,170,0,170,0,0,85,255,85,255,85,255,85,0 vt.default_grn=255,0,170,85,0,0,170,0,85,85,255,255,85,85,255,0 vt.default_blu=255,0,0,0,170,170,170,0,85,85,85,85,255,255,255,0"
mkbootimg --header_version 2 --pagesize 2048 --os_version 11.0.0 --os_patch_level 2024-02 \
  --base 0x10000000 --kernel_offset 0x8000 --ramdisk_offset 0x1000000 --second_offset 0xf00000 \
  --tags_offset 0x100 --dtb_offset 0x1f00000 \
  --kernel $B/arch/arm64/boot/Image --ramdisk $O/initramfs.cpio.lz4 --second $DTB --dtb $DTB \
  --cmdline "console=ttyS2,1500000n8 earlycon=uart8250,mmio32,0xfe660000 clk_ignore_unused pd_ignore_unused panic=10 fbcon=font:TER16x32 $PAPER rdinit=/init" \
  -o $O/nomad-recovery.img
ls -la $O/nomad-recovery.img
# the bootloader may load only as many bytes as the stock recovery image had: stay below that
[ "$(stat -c %s $O/nomad-recovery.img)" -lt 65000000 ] || { echo "image too large"; exit 1; }
