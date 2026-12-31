#!/bin/sh
# Measures on the tablet what the ordinary deep sleep and "ultra" take from the battery. Start it, pull the USB
# cable, and plug it in again after about 13 minutes; the result is in /cache/mainline/sleep-cost.txt.
#
# Each kind sleeps 20 s and then 320 s. The difference of the two is 300 s of sleep alone: what falling asleep and
# waking take is in both. The power chip's counter (0x74 to 0x77, 172/3600 uAh a step) climbs a little with no
# current at all; that is measured first, with the cable in and the battery idle, and taken off.
# shortcut: assumes that error is the same asleep as awake; the difference between the two kinds does not need it.
OUT=/cache/mainline/sleep-cost.txt
if [ "$1" != inside ]; then setsid sh "$0" inside > /tmp/sleep-cost.log 2>&1 < /dev/null & echo "started: pull the cable"; exit; fi
q() { echo $((0x$(i2cxfer /dev/i2c-0 20 "74" 4 | tr -d '-'))); }
now() { cut -d. -f1 /sys/class/rtc/rtc0/since_epoch; }
touch /tmp/awake
A=$(q); sleep 40; B=$(q); ZERO=$(((B - A) * 172 / 40)); echo "$(date) counter with an idle battery: $ZERO uA" > $OUT
for i in $(seq 1800); do [ "$(cat /sys/class/power_supply/rk817-charger/online)" = 0 ] && break; sleep 1; done
[ $i -lt 1800 ] || { echo "the cable was not pulled" >> $OUT; rm -f /tmp/awake; exit 1; }
sleep 5
for ultra in 0 1; do
  rmmod rockchip_pm_rs; modprobe rockchip_pm_rs ultra=$ultra && echo deep > /sys/power/mem_sleep || { echo "module refused ultra=$ultra" >> $OUT; continue; }
  for secs in 20 320; do
    N=$(cat /sys/power/suspend_stats/success); T=$(now); A=$(q)
    SLEEP_TEST=inside sleep-test none mem $secs
    B=$(q); T=$(($(now) - T))
    echo "ultra $ultra: $T s, counter $((B - A)), slept $(($(cat /sys/power/suspend_stats/success) - N))" >> $OUT; sync
    [ $secs = 20 ] && { C=$((B - A)); S=$T; }
    sleep 8
  done
  # steps * 172/3600 uAh over seconds, as uA: steps * 172 / s
  echo "ultra $ultra: $((ZERO - (B - A - C) * 172 / (T - S))) uA asleep" >> $OUT; sync
done
rm -f /tmp/awake; rmmod rockchip_pm_rs; modprobe rockchip_pm_rs $([ -e /cache/mainline/ultra-sleep ] && echo ultra=1); echo deep > /sys/power/mem_sleep; echo done >> $OUT; sync
