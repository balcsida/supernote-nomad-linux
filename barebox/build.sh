#!/bin/sh
# Builds barebox for a trial on the Nomad, packed like our own image (Android boot image v2), so that Ratta's boot
# loader starts it from the recovery partition as if it were a kernel. barebox then starts the real image, which
# barebox/try keeps 64 MiB into the same partition. What this is for and how to try it: docs/barebox.md.
#   sh barebox/build.sh                 after nomad/build.sh; reads $O/nomad-recovery.img
#   IMAGE=some.img sh barebox/build.sh  another image; only its header and its device tree are read
# Result: $O/nomad-barebox.img. It fits the image it was built for and no other: the places of that image's
# kernel and initramfs are written into it, and barebox/try refuses it for any other image.
set -e
cd "$(dirname "$0")/.."                      # the repository's top folder
O=${O:-out-7.4} IMAGE=${IMAGE:-$O/nomad-recovery.img} S=dl/barebox B=build-barebox
V=v2026.12.0 COMMIT=9a4f83fbbdde09ffae7c207c431ffa048a25761e
COPY=$((64 << 20))                           # where barebox/try keeps the image, counted from the partition's start
die() { echo "barebox/build.sh: $*" >&2; exit 1; }
[ "$(uname -m)" = aarch64 ] || export CROSS_COMPILE="${CROSS_COMPILE-aarch64-linux-gnu-}"
for t in git make "${CROSS_COMPILE}gcc" bison flex lz4 cpio gzip od mkbootimg; do command -v "$t" >/dev/null || die "$t is not installed"; done
[ -s "$IMAGE" ] || die "no $IMAGE: build the image first (sh nomad/build.sh)"
mkdir -p dl "$O"
[ -d $S/.git ] || git -c advice.detachedHead=false clone -q --depth 1 --branch $V https://github.com/barebox/barebox.git $S
[ "$(git -C $S rev-parse HEAD)" = $COMMIT ] || die "$S is not barebox $V"
# Our changes to barebox itself. Each patch says what it is for; docs/barebox.md has the story.
git -C $S reset -q --hard && git -C $S clean -qfd && git -C $S apply "$PWD"/barebox/*.patch

# The image this barebox is to start: its header says where the pieces lie, and its device tree is the one
# Ratta's boot loader will hand to barebox.
word() { od -A n -t u4 -j "$1" -N 4 "$IMAGE" | tr -d ' '; }   # one 32-bit field of the header
text() { tail -c +$(($1 + 1)) "$IMAGE" | head -c "$2" | tr -d '\000'; }
[ "$(head -c 8 "$IMAGE")" = 'ANDROID!' ] && [ "$(word 40)" = 2 ] && [ "$(word 1632)" = 0 ] || die "$IMAGE is not an Android boot image of version 2 without a recovery overlay"
KSIZE=$(word 8) RSIZE=$(word 16) SSIZE=$(word 24) PAGE=$(word 36) DSIZE=$(word 1648) OS=$(word 44)
pages() { echo $(((($1 + PAGE - 1) / PAGE) * PAGE)); }
KOFF=$PAGE; ROFF=$((KOFF + $(pages $KSIZE))); DOFF=$((ROFF + $(pages $RSIZE) + $(pages $SSIZE)))
[ $((DOFF + $(pages $DSIZE))) -le $((63 << 20)) ] || die "$IMAGE is too large to be kept behind barebox"
rm -rf $B/env $B/pack && mkdir -p $B/pack && cp -r barebox/env $B/env
tail -c +$((DOFF + 1)) "$IMAGE" | head -c "$DSIZE" > $B/pack/dtb
[ "$(od -A n -t x1 -N 4 $B/pack/dtb | tr -d ' ')" = d00dfeed ] || die "no device tree where the header of $IMAGE says"
# barebox loads kernel and initramfs straight from where they lie in the kept image. Its word is left first: a
# boot script whose last command fails is not started, and a failed write of the word must not cost the start.
# The slices are named from the highest down: barebox $V compares a new slice's place in the partition with the
# older ones' places on the whole device, and refuses it when those happen to meet. Downwards they never do.
cat > $B/env/boot/nomad <<END
#!/bin/sh
# Made by barebox/build.sh for one image: its kernel and initramfs, as they lie in the recovery partition.
crumb 16 n
memcpy -s /env/data/mark-kernel -d /dev/mmc0.recovery.mark 0 0 64
if addpart /dev/mmc0.recovery "$RSIZE@$((COPY + ROFF))(initrd),$KSIZE@$((COPY + KOFF))(kernel)"; then crumb 17 S; else crumb 17 s; fi
global.bootm.image=/dev/mmc0.recovery.kernel
global.bootm.initrd=/dev/mmc0.recovery.initrd
END
# Nobody can see barebox's console on this tablet, so it leaves word in the partition too: one line of 64 bytes.
mkdir -p $B/env/data
head -c 2048 /dev/zero                                                  > $B/env/data/no-order   # for misc, see env/init/nomad-mark
printf '%-63s\n' "barebox $V: started"                                  > $B/env/data/mark-started
printf '%-63s\n' "barebox $V: starting the kernel"                      > $B/env/data/mark-kernel
printf '%-63s\n' "barebox $V: could not start the kernel, restarting"   > $B/env/data/mark-gave-up

M="make -s -C $S ARCH=arm64 O=$PWD/$B"
$M rockchip_v8_defconfig
{ cat barebox/barebox.config; echo "CONFIG_DEFAULT_ENVIRONMENT_PATH=\"$PWD/$B/env\""; } > $B/nomad.config
$S/scripts/kconfig/merge_config.sh -m -O $B $B/.config $B/nomad.config >/dev/null
$M olddefconfig
for o in $(grep -o '^CONFIG_[A-Za-z0-9_]*=y' barebox/barebox.config); do grep -q "^$o" $B/.config || die "config lost: $o"; done
$M -j"$(nproc)"
[ -s $B/images/barebox-dt-2nd.img ] || die "the build left no images/barebox-dt-2nd.img"

# Packed with the addresses, the command line and the device tree of the image itself, so that Ratta's boot loader
# treats both alike. The name field says which image this barebox fits.
: | cpio -o -H newc 2>/dev/null | gzip -9 > $B/pack/ramdisk
mkbootimg --header_version 2 --pagesize "$PAGE" --base 0 \
  --os_version "$((OS >> 25)).$((OS >> 18 & 127)).$((OS >> 11 & 127))" --os_patch_level "$((2000 + (OS >> 4 & 127)))-$(printf %02d $((OS & 15)))" \
  --kernel_offset "$(word 12)" --ramdisk_offset "$(word 20)" --second_offset "$(word 28)" --tags_offset "$(word 32)" --dtb_offset "$(word 1652)" \
  --kernel $B/images/barebox-dt-2nd.img --ramdisk $B/pack/ramdisk --second $B/pack/dtb --dtb $B/pack/dtb \
  --board "$(printf '%x.%x' "$KSIZE" "$RSIZE")" --cmdline "$(text 64 512)$(text 608 1024)" \
  -o "$O/nomad-barebox.img"
ls -la "$O/nomad-barebox.img"
