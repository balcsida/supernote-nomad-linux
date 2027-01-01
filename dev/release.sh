#!/bin/sh
# Publishes the programs of the last build: signs their packages and makes a GitHub release of them, which the tablets
# find under Settings, System, Updates. Run nomad/build.sh first, with the release's commit checked out and pushed.
#   sh dev/release.sh              KEY=FILE: the private key, if it is not where it is looked for
# The key's public half is in the boot image (nomad/system/etc/apk/keys). A tablet refuses everything, Alpine's
# packages too, while an index is signed with another key: so what is to go out is checked against that half first.
# Lose the private key and the tablets need a new image before they take updates again.
set -e
cd "$(dirname "$0")/.."                      # the repository's top folder
O=${O:-out-7.4} KEY=${KEY:-$HOME/.config/supernote-nomad-linux/packages.key} APK=dl/apk.static
die() { echo "release.sh: $*" >&2; exit 1; }
[ -s "$KEY" ] || die "no private key at $KEY"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
cp $O/rootfs/usr/local/share/apps/nomad-*.apk $O/extra/nomad-*.apk "$T/" || die "no packages: build the image first (sh nomad/build.sh)"
V=$(basename "$T"/nomad-home-*.apk .apk); V=${V#nomad-home-}
$APK adbsign --allow-untrusted --sign-key "$KEY" "$T"/*.apk
$APK mkndx --keys-dir "$PWD/nomad/system/etc/apk/keys" --sign-key "$KEY" -o "$T/packages.adb" "$T"/*.apk
$APK verify --keys-dir "$PWD/nomad/system/etc/apk/keys" "$T"/* || die "not signed with the key that the tablets know"
# A draft until every file is there: the tablets look at the newest release only, and never at half of one.
gh release create "v$V" --draft --target "$(git rev-parse HEAD)" --title "$V" --notes "The tablet's programs as packages. Settings, System, Updates installs them." "$T"/*
gh release edit "v$V" --draft=false --latest
