#!/bin/sh
# On the tablet, for a night asleep: keeps the kernel log and the battery's figures on the disk, up to the last
# second awake. In the night to 2026-12-31 Linux restarted and nothing told why.
#   night-kernel.txt    everything the kernel says (network addresses too: do not publish it)
#   night-battery.txt   a line at once after every wake-up, and every 20 s awake
# Nothing of this runs asleep. It ends with a restart; the files of the run before are kept as *.1.
L=/cache/mainline B=/sys/class/power_supply/rk817-battery S=/sys/power/suspend_stats
if [ "$1" != inside ]; then
  for f in kernel battery; do [ -e $L/night-$f.txt ] && mv $L/night-$f.txt $L/night-$f.txt.1; done
  setsid sh "$0" inside > /dev/null 2>&1 < /dev/null & echo "recording"; exit
fi
echo "# time online percent charge_uAh voltage_uV counter sleeps failed" > $L/night-battery.txt
cat /dev/kmsg >> $L/night-kernel.txt &
n=0 size=0 slept=
while :; do
  now=$(cat $S/success)
  if [ "$now" != "$slept" ] || [ $((n % 20)) = 0 ]; then
    slept=$now
    echo "$(cat /sys/class/rtc/rtc0/since_epoch) $(cat /sys/class/power_supply/rk817-charger/online) $(cat $B/capacity) $(cat $B/charge_now) $(cat $B/voltage_avg) $((0x$(i2cxfer /dev/i2c-0 20 "74" 4 | tr -d -))) $now $(cat $S/fail)" >> $L/night-battery.txt
    size=
  fi
  s=$(stat -c %s $L/night-kernel.txt); [ "$s" = "$size" ] || { sync; size=$s; }
  n=$((n + 1)); sleep 1
done
