//! What `tools/teach.py` needs of the reader itself, so that it learns from the very pictures
//! the tablet makes and is judged by the very reader the tablet runs. Lines of writing come on
//! the input, one a line: strokes with `;` between them, each `x,y x,y ...`.
//!
//!     teach draw OUT     before the strokes, with tabs: pen width and stretch. Writes each
//!                        line's picture to OUT (its width as four bytes, then 48 rows of it,
//!                        255 is paper) and prints how many lines of writing it found in it
//!     teach read MODEL   prints what the reader with the model in the folder MODEL reads
use recognise::{lines, picture, Points, Reader};
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let input = std::io::read_to_string(std::io::stdin())?;
    let strokes = |text: &str| -> Vec<Vec<(f32, f32)>> {
        let point = |point: &str| point.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
        text.split(';').map(|stroke| stroke.split(' ').filter_map(point).collect()).filter(|stroke: &Vec<_>| !stroke.is_empty()).collect()
    };
    match &args[..] {
        [what, out] if what == "draw" => {
            let mut out = std::io::BufWriter::new(std::fs::File::create(out)?);
            for line in input.lines() {
                let fields: Vec<&str> = line.split('\t').collect();
                let [pen, wide, ink] = fields[..] else { return Err("pen, stretch and strokes".into()) };
                let ink = strokes(ink);
                let ink: Vec<&Points> = ink.iter().map(|stroke| &stroke[..]).collect();
                let [_, top, _, bottom] = picture::bounds(ink.iter().copied()).ok_or("no strokes")?;
                // As `Reader::line` draws it.
                let drawn = picture::draw(&ink, 48, pen.parse()?, wide.parse()?, (0.4 * (bottom - top)).max(12.0)).ok_or("no picture")?;
                out.write_all(&(drawn.width as u32).to_le_bytes())?;
                out.write_all(&drawn.grey.iter().map(|grey| (grey * 255.0) as u8).collect::<Vec<_>>())?;
                println!("{}", lines::lines(&ink).len());
            }
        }
        [what, model] if what == "read" => {
            let file = |name: &str| std::fs::read(format!("{model}/{name}"));
            let text = |name: &str| file(name).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            // The letters that `notes` asks for.
            let reader = Reader::new(file("model.onnx")?, &text("letters.txt")?, &text("words.tsv")?, 2, |c| c.is_ascii() || "áéíóöőúüűÁÉÍÓÖŐÚÜŰ".contains(c))?;
            for line in input.lines() {
                let ink = strokes(line);
                let ink: Vec<&Points> = ink.iter().map(|stroke| &stroke[..]).collect();
                let read: Vec<String> = reader.page(&ink)?.iter().flatten().map(|word| word.readings[0].0.clone()).collect();
                println!("{}", read.join(" "));
            }
        }
        _ => return Err("usage: teach draw OUT | teach read MODEL".into()),
    }
    Ok(())
}
