#!/system/bin/sh
# Supernote Nomad boot menu, Android's half. Lives in /data/adb/service.d/ (Magisk runs it as root at every start).
#
# The bootloader starts the recovery partition instead of Android for as long as the first block of the misc
# partition says "boot-recovery". The Linux system in the recovery partition wipes that the moment it runs and then
# asks "Linux or Android". So this writes it again at every start of Android, and the question comes at every power-on.
#
# It writes only when all of this holds:
# - the switch file /cache/mainline/boot-menu-on is there (delete it to have Android start directly again);
# - the recovery partition holds exactly the image that last showed the question (its checksum is kept by that
#   image in /cache/mainline/boot-menu-image): never an image that has not proven it can ask, never stock recovery;
# - the block is empty: somebody else's order (a factory reset, an update) is left alone.
# To undo by hand: delete this file and the switch file; if the tablet is off, the next start still asks once.
# First, for the storage the two systems share: what the Linux side made there (it runs as root and knows nothing
# of Android's labels) gets the owner and the label of the folder it lies in. Without them Android's apps are
# refused the file. A folder comes before what is in it, so each takes after an already corrected one.
find /data/media/0 -user 0 2>/dev/null | while IFS= read -r made; do
  in=$(dirname "$made")
  chown "$(stat -c %u:%g "$in")" "$made"; chcon "$(ls -dZ "$in" | cut -d' ' -f1)" "$made"
done
L=/cache/mainline
MISC=/dev/block/by-name/misc
RECOVERY=/dev/block/by-name/recovery
until [ "$(getprop sys.boot_completed)" = 1 ]; do sleep 2; done
[ -e $L/boot-menu-on ] && [ -s $L/boot-menu-image ] || exit 0
[ "$(sha256sum < $RECOVERY | cut -c1-64)" = "$(cut -c1-64 $L/boot-menu-image)" ] || exit 0
[ "$(dd if=$MISC bs=2048 count=1 2>/dev/null | tr -d '\000' | wc -c)" = 0 ] || exit 0
{ printf 'boot-recovery'; dd if=/dev/zero bs=1 count=51 2>/dev/null; printf 'recovery\n'; } | dd of=$MISC conv=notrunc,fsync 2>/dev/null
log -t nomad-boot-menu "the next start asks: Linux or Android"
