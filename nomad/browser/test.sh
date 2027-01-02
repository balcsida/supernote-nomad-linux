#!/bin/sh
# The browser on a PC, in a container that is thrown away: Alpine's Firefox with our files, the launcher, the keyboard,
# and a compositor without a screen. About a minute, for every new Firefox ESR and after changes here.
#   sh nomad/browser/test.sh        ENGINE=: podman, docker or Apple's container, and its OPTIONS=;
#                                   SHOTS=FOLDER: keeps pictures there;
#                                   KEYBOARD=FILE: nomad/keyboard, static, for this machine; else it is built first, slowly
# Not covered: the screen driver, touch and the pen (a mouse stands in), Alpine's Firefox on the tablet's GPU, speed.
set -e
if [ "$1" != inside ]; then
  cd "$(dirname "$0")/../.."
  for e in podman docker container; do [ -n "$ENGINE" ] || ! command -v $e > /dev/null || ENGINE=$e; done
  S=${SHOTS:-$(mktemp -d)}; rm -f "$S/keyboard"; [ -z "$KEYBOARD" ] || cp "$KEYBOARD" "$S/keyboard"
  exec $ENGINE run --rm $OPTIONS --cap-add ALL --memory 3G --volume "$PWD/nomad:/nomad:ro" --volume "$S:/shots" docker.io/library/alpine:3.25 sh /nomad/browser/test.sh inside
fi
sed -i s/https/http/ /etc/apk/repositories # the packages are signed; and some networks open https on its way
apk add -q sway foot grim jq firefox-esr ublock-origin font-dejavu mesa-dri-gallium python3 > /dev/null 2>&1 || { echo "FAILED: the packages could not be installed"; exit 1; }
# Everything where the package puts it (nomad/build.sh).
E=/usr/lib/firefox-esr F=/nomad/browser/firefox
[ -e /shots/keyboard ] || { apk add -q cargo > /dev/null && cargo build -q --release --locked --manifest-path /nomad/keyboard/Cargo.toml --target-dir /tmp/target && cp /tmp/target/release/keyboard /shots/; }
install -m 755 /nomad/browser/browser /shots/keyboard /usr/bin/
mkdir -p /usr/share/nomad-browser && cp $F/chrome.manifest $F/*.mjs $F/*.css /usr/share/nomad-browser/
mkdir -p $E/browser/extensions && ln -s ../../../firefox/browser/extensions/uBlock0@raymondhill.net.xpi $E/browser/extensions/
mkdir -p /usr/lib/mozilla/managed-storage && cp $F/ublock.json /usr/lib/mozilla/managed-storage/uBlock0@raymondhill.net.json
cp $F/nomad.cfg $E/; cp $F/prefs.js $E/browser/defaults/preferences/nomad.js
echo 'pref("remote.prefs.recommended", false);' > $E/browser/defaults/preferences/zz-test.js # else the test protocol changes settings
# The tablet's folders, and a stand-in for the screen driver's program.
mkdir -p /cache/settings /cache/files /android /root/.config/gtk-3.0 /run/user/0 && chmod 700 /run/user/0
echo secret > /cache/settings/secret; printf '[Settings]\ngtk-theme-name=HighContrast\ngtk-enable-animations=0\n' > /root/.config/gtk-3.0/settings.ini
printf '#!/bin/sh\necho once >> /tmp/refreshed; exit 1\n' > /usr/bin/ebc-refresh; chmod 755 /usr/bin/ebc-refresh
printf 'xwayland disable\noutput * bg #ffffff solid_color\noutput HEADLESS-1 mode 1404x1872\ndefault_border none\nexec foot --app-id home sleep 600\n' > /tmp/sway.conf
export XDG_RUNTIME_DIR=/run/user/0 WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman NOMAD_STATE=/cache/settings NOMAD_FILES=/cache/files
sway -c /tmp/sway.conf > /tmp/sway.log 2>&1 &
for n in $(seq 50); do [ -S /run/user/0/wayland-1 ] && break; sleep 0.1; done
WAYLAND_DISPLAY=wayland-1 SWAYSOCK=$(ls /run/user/0/sway-ipc.*) timeout 100 python3 -u /nomad/browser/test.py
