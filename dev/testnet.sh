#!/bin/sh
# PC side: wait for the test system's USB network (cdc_ncm) and give it 172.16.42.2. Shell is then: nc 172.16.42.1 2323
for i in $(seq ${1:-60}); do
	IF=$(for n in /sys/class/net/*; do readlink "$n/device/driver" 2>/dev/null | grep -q cdc_ncm && basename "$n"; done | head -1)
	[ -n "$IF" ] && break; sleep 1
done
sleep 2; IF=$(for n in /sys/class/net/*; do readlink "$n/device/driver" 2>/dev/null | grep -q cdc_ncm && basename "$n"; done | head -1)   # udev renames usb0 just after it appears
[ -n "$IF" ] || { echo "no test system on USB after ${1:-60} s"; exit 1; }
# A connection of its own, kept in memory only: needs no root, and NetworkManager leaves the address alone.
nmcli -t -f NAME connection show | grep -qx nomad-usb || nmcli connection add save no type ethernet con-name nomad-usb ifname '*' autoconnect no \
	ipv4.method manual ipv4.addresses 172.16.42.2/24 ipv4.never-default yes ipv6.method disabled > /dev/null
nmcli dev set "$IF" managed yes; nmcli -w 10 connection up nomad-usb ifname "$IF" > /dev/null
for i in $(seq 15); do ping -c1 -W1 172.16.42.1 >/dev/null 2>&1 && { echo "test system up on $IF"; exit 0; }; done
echo "interface $IF is there but 172.16.42.1 does not answer"; exit 1
