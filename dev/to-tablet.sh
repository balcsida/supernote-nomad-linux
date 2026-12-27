#!/bin/sh
# Copies a folder of notebooks (say, one that `sncloud pull` filled) to the tablet's cache
# partition over the USB network, where the notes app lists it next to its own notebook.
# Files are added and replaced; nothing on the tablet is removed, and what was written on a
# notebook there (its .notes file) stays.
#   sh dev/to-tablet.sh DIR [NAME]      -> /cache/mainline/NAME (the folder's own name if not given)
set -e
DIR=${1:?usage: to-tablet.sh DIR [NAME]}
NAME=${2:-$(basename "$DIR")}
echo "mkdir -p '/cache/mainline/$NAME' && (nc -l -p 4170 | tar x -C '/cache/mainline/$NAME' &)" | nc -w 3 172.16.42.1 2323 > /dev/null
sleep 1
tar c -C "$DIR" --exclude='*.part' . | nc -N 172.16.42.1 4170
sleep 1
echo "find '/cache/mainline/$NAME' -type f | wc -l; sync" | nc -w 5 172.16.42.1 2323 | grep -E '^[0-9]+$' | sed 's/$/ files on the tablet/'
