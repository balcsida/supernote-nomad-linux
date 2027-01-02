# recognise

Pen strokes of a page in, words out: each with its place, its strokes and up to five readings.
Lines and words are found here too. Everything runs offline on the CPU, in Rust.

```rust
let reader = recognise::Reader::new(model, &letters, &words, 4, |c| c.is_ascii() || "áéíóöőúüűÁÉÍÓÖŐÚÜŰ".contains(c))?;
for line in reader.page(&strokes)? {          // strokes: &[&[(f32, f32)]], page pixels, in the order they were written
    for word in line { println!("{:?} {:?}", word.area, word.readings) }
}
```

Search should look through all readings, without case and accents. For text take the first reading.
For a background job call `Reader::new` from a thread that already has a low priority: the model's threads take it over.

Three files are needed besides the crate (other people's work, see NOTICE): `model/model.onnx`, `letters.txt`, `words.tsv`,
64 MB together. They are too large for the tablet's start image and its cache partition:
`sh dev/to-tablet.sh nomad/recognise/model /var/lib/nomad/recognise` puts them on the data partition, where `notes` looks
(`NOMAD_READER` names another folder; a model in `/cache/mainline/recognise` is still read where there is none).
The model is PP-OCRv6 medium. The small one (12 MB, a fifth of the time) was here before: it read joined-up everyday
handwriting clearly worse, a capital H as "Sl" for one.

Tests: `cargo test`; with the model `RECOGNISE_MODEL=$PWD/model cargo test --release`.
How well it reads: on neat public English test lines about one letter in twelve is wrong. On everyday handwriting it is clearly worse,
so take it as search help and a draft, not as a transcript. Hungarian was only tested on lines put together from single letters.

## Teaching it your handwriting

The planner keeps the pen strokes of every to-do that is written by hand, and the reader's text beside them. A text that
you typed or put right is what the reader should have read. `tools/teach.py` learns from those pairs on your own
computer; nothing is sent anywhere.

`companion/companion.py` ([its commands](../../companion/README.md)) does the steps over the USB cable: `fetch todos`
copies the planner's to-dos to the computer, `check todos` says how many can be learnt from, `teach todos out` runs
`tools/teach.py` (Python with PyTorch; several minutes on a laptop's processor, no graphics card needed), and
`put out` copies the new model to the tablet, if there is one.

It takes only to-dos of one line of writing, keeps every fifth back, and writes a model only if the reader reads the
lines kept back better with it. It wants 40 lines at the least; plan for 150 and more, with the accented letters you use.

What to expect, measured on a PC with 60 lines each: on real English handwriting of eight people the wrong letters went
from 10.0 % to 8.1 %, and one of the eight got worse, which is what the lines kept back are for. On Hungarian to-dos put
together from single letters of eight people they went from 15.4 % to 5.7 %; real writing will gain less.
