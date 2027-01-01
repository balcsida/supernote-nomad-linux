# Updating

Two things are updated in different ways:

- The system and the programs are packages. Under Linux, Settings, System, Updates finds newer ones and installs
  them.
- The kernel, its modules, the chips' firmware and the scripts around them are the image in `recovery`. A newer one
  is built on a PC and flashed.

## Packages

"Check for updates" asks Alpine's servers and this project's [releases](https://github.com/balcsida/supernote-nomad-linux/releases),
"Update all" installs everything that is newer. The tablet stays awake until it is done, and you can go on using it.
What already runs is still the old version, so restart afterwards.

The same in a shell ([shell.md](shell.md)):

```sh
apk update
upgrade
```

`upgrade` is `apk upgrade` that also keeps the tablet awake. What it did is in `/var/log/upgrade.log`. With names of
packages it installs those instead.

The browser is not in the image. Settings, System, "Install browser" gets it, or `upgrade nomad-browser` in a shell:
about 100 MB to download, 250 MB on the tablet. The button needs an image from after 2027-01-01; with an older one use
`apk add nomad-browser`. From then on "Update all" brings Firefox's updates too, which are as large. To remove it:
`apk del nomad-browser`, and `deluser --remove-home browser` for its bookmarks and passwords.

The programs are `nomad-home`, `nomad-notes`, `nomad-reader`, `nomad-planner` and `nomad-settings`. An image brings
those of its own build and installs them at its first start, unless there are newer ones already. So:

- A program you remove with `apk del` comes back with the next image.
- After flashing an older image the newer programs stay. To get those of the image back, run
  `apk del nomad-home nomad-notes nomad-reader nomad-planner nomad-settings`, delete `/var/lib/nomad-apps.adb` and
  restart. Images from before 2027-01-02 bring their own programs in `/usr/local/bin` and use those.

`apk` upgrades nothing while it cannot reach one of its servers. If ours is the one that is gone, this still gets you
Alpine's updates: `apk upgrade --repositories-file /etc/apk/repositories`.

### Publishing the programs

Build the image first, from a commit that is pushed. Then:

```sh
sh dev/release.sh
```

It signs the packages of that build, the browser's included, and makes a GitHub release of them, which every tablet finds from then on. It
needs `gh`, logged in, and the private key (`~/.config/supernote-nomad-linux/packages.key`, or `KEY=FILE`). The public
half is in the image, `nomad/system/etc/apk/keys/supernote-nomad-linux.pub`. If you build your own images, make a
key of your own, replace that file, and put your own repository into `nomad/system/etc/apk/repositories.d/nomad.list`:

```sh
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:4096 -out packages.key
openssl pkey -in packages.key -pubout -out nomad/system/etc/apk/keys/supernote-nomad-linux.pub
```

Keep a copy of the private key. Without it the tablets need a new image before they take updates again.

Every release holds all five packages, because the tablets only look at the newest one. A package does not know which
image it needs. When a program needs something new from the kernel's side, flash the image before you publish it.

## A newer image

Build the new image ([building.md](building.md)), then flash it the same way as the first one:

```sh
sh dev/cycle.sh
```

The tablet may be in Linux or in Android when you start it. The script sends a running Linux back to Android
first.

What matters for an update:

- The script erases a waiting `boot-recovery` and removes `/cache/mainline/boot-menu-image` before it flashes.
  So the boot menu is off for the new image until that image has shown the menu once and was told "Linux".
  After that the menu arms itself again. You do not have to do anything, but the first restart after an
  update can land in Android.
- If the new image does not start, hold the power button until the tablet restarts. It starts Android. Flash
  the previous image again, or the stock recovery.
- Nothing in `/cache/mainline`, in the notebooks folder or in the installed system is touched by an update, except
  the few files of ours in its `/etc` ([architecture.md](architecture.md)).
- When the list of desktop packages in `nomad/initramfs/desktop` changes, the new ones are fetched at the next
  start. Without a network the desktop starts as it was and tries again next time.

If you flash by hand instead (the `dd` lines in [install-alongside.md](install-alongside.md)), the checksum
kept in `boot-menu-image` no longer matches the partition, so neither side arms the menu until the new image
has proven itself. That is on purpose. Do erase a waiting `boot-recovery` first, as the script does: otherwise
the boot loader is sent into an image that has never run.

Keep the image you are replacing until the new one has started.

## Starting over with a fresh system

Delete the folder in Android, as root, and the next start of Linux installs a new one. Your notebooks, settings and
Wi-Fi networks are elsewhere and stay:

```sh
adb shell "su -c 'rm -rf /data/nomad-linux'"
```

## From an image before 2027

Older images ran from memory and kept the desktop's packages in `/cache/mainline/desktop.sqfs`. The new ones do not use
it. Once you are sure you will not go back to an old image, delete it to get about 110 MB of the small cache
partition back:

```sh
rm -rf /cache/mainline/desktop.sqfs /cache/mainline/desktop.sqfs.for /cache/mainline/apk
```
