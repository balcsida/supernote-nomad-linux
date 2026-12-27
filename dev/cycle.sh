# Flash out-7.4/nomad-recovery.img to recovery through Android and boot it once. Run from the repository's top
# folder, with the tablet in Android (rooted, adb allowed). docs/install-alongside.md has the whole procedure and
# what can go wrong.
#   sh dev/cycle.sh                              the only tablet on adb
#   ANDROID_SERIAL=<adb serial> sh dev/cycle.sh  one of several (adb devices lists them)
[ -n "$ANDROID_SERIAL" ] && export ANDROID_SERIAL; IMG=out-7.4/nomad-recovery.img; ONCE=out-7.4/reboot-recovery; [ -s $IMG ] && [ -s $ONCE ] || { echo "no $IMG or $ONCE: build them first (sh nomad/build.sh)"; exit 1; }
SIZE=$(stat -c %s $IMG); SUM=$(sha256sum $IMG | cut -d' ' -f1)
echo 'sync; umount /android 2>/dev/null || mount -o remount,ro /android 2>/dev/null; reboot -f' | timeout 10 nc -w 3 172.16.42.1 2323
timeout 180 adb wait-for-device || { adb kill-server; adb start-server; timeout 120 adb wait-for-device; }
for i in $(seq 60); do [ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ] && break; sleep 3; done; sleep 8
adb get-state >/dev/null 2>&1 || { adb kill-server >/dev/null 2>&1; adb start-server >/dev/null 2>&1; sleep 3; timeout 120 adb wait-for-device; }
# A new image has not shown yet that it can ask "Linux or Android": the bootloader must not be sent to it for good.
# So: the order to start recovery is wiped, the proof of the old image removed (the new one writes its own), and
# the menu's own choice set to Linux for this start.
adb shell "su -c '[ \"\$(dd if=/dev/block/by-name/misc bs=13 count=1 2>/dev/null)\" = boot-recovery ] && dd if=/dev/zero of=/dev/block/by-name/misc bs=2048 count=1 conv=fsync 2>/dev/null; mkdir -p /cache/mainline; rm -f /cache/mainline/boot-menu-image; echo linux > /cache/mainline/boot-choice; sync'"
adb push $IMG /data/local/tmp/nomad-recovery.img | tail -1
adb shell "su -c 'dd if=/data/local/tmp/nomad-recovery.img of=/dev/block/by-name/recovery bs=1M conv=fsync'" 2>&1 | tail -1
BACK=$(adb shell "su -c 'head -c $SIZE /dev/block/by-name/recovery | sha256sum'" | cut -c1-64); echo "image     $SUM $SIZE"; echo "read back $BACK"
MISC=$(adb shell "su -c 'head -c 64 /dev/block/by-name/misc'" | tr -d '\0' | wc -c); echo "misc offset 0, non-zero bytes: $MISC"
adb push $ONCE /data/local/tmp/ | tail -1; H=$(adb shell "su -c 'chmod 755 /data/local/tmp/reboot-recovery; sha256sum /data/local/tmp/reboot-recovery'" | cut -c1-64); echo "helper    $H"; adb shell rm -f /data/local/tmp/nomad-recovery.img
[ "$BACK" = "$SUM" ] && [ "$MISC" = 0 ] && [ "$H" = "$(sha256sum $ONCE | cut -c1-64)" ] || { echo "CHECK FAILED, not restarting"; exit 1; }
timeout 60 adb shell "su -c /data/local/tmp/reboot-recovery" 2>&1 | tail -1; sleep 20; sh dev/testnet.sh 90 2>&1 | tail -1
echo 'touch /tmp/stay; uname -r' | timeout 30 nc -w 10 172.16.42.1 2323
