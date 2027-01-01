# Getting a shell and the logs

## Over USB

The start-up script makes the tablet a USB device with two functions (the PC shows it as `1d6b:0104`,
"Supernote Nomad mainline test"):

- a serial port, with a root shell on it. On the PC it is `/dev/ttyACM0` or the next free number:

  ```sh
  picocom /dev/ttyACM0        # or screen, minicom...
  ```

- a network card. The tablet is `172.16.42.1`, and a root shell answers on port 2323:

  ```sh
  sh dev/testnet.sh           # waits for the card and gives the PC 172.16.42.2
  nc 172.16.42.1 2323
  ```

  `testnet.sh` uses NetworkManager's `nmcli` and needs no root. By hand:

  ```sh
  sudo ip addr add 172.16.42.2/24 dev <the cdc_ncm interface>
  sudo ip link set <the cdc_ncm interface> up
  ```

There is no password on either. The network shell listens on the USB address only, never on Wi-Fi.
It is a plain `nc` shell: no line editing, one command at a time works best. To run one command from a script:

```sh
echo 'uname -r' | nc -w 3 172.16.42.1 2323
```

Files go over the same network: `dev/to-tablet.sh DIR [NAME]` copies a folder to `/cache/mainline/NAME`.

## Useful commands on the tablet

| Command | What it does |
|---|---|
| `restart`, `restart android`, `restart linux` | Ends everything cleanly and restarts. With a name, that system is what the menu starts by itself |
| `desktop` | Starts the desktop (sway and the home screen). `APP=foot desktop` starts a terminal instead |
| `screen-driver rust` or `c` | Switches between our screen driver and the PineNote C driver, and restarts the desktop |
| `ebc-refresh` | One full, flashing redraw of the panel |
| `iwctl` | Wi-Fi by hand, see the head of `nomad/initramfs/wifi` |
| `settings get NAME` | Prints a kept setting |
| `sncloud status` | When the cloud sync last ran |
| `rc-status -a` | Which services run. `rc-service iwd restart` and the like work as on any Alpine |
| `apk add NAME` | Installs a package. It stays |
| `apk update`, then `upgrade` | Installs updates, like Settings, System, Updates ([updating.md](updating.md)) |

Logs of the running system are in `/tmp` (`desktop.log`, `sway.log`, `wifi.log`, `iwd.log`) and in `dmesg`.

## From Android

The start-up script writes the kernel log and a state report to the cache partition a few seconds after the
screen modules are loaded. Android mounts that partition at `/cache`, so after a failed start you can read
them there as root:

```sh
adb shell su -c 'cat /cache/mainline/state.txt'
adb shell su -c 'cat /cache/mainline/dmesg.txt'
```

Check the uptime and kernel version at the top of `state.txt` to see which start they are from.

The kernel also keeps its log in memory over a restart at the same place as the stock kernel
(`/sys/fs/pstore` on either system, after `mount -t pstore pstore /sys/fs/pstore` on ours). It did not survive
a forced restart with the power button when I needed it.

## The debug UART

The kernel console is on UART2 at 1,500,000 baud, as on other RK3566 boards. I have not opened the tablet and
do not know where the pads are.
