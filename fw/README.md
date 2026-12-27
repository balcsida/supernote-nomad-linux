# Files from your own tablet

Some files the system needs are not mine to share, so they are not in this repository.
You copy them from your own tablet. Everything in this folder except this README is ignored by git.

## Wi-Fi firmware (needed)

The Wi-Fi chip (AP6256 module, BCM43456) needs Broadcom's firmware. `nomad/build.sh` stops without it.
The kernel's `brcmfmac` driver asks for these names, so put the files here under them:

| File here | Name on the tablet |
|---|---|
| `fw/brcm/brcmfmac43456-sdio.bin` | `fw_bcm43456c5_ag.bin` |
| `fw/brcm/brcmfmac43456-sdio.clm_blob` | `clm_bcm43456c5_ag.blob` |
| `fw/brcm/brcmfmac43456-sdio.txt` | `nvram_ap6256.txt` |

On the tablet they are in the vendor partition, in `etc/firmware`.

I took mine from my backup of the `super` partition: `lpunpack -p vendor super.img`, then `debugfs` on the
resulting `vendor.img` to dump the three files.

On a running, rooted tablet the same folder should be visible as `/vendor/etc/firmware`. I have not
copied them that way myself, so check what you get:

```sh
adb shell su -c 'ls -l /vendor/etc/firmware'
adb exec-out "su -c 'cat /vendor/etc/firmware/fw_bcm43456c5_ag.bin'" > fw/brcm/brcmfmac43456-sdio.bin
adb exec-out "su -c 'cat /vendor/etc/firmware/clm_bcm43456c5_ag.blob'" > fw/brcm/brcmfmac43456-sdio.clm_blob
adb exec-out "su -c 'cat /vendor/etc/firmware/nvram_ap6256.txt'" > fw/brcm/brcmfmac43456-sdio.txt
```

The Bluetooth half needs `BCM4345C5.hcd` from the same folder, as `fw/brcm/BCM4345C5.hcd`. The build stops without it.

## Waveform (nothing to do for a normal build)

The panel's waveform is a `.wbf` file at the start of the tablet's `waveform` partition.
`nomad/initramfs/init` copies it from there at every start, and the Rust screen driver (`ebc_rs`) needs nothing else.
So the image does not contain a waveform, and one image fits every unit as far as the waveform goes.

Only the fallback C driver (`rockchip_ebc`, switched to with `screen-driver c`) needs a second file,
`fw/custom_wf.bin`, converted on the PC. If it is not there, the build says so and goes on.

To make it:

1. Take your backup of the `waveform` partition (see the backup step in `docs/install-alongside.md`).
2. Cut the `.wbf` out of it. Its length is the 32-bit number at byte 4:

   ```sh
   head -c "$(od -An -tu4 -j4 -N4 waveform.img | tr -d ' ')" waveform.img > ebc.wbf
   ```

3. Convert it with hrdl's tool from the PineNote project. It is not in this repository (it has its own license):

   ```sh
   git clone https://git.sr.ht/~hrdl/pinenote-dist
   git -C pinenote-dist checkout 3e228dbf3fe26f74ab7ec3a971adc477d9c0bfe6
   python3 pinenote-dist/bin/wbf_to_custom.py ebc.wbf    # needs numpy, writes custom_wf.bin
   mv custom_wf.bin fw/
   ```

`tools/wbf-expected.py` (a test helper for the Rust waveform reader) imports `read_file.py` from the same
checkout: copy `bin/read_file.py` to `tools/hrdl/` if you want to run it.

## What is per unit

- The waveform (handled at boot, see above).
- VCOM, the panel's calibration voltage. The device tree has my unit's value, 1.70 V. Read yours before you
  build: `docs/hardware.md`, section "VCOM".
- The Wi-Fi address. Nothing to do: the `wifi` script takes it from the boot loader's command line, as Android does.
