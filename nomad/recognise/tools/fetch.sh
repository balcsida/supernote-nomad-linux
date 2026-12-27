#!/bin/sh
# fetch.sh <dir> <url> [name]: one file into its own directory, checksum written down.
set -e
mkdir -p "$1"; n=${3:-$(basename "$2")}
[ -s "$1/$n" ] || curl -sSfL -A "curl" -m 1500 -o "$1/$n" "$2"
printf '%s  %s\n' "$(sha256sum "$1/$n" | cut -d' ' -f1)" "$1/$n"
