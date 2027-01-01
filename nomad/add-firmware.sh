#!/bin/sh
# Puts the Wi-Fi and Bluetooth firmware of your own tablet (fw/brcm/, see fw/README.md) into an image that was built
# without it (NO_FIRMWARE=1 sh nomad/build.sh, which is what GitHub does).
#   sh nomad/add-firmware.sh IMAGE RESULT
set -e
[ $# = 2 ] || { echo "usage: add-firmware.sh IMAGE RESULT" >&2; exit 2; }
FW=$(dirname "$0")/../fw/brcm
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
mkdir -p "$T/root/lib/firmware/brcm"
for f in brcmfmac43456-sdio.bin brcmfmac43456-sdio.clm_blob brcmfmac43456-sdio.txt BCM4345C5.hcd; do
  [ -s "$FW/$f" ] || { echo "add-firmware.sh: fw/brcm/$f is missing: copy it from your own tablet, see fw/README.md" >&2; exit 1; }
  cp "$FW/$f" "$T/root/lib/firmware/brcm/"
done
if [ -s "$FW/../custom_wf.bin" ]; then mkdir "$T/root/lib/firmware/rockchip"; cp "$FW/../custom_wf.bin" "$T/root/lib/firmware/rockchip/"; fi   # as in build.sh
chmod -R u=rwX,go=rX "$T/root"
unpack_bootimg --boot_img "$1" --out "$T/parts" --format mkbootimg > "$T/args"
# The kernel unpacks one archive after the other, so the firmware is an archive of its own behind the first.
{ lz4 -q -dc "$T/parts/ramdisk"; (cd "$T/root" && find lib | cpio -o -H newc -R 0:0 2>/dev/null); } > "$T/both"
lz4 -q -f -l -9 "$T/both" "$T/parts/ramdisk"
eval "mkbootimg $(cat "$T/args") -o \"\$2\""
ls -l "$2"
# As in build.sh: what the boot loader may load at most.
[ "$(wc -c < "$2")" -lt 65000000 ] || { echo "image too large" >&2; exit 1; }
