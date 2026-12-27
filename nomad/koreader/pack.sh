#!/bin/sh
# Makes $O/koreader.sqfs, KOReader for the tablet's cache partition (/cache/mainline/koreader.sqfs), from
# Alpine's packages: the program, and the two libraries it needs that the desktop's image does not have. Unchanged,
# but for the parts nothing uses at run time. What makes it fit the tablet is in device/ and comes with the system.
set -e
cd "$(dirname "$0")/../.."                   # the repository's top folder
O=${O:-out-7.4}
mkdir -p dl/apk $O && rm -rf $O/koreader && mkdir -p $O/koreader/apk $O/koreader/image/lib
# Pinned and checked. A new version: take its number and checksum, and try what device/nomad overrides.
while read -r sum p; do
  f=dl/apk/${p#*/}.apk
  [ -s $f ] || curl -fsS -o $f https://dl-cdn.alpinelinux.org/alpine/v3.25/${p%%/*}/aarch64/${p#*/}.apk
  echo "$sum  $f" | sha256sum -c --quiet
  tar xzf $f -C $O/koreader/apk 2>/dev/null
done <<'APK'
8330fd18ec65285bfd85eecfdb2abb7d4a5a4ec9e7b5c90f7eb075e17473ed7b community/koreader-2026.07.2-r0
d4cdf04826ccc8400183aaf17ed9e1d225079df1c60ca7bc68157da28533cd50 community/sdl3-3.4.20-r0
54451ded8b15d1881aa5440ab1219c6934d74ad69171595ca4342cc6193b98eb main/wayland-libs-egl-1.26.0-r0
APK
A=$O/koreader/apk/usr/lib I=$O/koreader/image
mv $A/koreader $I/ && mv $A/libSDL3.so* $A/libwayland-egl.so* $I/lib/
(cd $I/koreader && rm -rf spec tools test.db ev_replay.py metadata.*.lua)
mksquashfs $I $O/koreader.sqfs -comp zstd -Xcompression-level 15 -b 256K -no-xattrs -all-root -noappend -quiet -no-progress
rm -rf $O/koreader
ls -la $O/koreader.sqfs
