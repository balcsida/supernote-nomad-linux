#!/usr/bin/env python3
"""Reference decode of a PVI .wbf file for the test in nomad/ebc-rs/wbf.rs, done with hrdl's decoder (tools/hrdl).

usage: python3 -I tools/wbf-expected.py FILE.wbf OUT   then   WBF_FILE=FILE.wbf WBF_EXPECTED=OUT ./wbf-test
OUT: for each mode and temperature range a little-endian u32 phase count, then 16 u32 per phase: word [next],
code of previous level p in bits 2p+1:2p (the Rockchip EBC lookup table format).
"""
import contextlib, io, os, struct, sys
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "hrdl"))
import numpy as np
from read_file import waveform_file

wf = waveform_file(sys.argv[1])
with contextlib.redirect_stdout(io.StringIO()):       # the decoder prints its offsets
    header = wf.header()
    temps = header["temperatures"][:header["temp_range_count"]]
    out = bytearray()
    for mode in range(header["mode_count"]):
        for temp in temps:
            codes = np.array(wf.get_lut(mode, temp), dtype=np.uint32).reshape(-1, 32, 32)   # [phase, next, prev]
            codes = codes[:, ::2, ::2]                                                      # the 16 real grey levels
            words = (codes << (2 * np.arange(16, dtype=np.uint32))).sum(axis=2, dtype=np.uint32)
            out += struct.pack("<I", len(words)) + words.astype("<u4").tobytes()
open(sys.argv[2], "wb").write(out)
