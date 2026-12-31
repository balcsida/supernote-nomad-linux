#!/bin/sh
# Deep sleep tried in steps, the mildest first, on the tablet:   sh deep-ladder.sh
# Each step is written down and stored before it is tried: after a tablet that did not wake, the last "####" line
# of the log names the step. The numbers are Rockchip's (dt-bindings/suspend/rockchip-rk3568.h).
#
# What reading Rockchip's public kernel and the open firmware (TF-A, rk3568) left of the first hang: the firmware
# prints to uart2 whose clock Linux has stopped. So that clock stays on at first (console_suspend=N) and nothing
# is printed (debug=0, the module's default). Wake 0x4000 is the firmware's own timeout (10 to 20 s in TF-A's):
# a way out if the pins do not wake.
#
# 2026-12-26: the first step already hung (no alarm, timeout or power key woke it), so the serial clock was not the
# cause. Now each step of waking up leaves a mark in the power chip's clock (nomad/pm-rs/trace.rs), which a long
# press does not clear. After a tablet that did not wake, in Android or Linux:   grep alrm /proc/driver/rtc
#   the alarm of the test (today): the firmware never came back; 2016-01-01: it did, before Linux' first devices;
#   2016-01-02: the first devices are awake; 2016-01-03: all of them; 2016-01-04: everything.
# 2026-12-26, 21:45: the firmware never came back. Found then: the power chip is told to switch core logic and the power
# controller's own supplies off in a sleep, unless the kernel says otherwise, which only Android's did. The driver now
# does (rails=), so the steps are Android's own mode, first with every supply kept, then with Android's list.
# 2026-12-29: that works since 26 December. The steps are now the stock system's sleep once, then the firmware's deepest
# one ("ultra"), in which the power controller goes off too.
# A module that is not in the image yet: put it on the tablet as /tmp/rockchip_pm_rs.ko.
# It needs someone at the power key.
LOG=/cache/mainline/sleep-test.log
[ "$1" = inside ] || { setsid sh "$0" inside > /tmp/deep-ladder.log 2>&1 < /dev/null & echo "started; the log is $LOG"; exit 0; }
C=/sys/module/printk/parameters/console_suspend
load() { if [ -e /tmp/rockchip_pm_rs.ko ]; then insmod /tmp/rockchip_pm_rs.ko "$@"; else modprobe rockchip_pm_rs "$@"; fi; }
AWAKE=$([ -e /tmp/awake ] && echo was); touch /tmp/awake
end() {
  echo s2idle > /sys/power/mem_sleep; echo Y > $C; modprobe -r rockchip_pm_rs; [ -n "$AWAKE" ] || rm -f /tmp/awake
  echo "#### ladder: $*" >> $LOG; sync; exit
}
# Up to the firmware and back without it: do the marks work?
modprobe -r rockchip_pm_rs 2> /dev/null; load trace=1 || end "the module does not load"
echo deep > /sys/power/mem_sleep; echo "#### $(date +%T) rehearsal without the firmware" >> $LOG; sync
SLEEP_TEST=inside sleep-test core mem 0
dmesg | tail -40 | grep -q 'awake again, mark set: true' || end "no mark was set: nothing tried"
while read -r mode wake console ultra what; do
  modprobe -r rockchip_pm_rs 2> /dev/null
  load sleep_mode=$mode wakeup=$wake ultra=$ultra trace=1 || end "the firmware refused $mode $wake"
  echo $console > $C; echo deep > /sys/power/mem_sleep
  echo "#### $(date +%T) mode $mode, wake $wake, console_suspend $console, ultra $ultra: $what" >> $LOG; sync
  N=$(cat /sys/power/suspend_stats/success)
  SLEEP_TEST=inside sleep-test none mem 25
  [ "$(cat /sys/power/suspend_stats/success)" -gt "$N" ] || end "no sleep in this step, stopped"
  sleep 5
done <<'STEPS'
0x4e6 0x10 Y 0 the stock system's sleep, as in daily use
0x4e6 0x10 N 1 ultra, with the serial port's clock left on
0x4e6 0x10 Y 1 ultra, as in daily use
STEPS
end "all steps woke"
