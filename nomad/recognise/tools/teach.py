# /// script
# requires-python = ">=3.10"
# dependencies = ["torch", "onnx", "onnx2torch", "numpy"]
# ///
"""teach.py TODOS MODEL OUT: teaches the reader one person's handwriting, on their own computer.

TODOS is a copy of the planner's to-dos from the tablet (.ics files, in any folders): those written by hand
whose text the person has typed or put right are what it learns from. MODEL is the folder with the reader's
model.onnx, letters.txt and words.tsv. Every fifth line is kept back and never learnt from; the new model is
written to OUT only if the reader reads those lines better with it than with MODEL. Nothing leaves the computer.

    uv run nomad/recognise/tools/teach.py todos nomad/recognise/model out      (README.md says the rest)
"""
import os, random, re, shutil, struct, subprocess, sys, tempfile

LEAST = 40                                   # fewer lines than this made the reader worse as often as better
here = os.path.dirname(os.path.abspath(__file__))


def todo(path):
    """Text and strokes of a to-do to learn from, or in a few words why it is none."""
    lines = re.sub(r"\r?\n[ \t]", "", open(path, encoding="utf8", errors="replace").read()).splitlines()
    if "BEGIN:VTODO" not in lines: return "not a to-do"
    prop = {l.split(":", 1)[0].split(";")[0]: l.split(":", 1)[1] for l in lines if ":" in l}
    text = re.sub(r"\\(.)", lambda m: " " if m[1] in "nN" else m[1], prop.get("SUMMARY", ""))
    text, ink = " ".join(text.split()), prop.get("X-NOMAD-INK", "")
    if not ink: return "no pen strokes (typed, or from a page)"
    if "X-NOMAD-READ" in prop: return "the text is still the reader's own: put it right on the tablet"
    if not text: return "no text"
    return text, ink.replace("/", ";").replace(":", ",")


def todos(folder):
    """Text and strokes of the to-dos that were written by hand and whose text is the person's own."""
    paths = sorted(os.path.join(d, f) for d, _, fs in os.walk(folder) for f in fs if f.endswith(".ics"))
    return [found for found in map(todo, paths) if not isinstance(found, str)]


def tool(*args, lines):
    if not lines: return []
    return subprocess.run(["cargo", "run", "-q", "--release", "--example", "teach", "--", *args], cwd=os.path.dirname(here),
                          input="\n".join(lines) + "\n", capture_output=True, text=True, check=True).stdout.splitlines()


def distance(a, b):
    row = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        new = [i]
        for j, y in enumerate(b, 1): new.append(min(row[j] + 1, new[-1] + 1, row[j - 1] + (x != y)))
        row = new
    return row[-1]


def wrong(model, kept):
    """Wrong letters in a hundred, when the reader reads the lines that were kept back."""
    read = tool("read", model, lines=[ink for _, ink in kept])
    return 100 * sum(distance(text, " ".join(got.split())) for (text, _), got in zip(kept, read)) / sum(len(text) for text, _ in kept)


