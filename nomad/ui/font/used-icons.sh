#!/bin/sh
# Makes Phosphor-used.ttf: the icon font with only the pictures that our programs name. The whole font takes
# 130 ms to read on the tablet, at every start of every program; this one a tenth of that. An icon that is not
# in it still works, from the whole font and at that price, so run this again after using new icons:
#
#     sh nomad/ui/font/used-icons.sh        (needs fonttools, for pyftsubset)
#
# Then every program's tests, with NOMAD_ICONS_STRICT=1 set, say whether a screen still draws one from the
# whole font (a name that is put together while the program runs is not found by the search below).
cd "$(dirname "$0")" || exit 1
# Every "word-like" piece of text in the programs' sources that is the name of an icon.
cat ../src/*.rs ../examples/*.rs ../../notes/src/*.rs ../../home/src/*.rs ../../settings/src/*.rs ../../reader/src/*.rs ../../planner/src/*.rs |
  grep -v '^    ("' | grep -oE '"[a-z0-9-]+"' | sort -u > /tmp/used-icons.$$
codes=$(sed -nE 's/^    \(("[a-z0-9-]+"), .\\u\{([0-9a-f]+)\}.*/\1 \2/p' ../src/icon.rs |
  awk 'NR == FNR { used[$1]; next } $1 in used { printf "%sU+%s", (n++ ? "," : ""), $2 }' /tmp/used-icons.$$ -)
rm -f /tmp/used-icons.$$
pyftsubset Phosphor.ttf --unicodes="$codes" --layout-features='' --no-hinting --output-file=Phosphor-used.ttf &&
  echo "$(echo "$codes" | tr ',' '\n' | wc -l) icons, $(stat -c %s Phosphor-used.ttf) bytes"
