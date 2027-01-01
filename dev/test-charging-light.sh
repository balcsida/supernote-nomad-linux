#!/bin/sh
# Checks on the PC what initramfs/charging-light tells the kernel, on plain files in place of the kernel's:
#   sh dev/test-charging-light.sh
N=$(cd "$(dirname "$0")/../nomad/initramfs" && pwd); T=$(mktemp -d); trap 'rm -r "$T"' EXIT
L=$T/leds/green:charging; mkdir -p $L $T/power_supply/rk817-battery $T/power_supply/rk817-charger
sed "s#/sys/class/#$T/#" $N/charging-light > $T/light.sh
grep -n /sys/ $T/light.sh && { echo 'paths left'; exit 1; }
bad=0; want() { [ "$2" = "$3" ] && echo "ok   $1" || { echo "FAIL $1: $2, not $3"; bad=1; }; }
run() { echo "$1" > $T/power_supply/rk817-battery/status; echo $2 > $T/power_supply/rk817-charger/online; sh $T/light.sh; }
echo 4000 > $L/max_brightness; echo '[none] pattern' > $L/trigger
run Charging 1
want "charging: breathes" "$(cat $L/trigger)" pattern
want "both lights, a quarter" "$(cat $L/multi_intensity)" "1000 1000"
want "one breath is 5 s, dark at both ends, full once" "$(tr ' ' '\n' < $L/hr_pattern | awk 'NF { n++; if (n % 2) { if (n == 1) first = $1; last = $1; if ($1 > top) top = $1 } else ms += $1 } END { print n / 2, ms, (first < 5), (last < 20), (top > 3990 && top <= 4000) }')" "400 5000 1 1 1"
want "fits the kernel's page" "$(($(wc -c < $L/hr_pattern) < 4096))" 1
echo 'none [pattern]' > $L/trigger; echo untouched > $L/hr_pattern
run Charging 1; want "a new percent leaves the breath alone" "$(cat $L/hr_pattern)" untouched
for s in Full "Not charging" Discharging; do
  run "$s" 1; want "$s with a cable: one light, steady" "$(cat $L/trigger $L/multi_intensity $L/brightness | tr '\n' ,)" "none,0 1000,4000,"
done
run Discharging 0; want "no cable: dark" "$(cat $L/trigger $L/brightness | tr '\n' ,)" "none,0,"
exit $bad
