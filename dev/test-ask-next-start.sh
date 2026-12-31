#!/bin/sh
# Checks on the PC when initramfs/ask-next-start writes its order and when not, on plain files in place of the
# tablet's partitions:   sh dev/test-ask-next-start.sh
N=$(cd "$(dirname "$0")/../nomad/initramfs" && pwd); T=$(mktemp -d); trap 'rm -r "$T"' EXIT
mkdir -p $T/cache $T/dev $T/sys/a $T/sys/b
fix() { sed -e "s#/sys/class/block/\*/uevent#$T/sys/*/uevent#; s#/cache/mainline\$#$T/cache#; s#M=/dev/#M=$T/dev/#; s#R=/dev/#R=$T/dev/#" "$1"; }
fix $N/ask-next-start > $T/new.sh
grep -nE '[MR]=/dev/|=/cache/mainline|/sys/class' $T/new.sh && { echo 'paths left'; exit 1; }
echo PARTNAME=misc > $T/sys/a/uevent; echo PARTNAME=recovery > $T/sys/b/uevent
fresh() { head -c 49152 /dev/zero > $T/dev/a; printf 'old order' | dd of=$T/dev/a bs=1 seek=16384 conv=notrunc 2>/dev/null; echo image > $T/dev/b; sha256sum < $T/dev/b | cut -c1-64 > $T/cache/boot-menu-image; touch $T/cache/boot-menu-on; }
sum() { sha256sum < $T/dev/a | cut -c1-16; }; bad=0; want() { [ "$2" = "$3" ] && echo "ok   $1" || { echo "FAIL $1"; bad=1; }; }
fresh; empty=$(sum); { printf 'boot-recovery'; head -c 51 /dev/zero; printf 'recovery\n'; } | dd of=$T/dev/a conv=notrunc 2>/dev/null; armed=$(sum)
fresh; sh $T/new.sh; want "good start: written" $(sum) $armed
want "it says boot-recovery" "$(dd if=$T/dev/a bs=13 count=1 2>/dev/null)" boot-recovery
sh $T/new.sh; want "a second time changes nothing" $(sum) $armed
want "the rest of misc is untouched" "$(dd if=$T/dev/a bs=1 skip=16384 count=9 2>/dev/null)" "old order"
fresh; echo other > $T/dev/b; sh $T/new.sh; want "another image in recovery: not written" $(sum) $empty
fresh; rm $T/cache/boot-menu-on; sh $T/new.sh; want "menu switched off: not written" $(sum) $empty
fresh; rm $T/cache/boot-menu-image; sh $T/new.sh; want "image never asked: not written" $(sum) $empty
fresh; printf 'boot-fastboot' | dd of=$T/dev/a conv=notrunc 2>/dev/null; a=$(sum); sh $T/new.sh; want "somebody else's order: left alone" $(sum) $a
exit $bad
