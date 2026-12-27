#!/usr/bin/env python3
"""fdtsum.py DTB [PATH-SUBSTRING ...]: compact view of a device tree's enabled nodes (those whose path contains one of the substrings).
Cells are printed in hex; values that are a phandle are followed by the node they point to."""
import struct, sys

d = open(sys.argv[1], "rb").read()
magic, total, off_struct, off_strings = struct.unpack(">4I", d[:16])
assert magic == 0xd00dfeed
nodes, path, p = {}, [], off_struct          # path -> {prop: bytes}
while True:
    tok, = struct.unpack_from(">I", d, p); p += 4
    if tok == 1:                              # begin node
        e = d.index(b"\0", p); path.append(d[p:e].decode()); p = (e + 4) & ~3
        nodes["/".join(path) or "/"] = {}
    elif tok == 2: path.pop()
    elif tok == 3:
        ln, no = struct.unpack_from(">2I", d, p); p += 8
        name = d[off_strings + no:d.index(b"\0", off_strings + no)].decode()
        nodes["/".join(path) or "/"][name] = d[p:p + ln]; p = (p + ln + 3) & ~3
    elif tok == 9: break
ph = {struct.unpack(">I", v["phandle"])[0]: k for k, v in nodes.items() if "phandle" in v}

def show(v):
    if v and v[-1:] == b"\0" and all(32 <= c < 127 or c == 0 for c in v) and v[0] != 0:
        return " ".join('"%s"' % s for s in v[:-1].decode().split("\0"))
    if len(v) % 4 == 0 and v:
        out = []
        for (c,) in struct.iter_unpack(">I", v):
            out.append("%x" % c + ("<%s>" % ph[c].rsplit("/", 1)[-1] if c in ph and c > 0x20 else ""))
        return "<" + " ".join(out) + ">"
    return v.hex() or "true"

def disabled(path):
    parts = path.split("/")
    return any(nodes.get("/".join(parts[:i]) or "/", {}).get("status", b"okay\0") == b"disabled\0" for i in range(1, len(parts) + 1))

for k, props in nodes.items():
    if disabled(k) or not any(s in k for s in sys.argv[2:] or [""]):
        continue
    print(k)
    for n, v in props.items():
        if n not in ("phandle", "linux,phandle", "name"):
            print("    %s = %s" % (n, show(v)[:230]))
