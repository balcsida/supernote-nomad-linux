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
for t in git make clang rustc cargo bindgen curl cpio zstd depmod mkbootimg; do command -v $t >/dev/null || die "$t is not installed (docs/building.md lists what is needed)"; done
# The kernel source is not in this repository. $L must be a git checkout of it, kept for this build alone:
# the next line throws away every change and every untracked file in it.
[ -d $L/.git ] || die "no kernel source in $L: git clone --depth 1 --branch v7.4 https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git $L"
# The Wi-Fi chip's firmware is Broadcom's and comes from your own tablet (fw/README.md says how); it is not in this repository.
for f in bin clm_blob txt; do [ -s fw/brcm/brcmfmac43456-sdio.$f ] || die "fw/brcm/brcmfmac43456-sdio.$f is missing: copy it from your own tablet, see fw/README.md"; done
[ -s fw/brcm/BCM4345C5.hcd ] || die "fw/brcm/BCM4345C5.hcd (Bluetooth) is missing: copy it from your own tablet, see fw/README.md"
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
mkdir -p dl
[ -s dl/alpine-minirootfs.tar.gz ] || curl -fsS -o dl/alpine-minirootfs.tar.gz https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/aarch64/alpine-minirootfs-3.25.1-aarch64.tar.gz ||
  die "could not fetch Alpine's minirootfs for aarch64: put it at dl/alpine-minirootfs.tar.gz by hand"
