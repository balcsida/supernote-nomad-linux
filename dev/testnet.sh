#!/bin/sh
# PC side: wait for the test system's USB network (cdc_ncm) and give it 172.16.42.2. Shell is then: nc 172.16.42.1 2323
for i in $(seq ${1:-60}); do
	IF=$(for n in /sys/class/net/*; do readlink "$n/device/driver" 2>/dev/null | grep -q cdc_ncm && basename "$n"; done | head -1)
	[ -n "$IF" ] && break; sleep 1
done
sleep 2; IF=$(for n in /sys/class/net/*; do readlink "$n/device/driver" 2>/dev/null | grep -q cdc_ncm && basename "$n"; done | head -1)   # udev renames usb0 just after it appears
[ -n "$IF" ] || { echo "no test system on USB after ${1:-60} s"; exit 1; }
nmcli dev set "$IF" managed no >/dev/null 2>&1   # NetworkManager otherwise removes the address after a minute
sudo -n ip addr add 172.16.42.2/24 dev "$IF" 2>/dev/null; sudo -n ip link set "$IF" up
for i in $(seq 15); do ping -c1 -W1 172.16.42.1 >/dev/null 2>&1 && { echo "test system up on $IF"; exit 0; }; done
echo "interface $IF is there but 172.16.42.1 does not answer"; exit 1
