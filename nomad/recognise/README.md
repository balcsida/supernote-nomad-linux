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
14 MB together. They are too large for the tablet's start image: `sh dev/to-tablet.sh nomad/recognise/model recognise` puts them on its cache partition,
`/cache/mainline/recognise`, where `notes` looks (`NOMAD_READER` names another folder).

Tests: `cargo test`; with the model `RECOGNISE_MODEL=$PWD/model cargo test --release`.
How well it reads: on neat public English test lines about one letter in twelve is wrong. On everyday handwriting it is clearly worse,
so take it as search help and a draft, not as a transcript. Hungarian was only tested on lines put together from single letters.