def trainable(path):
    """The ONNX file as a PyTorch model, and where each of its weights is in the file."""
    model = onnx.load(path)
    shape = {i.name: list(i.dims) for i in model.graph.initializer}
    for node in model.graph.node:                  # onnx2torch wants the padding spelt out
        a = {x.name: x for x in node.attribute}
        if "auto_pad" in a and a["auto_pad"].s in (b"SAME_UPPER", b"SAME_LOWER"):
            kernel = list(a["kernel_shape"].ints) if "kernel_shape" in a else shape[node.input[1]][2:]
            assert all(s == 1 for s in (a["strides"].ints if "strides" in a else [1])), "padding of a stride"
            low = [(k - 1) // 2 for k in kernel]
            for name in ("auto_pad", "pads"):
                if name in a: node.attribute.remove(a[name])
            node.attribute.append(helper.make_attribute("pads", low + [k - 1 - l for k, l in zip(kernel, low)]))
        elif "auto_pad" in a: node.attribute.remove(a["auto_pad"])
    net = onnx2torch.convert(model).eval()
    for module in net.modules():                   # the matrices of the last part come as constants: they learn too
        for name, value in list(module._buffers.items()):
            if value is not None and value.dtype == torch.float32 and value.ndim == 2 and min(value.shape) > 1:
                del module._buffers[name]; module.register_parameter(name, torch.nn.Parameter(value.clone()))
    arrays = {i.name: numpy_helper.to_array(i) for i in model.graph.initializer}
    where = []
    for weight in net.parameters():
        a = weight.detach().numpy()
        found = [(name, turned) for name, x in arrays.items() for turned in (False, True)
                 if x.dtype == np.float32 and (x.T if turned else x).shape == a.shape and np.array_equal(x.T if turned else x, a)]
        weight.requires_grad_(bool(found) and a.size > 1)
        if found and a.size > 1: where.append((weight, found))
    return model, net, where


def main():
    if len(sys.argv) != 4: sys.exit(__doc__)
    global np, onnx, onnx2torch, torch, helper, numpy_helper       # here, so that `companion check` can count lines without PyTorch
    import numpy as np, onnx, onnx2torch, torch
    from onnx import helper, numpy_helper
    folder, base, out = sys.argv[1:]
    rng = random.Random(1)
    both = todos(folder)
    with tempfile.TemporaryDirectory() as tmp:
        # One line of writing each: of a to-do with several, nobody knows which words are on which.
        counts = tool("draw", os.path.join(tmp, "one"), lines=[f"2\t1.2\t{ink}" for _, ink in both])
        both = [line for line, count in zip(both, counts) if count == "1"]
        rng.shuffle(both)
        kept, learnt = both[::5], [line for n, line in enumerate(both) if n % 5]
        print(f"{len(both)} lines of handwriting with the person's own text: {len(learnt)} to learn from, {len(kept)} kept back")
        if len(both) < LEAST: sys.exit(f"That is too few: {LEAST} at the least, 150 and more are better.")
        letters = [c for c in open(os.path.join(base, "letters.txt"), encoding="utf8").read().split("\n") if c] + [" "]
        number = {c: n + 1 for n, c in enumerate(letters)}
        # Each line twelve times: as the reader draws it, and with another pen, stretch, slant and slope.
        rows, labels = [], []
        for text, ink in learnt:
            strokes = [[tuple(map(float, p.split(","))) for p in s.split(" ")] for s in ink.split(";")]
            for n in range(12):
                slant, slope = (rng.uniform(-.18, .18), rng.uniform(-.02, .02)) if n else (0, 0)
                moved = ";".join(" ".join(f"{x - slant * y:.1f},{y + slope * x:.1f}" for x, y in s) for s in strokes)
                rows.append(f"{rng.uniform(1.6, 3) if n else 2:.2f}\t{rng.uniform(1, 1.45) if n else 1.2:.2f}\t{moved}")
                labels.append([number[c] for c in text if c in number])
        tool("draw", os.path.join(tmp, "all"), lines=rows)
        data, pictures, at = open(os.path.join(tmp, "all"), "rb").read(), [], 0
        while at < len(data):
            width, = struct.unpack_from("<I", data, at)
            pictures.append(np.frombuffer(data, np.uint8, 48 * width, at + 4).reshape(48, width) / 127.5 - 1); at += 4 + 48 * width
        model, net, where = trainable(os.path.join(base, "model.onnx"))
        weights = [weight for weight, _ in where]
        steps, batch, rate = max(100, len(pictures) // 6), 12, 1e-4
        optimiser, loss_of, order = torch.optim.AdamW(weights, lr=rate, weight_decay=0), torch.nn.CTCLoss(zero_infinity=True), []
        for step in range(steps):
            for group in optimiser.param_groups: group["lr"] = rate * min(1, (step + 1) / 20) * (.5 + .5 * np.cos(np.pi * step / steps))
            if len(order) < batch: order += rng.sample(range(len(pictures)), len(pictures))
            pick = [order.pop() for _ in range(batch)]
            x = np.ones((batch, 3, 48, max(pictures[n].shape[1] for n in pick) + 16), "f4")
            for row, n in enumerate(pick): x[row, :, :, :pictures[n].shape[1]] = pictures[n]
            said = torch.log(net(torch.tensor(x)) + 1e-8)
            frames = [min(said.shape[1], pictures[n].shape[1] // 8 + 1) for n in pick]
            loss = loss_of(said.transpose(0, 1), torch.tensor([c for n in pick for c in labels[n]]), torch.tensor(frames), torch.tensor([len(labels[n]) for n in pick]))
            optimiser.zero_grad(); loss.backward(); torch.nn.utils.clip_grad_norm_(weights, 1.); optimiser.step()
            if step % 50 == 49: print(f"  step {step + 1} of {steps}", flush=True)
        # The new weights, and halfway between them and the old ones, which forgets less.
        old = {i.name: numpy_helper.to_array(i).copy() for i in model.graph.initializer}
        tried = {"before": wrong(os.path.abspath(base), kept)}
        for name, share in (("new", 1.), ("halfway", .5)):
            at = {i.name: i for i in model.graph.initializer}
            for weight, found in where:
                a = weight.detach().numpy()
                for place, turned in found:
                    now = a.T if turned else a
                    at[place].CopyFrom(numpy_helper.from_array((share * now + (1 - share) * old[place]).astype("f4"), place))
            made = os.path.join(tmp, name); os.makedirs(made)
            onnx.save(model, os.path.join(made, "model.onnx"))
            for file in ("letters.txt", "words.tsv"): shutil.copy(os.path.join(base, file), made)
            tried[name] = wrong(made, kept)
        print("wrong letters in a hundred, in the lines kept back: " + ", ".join(f"{name} {value:.1f}" for name, value in tried.items()))
        best = min(tried, key=tried.get)
        if best == "before": sys.exit("The reader did not get better: nothing written. More lines may help.")
        shutil.copytree(os.path.join(tmp, best), out, dirs_exist_ok=True)
        print(f"The model '{best}' is in {out}.")


if __name__ == "__main__":
    main()
