# Hardware notes

What I know about the Nomad's insides, from the stock system's device tree, from Ratta's published kernel
source, and from trying things on my own unit. The device tree (`nomad/rk3566-supernote-nomad.dts`) has the
details and the reasons in its comments.

| Part | What | Driver here | State |
|---|---|---|---|
| Processor | Rockchip RK3566, 4 GB RAM | mainline | works; up to 1.8 GHz, held at full speed for the screen |
| Storage | eMMC, HS200 | mainline `sdhci` | works |
| Panel | E Ink ED078KC2, 7.8", 1872 x 1404, 300 dpi, mounted on its side | `ebc_rs` (Rust), or `rockchip_ebc` (C, PineNote) | works |
| E-ink controller | The RK3566's own EBC | same | works |
| E-ink power chip | Silergy SY7636A on I2C bus 3, address 0x62; also measures the panel's temperature | mainline, with small changes in the patch | works |
| Pen | Wacom EMR digitiser (W9013 family) on I2C bus 3, address 0x09; 15819 x 11864 positions, 4096 pressure levels, tilt | `wacom_pen_rs` (Rust) | works |
| Touchscreen | Parade TrueTouch on I2C bus 1, address 0x24 | `truetouch_rs` (Rust) | works. Mainline's `cyttsp5` does not start this chip |
| Side strips | One Cypress TrueTouch controller for both, I2C bus 4, address 0x28 | `truetouch_rs`, or mainline `cyttsp5` with a fix in the patch | works |
| Power chip | Rockchip RK817 on I2C bus 0, address 0x20: rails, charger, battery gauge, clock | `rk817_rs` (Rust) | level, state, a charge limit, clock and power key work; switching off works; rails are not driven |
| CPU regulator | Silergy SYR827 on I2C bus 0, address 0x41 | mainline `fan53555` | works |
| Battery | 2700 mAh, charged to 4.4 V | | |
| Lights | Three green LEDs on GPIO2 C0, B7 and C1, on or off only | mainline `pwm-gpio` and `leds-pwm-multicolor`, which dim the two charging lights in software (`/sys/class/leds/green:charging`); `leds-gpio` for the third | `charging-light` chooses what the two show; dark in sleep. The third (`/sys/class/leds/green:status`) has no job yet |
| Wi-Fi and Bluetooth | AP6256 module (Broadcom BCM43456) on SDIO | mainline `brcmfmac` with the tablet's own firmware | Wi-Fi works with WPA2 and WPA3, at 50 MHz bus speed; Bluetooth starts when it is switched on in Settings |
| Graphics | Mali-G52 | mainline `panfrost` | works |
| Turn sensor | MEMSIC MXC6655XA accelerometer on I2C bus 4, address 0x15 | none; `autorotate` reads it from userspace | works |
| USB-C | | mainline, device mode only | works as a device. The Type-C controller (FUSB302) is not described, so no host mode |
| Clock | In the RK817 | `rk817_rs` | works |
| Cover sensor, power key | GPIO, RK817 | mainline `gpio-keys`, `rk817_rs` | work |
| Debug UART | UART2, 1,500,000 baud | mainline | enabled; I have not looked for the pads |

## Partitions

The eMMC has 16 named partitions on my unit. The ones this project touches or reads: `recovery` (our image),
`misc` (the boot loader's switch), `cache` (state and logs), `waveform` (read only), `userdata` (shared files).
`boot`, `super` and the rest are left alone.

## The boot loader and the device tree

The boot loader is the vendor's u-boot. It boots Android boot images (header version 2), and takes the device
tree from the image. Three things about it shaped this project:

- It reads the kernel's device tree for itself. Where it has a driver for a node's `compatible` name, it drops its
  own description of that device and uses ours. A node for the RK817 under its real name (`rockchip,rk817`)
  without the full list of rails made its driver refuse the chip, and Linux never started. So the rule our device
  tree follows is: no node carries the vendor's name for a chip the boot loader drives, unless it describes
  that chip completely. The RK817 is `gauge@20` with the name `nomad,rk817-gauge`, and the rails it feeds are
  written as fixed regulators that only state what the boot loader has set. Before flashing a changed device
  tree, check that this prints 0:

  ```sh
  strings build-7.4/arch/arm64/boot/dts/rockchip/rk3566-supernote-nomad.dtb | grep -cE 'rockchip,rk817|pmic@20'
  ```

- It decides between `boot` and `recovery` from the first block of `misc` and from a boot-mode register. The
  device tree has a `reboot-mode` node with the vendor's values, so a plain restart from Linux writes "normal"
  and the tablet does not come back into the same image by accident.
- It may load only as many bytes of the recovery image as the stock one had. `build.sh` refuses to make an image
  of 65,000,000 bytes or more.

## Rails are left alone, with two exceptions

In deep sleep the firmware puts the RK817 to sleep as well, and the chip then switches off every rail that is
not on its list. As the chip starts, that list leaves out the core logic, and the tablet never wakes, not even with
the power key. `rockchip_pm_rs` sets the list (registers 0xb5 and 0xb6) to what Android uses, for the ordinary deep sleep
and for "ultra". This took me three hangs to find.

Other than that Linux switches one rail of the RK817 on, the touch controllers' (below), and leaves
the rest alone. They stay as the boot loader left them, and the device tree describes the three it needs as fixed
regulators. Two consequences:

- The Wi-Fi chip's 32 kHz clock comes from the RK817. Android leaves it on and a restart does not reset the chip,
  but switching the tablet off does. `rk817_rs` turns it on, but only after the kernel has first looked for the Wi-Fi chip.
  So the first start after the tablet was off might be without Wi-Fi, and a restart should bring it back. I looked once,
  on 1 January 2027, and Wi-Fi was there.
- The 3.0 V supply of touch, side strips and pen (LDO 8) stays on over a restart in the same way, but not when the chip
  itself was off, for example after an empty battery. So init sets its voltage and switches it on before it loads the drivers.

While developing the gauge driver I once cleared bit 7 of the RK817's register 0xe4 by hand. The tablet
dropped off USB within a second and it took the power button to get it back (I can't rule out that a bad cable
played a part). The driver never writes that bit. Leave it alone.

## VCOM

VCOM is a voltage that is calibrated for each panel at the factory. The device tree has my panel's value,
1.70 V (`eink_rails`, `regulator-min-microvolt` and `regulator-max-microvolt`, in microvolts). The value matters for contrast and ghosting. Read your value on the stock system: the kernel command
line carries it in millivolts as `ebc_pmic.vcom=`:

```sh
adb shell su -c 'cat /proc/cmdline' | tr ' ' '\n' | grep vcom
```

If it differs from 1700, change both numbers in the device tree before you build.

## Screen driver notes

- The CPU has to run fast while the screen is drawn. At the boot loader's 816 MHz the C driver got a third of its
  frames out and the greys came out wrong, so the start-up script sets the `performance` governor for it. With our
  driver it sets `schedutil`, and the driver asks for full speed for as long as it draws: a still screen took
  231 mA at full speed all the time and 201 mA this way. A page turn in the reader then starts about 35 ms later.
- The panel's temperature picks the waveform. The SY7636A measures it only while the panel is powered.
- The panel is not mirrored like the PineNote's. The C driver in our patch has its horizontal flip removed.
- The waveform reader knows mode versions 0x19 and 0x43 (mine is 0x19). Other versions number their modes
  differently and `ebc_rs` refuses them.
