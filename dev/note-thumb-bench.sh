#!/bin/sh
# Times the Blood port of the first-page picture (nomad/note-thumb) against the Rust it was
# ported from (nomad/snformat/examples/note-thumb.rs), on the tablet itself.
#   sh dev/note-thumb-bench.sh           builds the programs for the tablet into out/note-thumb/bin
#   sh dev/note-thumb-bench.sh tablet    the same, then copies them to the tablet's /tmp over the
#                                        USB network (see docs/shell.md) and runs them there
# Three programs: `rust` has the settings of the tablet's programs but the C library's own
# allocator, where theirs is mimalloc (nomad/ui/src/lib.rs): for a program this short, with one
# thread, mimalloc measured 9% slower, not faster. `rust-matched` has what Blood always has
# (overflow checks, and a CPU as new as the tablet's); `blood`. All are static and linked
# against musl, as everything on the tablet is; against glibc they compare the same way.
# Needs blood (https://blood-lang.org; written with 0.0.28), clang, and cargo with the target
# aarch64-unknown-linux-musl. Downloads 50 MB once: gcc's start files, see below.

if [ "$1" = here ]; then
  # On the tablet, in the folder the programs were copied to.
  grep -m1 Features /proc/cpuinfo | grep -q asimddp || echo "this CPU has no dot product, which Blood builds for: set BLOOD_CPU=generic"
  find /android/media/0/Note /cache/mainline/files/Note -name '*.note' 2>/dev/null > list
  echo fixture.note >> list
  same=0 differ=0 most=0
  while read -r f; do
    ./rust "$f" r.ppm 344 344 2>/dev/null; a=$?
    ./blood "$f" b.ppm 344 344 2>/dev/null; b=$?
    # The same picture, or no picture from either.
    if [ $a = $b ] && { [ $a != 0 ] || cmp -s r.ppm b.ppm; }; then same=$((same + 1)); else differ=$((differ + 1)); echo "not the same: $f"; fi
    size=$(wc -c < "$f")
    [ "$size" -gt $most ] && most=$size && cp "$f" largest.note
  done < list
  echo "$same notebooks give the same picture in Rust and in Blood, $differ do not"
  for f in fixture.note largest.note; do
    echo "== $f, $(wc -c < $f) bytes"
    ./hyperfine -N --warmup 5 --runs 50 -n rust "./rust $f r.ppm 344 344" -n rust-matched "./rust-matched $f m.ppm 344 344" -n blood "./blood $f b.ppm 344 344" 2>&1 | grep -E 'Benchmark|Time|Memory|Range'
  done
  exit
fi

set -e
cd "$(dirname "$0")/.."
O=$PWD/out/note-thumb
mkdir -p $O/bin $O/cc $O/sysroot dl/apk

# What a static program for the tablet is linked against. Blood has clang do the linking, and
# clang brings neither a C library nor gcc's start files for another machine: musl is the
# package build.sh pins, the rest is Alpine's gcc. An ELF linker comes with Rust if there is
# no lld of its own.
apk() { # NAME SHA256 WHAT...
  f=dl/apk/$1.apk
  [ -s $f ] || curl -fsS -o $f https://dl-cdn.alpinelinux.org/alpine/v3.25/main/aarch64/$1.apk
  [ "$(sha256sum < $f | cut -d' ' -f1)" = "$2" ] || { echo "$f is not the file that was pinned" >&2; exit 1; }
  shift 2
  tar xzf $f -C $O/sysroot "$@" 2>/dev/null
}
GCC=usr/lib/gcc/aarch64-alpine-linux-musl/15.2.0
apk musl-dev-1.2.6-r7 65ae46cabebe8c72e99a81ffcdff53529b4850877dc362e4571f4879e9693cd7 usr/include usr/lib
apk gcc-15.2.0-r9 74eaab24cd8cc657bb1294db398c3e4848503e575caf3cd6d4b794823fcc48dc $GCC/crtbeginT.o $GCC/crtend.o $GCC/libgcc_eh.a
apk libgcc-static-15.2.0-r9 430d9bf8e23b7361e98b792d99dabff9ea0a380ac548a7b36b178cd5bff1776d usr/lib/gcc
LLD=$(command -v ld.lld || echo "$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin/gcc-ld/ld.lld")
printf '#!/bin/sh\nexec %s --ld-path=%s --gcc-install-dir=%s "$@"\n' "$(command -v clang)" "$LLD" "$O/sysroot/$GCC" > $O/cc/clang
chmod +x $O/cc/clang
(cd nomad/note-thumb && BLOOD_CC=$O/cc/clang BLOOD_MUSL_SYSROOT=$O/sysroot blood build --target aarch64-unknown-linux-musl -o $O/bin/blood)

export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld CARGO_PROFILE_RELEASE_STRIP=true CARGO_PROFILE_RELEASE_PANIC=abort
rust() { # NAME FLAGS
  (cd nomad/snformat && RUSTFLAGS="$2" cargo build -q --release --example note-thumb --target aarch64-unknown-linux-musl --target-dir target/$1)
  cp nomad/snformat/target/$1/aarch64-unknown-linux-musl/release/examples/note-thumb $O/bin/$1
}
rust rust ""
rust rust-matched "-C overflow-checks=yes -C target-cpu=cortex-a55"
# The tablet has no tool that times a program many times over; this one is a single file.
[ -x $O/bin/hyperfine ] || { cargo install -q hyperfine --locked --target aarch64-unknown-linux-musl --root $O/hyperfine && cp $O/hyperfine/bin/hyperfine $O/bin/; }
cp nomad/notes/fixtures/stock-edited-test.note $O/bin/fixture.note
cp dev/note-thumb-bench.sh $O/bin/
ls -l $O/bin
[ "$1" = tablet ] || exit 0

# `exit` ends the shell on the tablet, and with it the connection: nc -N, which the other
# scripts close it with, means something else on a Mac.
say() { echo "$1; exit" | nc -w ${2:-3} 172.16.42.1 2323; }
say 'rm -rf /tmp/note-thumb; mkdir -p /tmp/note-thumb && (nc -l -p 4170 | tar x -C /tmp/note-thumb &)' > /dev/null
sleep 1
tar c -C $O/bin . | nc -w 3 172.16.42.1 4170
say 'cd /tmp/note-thumb && sh note-thumb-bench.sh here; cd /; rm -rf /tmp/note-thumb' 120
