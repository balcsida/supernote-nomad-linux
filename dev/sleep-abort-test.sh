#!/bin/sh
# On the tablet: calls a deep sleep off while its devices are going to sleep, as a second press of the power key does.
# On 2026-12-31 that crashed the Wi-Fi driver (nomad/patches-7.4/brcmfmac-aborted-suspend.patch).
# The clock's alarm does the calling off; it only knows whole seconds, so the sleep is started this long before one.
# Result in /cache/mainline/sleep-abort.txt, written before every try: a crash leaves the last line without "awake".
OUT=/cache/mainline/sleep-abort.txt A=/sys/class/rtc/rtc0
if [ "$1" != inside ]; then setsid sh "$0" inside "$*" > /dev/null 2>&1 < /dev/null & exit; fi
touch /tmp/awake
echo "== $(uname -v)" > $OUT
for wait in ${2:-1.0 1.1 1.2 1.0 1.1 1.2}; do
  printf 'sleep %s s after the tick: ' $wait >> $OUT; sync; sleep 1
  dmesg -c > /dev/null
  T=$(cat $A/since_epoch); while [ "$(cat $A/since_epoch)" = $T ]; do usleep 5000; done
  echo 0 > $A/wakealarm; echo $((T + 3)) > $A/wakealarm
  # As sleepd does: only with the count of wake-ups handed in does an alarm on the way to sleep call it off. Without
  # it the alarm is spent, and the tablet sleeps until somebody presses the power key.
  sleep $wait; cat /sys/power/wakeup_count > /sys/power/wakeup_count; echo mem > /sys/power/state 2> /dev/null; sleep 5
  echo "called off $(dmesg | grep -c 'early wake event'), driver started $(dmesg | grep -c brcmf_fw_alloc_request), slept $(dmesg | grep -c 'Disabling non-boot'), Wi-Fi state $(cat /sys/class/net/wlan0/operstate 2>&1), awake" >> $OUT; sync
done
echo done >> $OUT; sync; rm -f /tmp/awake
