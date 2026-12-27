"""words.py <hun.tsv.bz2> <eng.tsv.bz2> <uji-hu.jsonl> <out>: word list with counts per million for reading, English and
Hungarian equally heavy. Test sentences are left out of the counts. Source: Tatoeba, CC BY 2.0 FR."""
import sys, bz2, re, collections, json
test = {json.loads(l)["text"] for l in open(sys.argv[3], encoding="utf8")}
out = collections.Counter()
for path in sys.argv[1:3]:
    n = collections.Counter()
    for r in bz2.open(path, "rt", encoding="utf8"):
        t = r.rstrip("\n").split("\t")[2]
        if t not in test: n.update(re.findall(r"[^\W\d_]+(?:'[^\W\d_]+)?", t.lower()))
    all_ = sum(n.values())
    for w, c in n.items():
        if c > 1 and re.fullmatch(r"[a-záéíóöőúüű']+", w): out[w] += c * 1e6 / all_
rows = sorted(out.items())
open(sys.argv[4], "w", encoding="utf8").write("".join(f"{w}\t{c:.2g}\n" for w, c in rows))
print(len(rows), "words")
