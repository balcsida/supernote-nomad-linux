#!/usr/bin/env python3
"""pins.py DTS NODE -> the node's rockchip,pins as device-tree source lines. DTS = decompiled vendor tree (dtc -O dts)."""
import re, sys
t = open(sys.argv[1]).read()
names = {}                      # phandle -> node name
for m in re.finditer(r"\n\s*([\w,@-]+) \{((?:(?!\n\s*[\w,@-]+ \{)[^}])*?)phandle = <(0x[0-9a-f]+)>", t):
    names[int(m.group(3), 16)] = m.group(1)
body = re.search(r"\n\s*%s \{\s*rockchip,pins = <([^>]*)>" % re.escape(sys.argv[2]), t).group(1)
vals = [int(v, 16) for v in body.split()]
assert len(vals) % 4 == 0, len(vals)
for b, p, f, cfg in zip(*[iter(vals)] * 4):
    assert names[cfg].startswith("pcfg"), names[cfg]
    print("\t\t\t\t<%d RK_P%s%d %d &%s>," % (b, "ABCD"[p // 8], p % 8, f, names[cfg].replace("-", "_")))