tar xzf dl/alpine-minirootfs.tar.gz -C $O/rootfs 2>/dev/null   # device nodes can't be made without root; devtmpfs provides them
cp nomad/initramfs/init $O/rootfs/init
mkdir -p $O/rootfs/usr/local/bin && cp nomad/initramfs/desktop nomad/initramfs/screen-driver nomad/initramfs/wifi nomad/initramfs/bluetooth nomad/initramfs/restart nomad/initramfs/ask-next-start nomad/initramfs/sleep-test $O/rootfs/usr/local/bin/
cp nomad/initramfs/resolvconf $O/rootfs/sbin/
# Wi-Fi has to work before the tablet can fetch packages by itself, so what it needs comes with the image:
# iwd and what it depends on, and the table of each country's radio rules, unpacked from Alpine's package files.
# shortcut: a fixed list with the dependencies written out and the versions pinned (Alpine removes old versions:
# on a 404, take the current ones from its APKINDEX), and no entry in apk's database, so apk will not update
# them. Let apk itself do it once the build can run it (qemu-user, or an Alpine container).
mkdir -p dl/apk
for p in community/iwd-3.12-r0 main/dbus-1.16.6-r0 main/dbus-libs-1.16.6-r0 main/libexpat-2.11.0-r0 main/readline-8.3.3-r1 \
    main/libncursesw-6.6_p20261114-r0 main/ncurses-terminfo-base-6.6_p20261114-r0 main/wireless-regdb-2025.10.07-r0; do
  f=dl/apk/${p#*/}.apk
  [ -s $f ] || curl -fsS -o $f https://dl-cdn.alpinelinux.org/alpine/v3.25/${p%%/*}/aarch64/${p#*/}.apk
  tar xzf $f -C $O/rootfs --exclude='.SIGN.*' --exclude='.PKGINFO' --exclude='.pre-*' --exclude='.post-*' --exclude='.trigger' 2>/dev/null
done
# what dbus's install script would have done
echo 'messagebus:x:101:101:messagebus:/dev/null:/sbin/nologin' >> $O/rootfs/etc/passwd; echo 'messagebus:x:101:messagebus' >> $O/rootfs/etc/group
# Bluetooth, for keyboards: of BlueZ the daemon, its command line tool and its rules for D-Bus. The libraries it needs
# besides those above lie in a folder of their own, where only it looks (LD_LIBRARY_PATH, in initramfs/bluetooth): the
# desktop's image has its own of the same names, which would be hidden by ours. Not its file for being started by
# D-Bus: `bluetooth` starts it. Pinned as above, and checked.
rm -rf dl/bluez && mkdir -p dl/bluez $O/rootfs/usr/lib/bluetooth
while read -r sum p; do
  f=dl/apk/$p.apk
  [ -s $f ] || curl -fsS -o $f https://dl-cdn.alpinelinux.org/alpine/v3.25/main/aarch64/$p.apk
  echo "$sum  $f" | sha256sum -c --quiet
  tar xzf $f -C dl/bluez 2>/dev/null
done <<'APK'
e3566cce7da4ffe5e67208fa1295b36294e1e05d8f815d0e4f3594e1101be2c5 bluez-5.88-r0
d3ec88221047146884832095b62cce14815842b9b3ceb302626a182b6a2ac2e3 glib-2.90.2-r0
2494e90c936d5902c33e938841f7211c6fcf2f1557e81e5aab633ae4cea7ebb9 libintl-1.0-r0
7d05ae7554ef131759c854469af8229ee9ba23ce0cd6f382f1b91a1ec1781430 pcre2-10.49-r0
db268daadcd30475e68d51360d1a77be58148eecbcf40fd698cbc2eac385061c eudev-libs-3.2.15-r1
APK
cp dl/bluez/usr/lib/bluetooth/bluetoothd $O/rootfs/usr/lib/bluetooth/
cp dl/bluez/usr/bin/bluetoothctl $O/rootfs/usr/bin/
cp dl/bluez/usr/share/dbus-1/system.d/bluetooth.conf $O/rootfs/usr/share/dbus-1/system.d/
for l in libglib-2.0.so.0 libintl.so.8 libpcre2-8.so.0 libudev.so.1; do   # the file under the name that is asked for
  cp -L "$(find dl/bluez -name $l | head -1)" $O/rootfs/usr/lib/bluetooth/$l
done
# The Wi-Fi chip's own firmware: Broadcom's files from the tablet's vendor partition, see fw/README.md; and that
# of its Bluetooth half.
mkdir -p $O/rootfs/lib/firmware/brcm && cp fw/brcm/brcmfmac43456-sdio.* fw/brcm/BCM4345C5.hcd $O/rootfs/lib/firmware/brcm/
for t in nomad/strip-swipe/strip_swipe nomad/autorotate/autorotate nomad/sleepd/sleepd tools/ebc-refresh tools/i2cxfer tools/evinject; do   # our small tools, no dependencies
  rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld -C strip=symbols -o $O/rootfs/usr/local/bin/$(basename $t | tr _ -) $t.rs
done
# For Android's side, not in the image: dev/cycle.sh puts it on the tablet to start the image once.
rustc --edition 2021 -O --target aarch64-unknown-linux-musl -C linker=rust-lld -C strip=symbols -o $O/reboot-recovery tools/reboot-recovery.rs
# Two things our programs use are C: mimalloc (every program's allocator, in nomad/ui) and libdeflate (under
# oxipng, in notes). There is no gcc for the tablet here, but clang builds for any target once it has the C
# library's headers: Alpine's musl-dev, as the programs are linked against musl. Pinned, and checked.
f=dl/apk/musl-dev-1.2.6-r7.apk
[ -s $f ] || curl -fsS -o $f https://dl-cdn.alpinelinux.org/alpine/v3.25/main/aarch64/musl-dev-1.2.6-r7.apk
echo "65ae46cabebe8c72e99a81ffcdff53529b4850877dc362e4571f4879e9693cd7  $f" | sha256sum -c --quiet
mkdir -p dl/musl-dev && tar xzf $f -C dl/musl-dev usr/include 2>/dev/null
export CC_aarch64_unknown_linux_musl=clang AR_aarch64_unknown_linux_musl=llvm-ar
# The tablet's processor is four Cortex-A55: the programs and the C in them are built for that one.
export CFLAGS_aarch64_unknown_linux_musl="--target=aarch64-linux-musl -mcpu=cortex-a55 -nostdlibinc -isystem $PWD/dl/musl-dev/usr/include"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-C target-cpu=cortex-a55"
(cd nomad/notes && cargo build -q --release --target aarch64-unknown-linux-musl)   # the notebook app
cp nomad/notes/target/aarch64-unknown-linux-musl/release/notes $O/rootfs/usr/local/bin/
# Supernote Cloud sync. Its TLS library has C and assembly in it, which clang builds (sncloud/.cargo/config.toml).
(cd nomad/sncloud && cargo build -q --release --target aarch64-unknown-linux-musl)
cp nomad/sncloud/target/aarch64-unknown-linux-musl/release/sncloud $O/rootfs/usr/local/bin/
(cd nomad/settings && cargo build -q --release --target aarch64-unknown-linux-musl)   # the settings app
(cd nomad/bootmenu && cargo build -q --release --target aarch64-unknown-linux-musl)   # Linux or Android, asked at power-on
cp nomad/bootmenu/target/aarch64-unknown-linux-musl/release/bootmenu $O/rootfs/usr/local/bin/
cp nomad/settings/target/aarch64-unknown-linux-musl/release/settings $O/rootfs/usr/local/bin/
for app in home reader planner; do   # the first screen with the files; the reader for PDF and EPUB; to-dos, calendar, digests
  (cd nomad/$app && cargo build -q --release --target aarch64-unknown-linux-musl)
  cp nomad/$app/target/aarch64-unknown-linux-musl/release/$app $O/rootfs/usr/local/bin/
done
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
# zstd: the kernel unpacks this at the bootloader's CPU speed, and zstd unpacks faster than gzip and packs smaller.
# Level 19 is the highest whose window the kernel's unpacker takes (nomad.config has what it needs).
(cd $O/rootfs && find . | cpio -o -H newc -R 0:0 2>/dev/null | zstd -19 -T0) > $O/initramfs.cpio.zst
DTB=$B/arch/arm64/boot/dts/rockchip/rk3566-supernote-nomad.dtb
# Console as paper: palette entry 0 (background) white, 7 and 15 (text, bold text) black; the other colours stay.
PAPER="vt.default_red=255,170,0,170,0,170,0,0,85,255,85,255,85,255,85,0 vt.default_grn=255,0,170,85,0,0,170,0,85,85,255,255,85,85,255,0 vt.default_blu=255,0,0,0,170,170,170,0,85,85,85,85,255,255,255,0"
mkbootimg --header_version 2 --pagesize 2048 --os_version 11.0.0 --os_patch_level 2024-02 \
  --base 0x10000000 --kernel_offset 0x8000 --ramdisk_offset 0x1000000 --second_offset 0xf00000 \
  --tags_offset 0x100 --dtb_offset 0x1f00000 \
  --kernel $B/arch/arm64/boot/Image --ramdisk $O/initramfs.cpio.zst --second $DTB --dtb $DTB \
  --cmdline "console=ttyS2,1500000n8 earlycon=uart8250,mmio32,0xfe660000 clk_ignore_unused pd_ignore_unused panic=10 fbcon=font:TER16x32 $PAPER rdinit=/init" \
  -o $O/nomad-recovery.img
ls -la $O/nomad-recovery.img
# the bootloader may load only as many bytes as the stock recovery image had: stay below that
[ "$(stat -c %s $O/nomad-recovery.img)" -lt 65000000 ] || { echo "image too large"; exit 1; }
