"""trim.py <PP-OCRv6 dir> <out dir>: keeps only the Latin letters of the last layer, and makes an int8 copy.
Reads ONNX and yml only. Writes model.onnx, model-int8.onnx, letters.txt."""
import sys, os, re, onnx, numpy as np
from onnx import numpy_helper as nh
src, out = sys.argv[1:3]; os.makedirs(out, exist_ok=True)
letters = []
for l in open(f"{src}/inference.yml", encoding="utf8").read().split("character_dict:")[1].splitlines():
    l = l.lstrip()
    if not l.startswith("- "): continue
    l = l[2:]
    if l == "''''": l = "'"
    elif len(l) > 2 and l[0] in "'\"": l = l[1:-1].replace("\\\\", "\\").replace('\\"', '"')
    letters.append(l)
letters.append(" ")
keep = [n for n, c in enumerate(letters) if len(c) == 1 and (" " <= c <= "~" or c in "áéíóöőúüűÁÉÍÓÖŐÚÜŰäÄßàâçèêëîïôùûñÀÇÈÊ–—„”“’…€£§°×÷±→•")]
m = onnx.load(f"{src}/inference.onnx"); g = m.graph
init = {i.name: i for i in g.initializer}
last = [i for i in g.initializer if len(letters) + 1 in i.dims]
assert sorted(len(i.dims) for i in last) == [1, 2], [(i.name, list(i.dims)) for i in last]
cols = np.array([0] + [n + 1 for n in keep])
for i in last: i.CopyFrom(nh.from_array(nh.to_array(i)[..., cols].copy(), i.name))
for o in g.output:
    d = o.type.tensor_type.shape.dim
    if d and d[-1].dim_value: d[-1].dim_value = len(cols)
del g.value_info[:]
onnx.checker.check_model(m)
onnx.save(m, f"{out}/model.onnx")
open(f"{out}/letters.txt", "w", encoding="utf8").write("\n".join(letters[n] for n in keep if letters[n] != " ") + "\n")
from onnxruntime.quantization import quantize_dynamic, QuantType
quantize_dynamic(f"{out}/model.onnx", f"{out}/model-int8.onnx", weight_type=QuantType.QInt8, per_channel=True)
print(out, len(letters), "->", len(keep), {f: os.path.getsize(f"{out}/{f}") for f in os.listdir(out)})
