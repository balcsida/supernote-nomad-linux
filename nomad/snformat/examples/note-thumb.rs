// SPDX-License-Identifier: Apache-2.0
//! `note-thumb FILE OUT WIDTH HEIGHT`: the first page of a Supernote notebook as a small
//! picture (a binary PPM), as `notes thumb` writes one. The Rust side of the comparison with
//! the Blood port in `nomad/note-thumb`: the same reading, the same picture, the same file.

use std::{env, fs, process::ExitCode};

fn thumb(file: &str, out: &str, width: usize, height: usize) -> Result<(), String> {
    let notebook = snformat::Notebook::read(&fs::read(file).map_err(|e| format!("{file}: {e}"))?)?;
    let greys = notebook.picture(0).ok_or("no first page to draw")?;
    let (w, h) = notebook.page_size(0);
    // What follows is `App::thumb` of `nomad/notes`.
    let wide = width.min(height * w / h).clamp(1, w);
    let high = (wide * h / w).max(1);
    let mut picture = format!("P6\n{wide} {high}\n255\n").into_bytes();
    for y in 0..high {
        for x in 0..wide {
            // The mean of the pixels that become this one, so that thin lines stay as grey.
            let (left, right, top, bottom) = (x * w / wide, ((x + 1) * w / wide).max(x * w / wide + 1), y * h / high, ((y + 1) * h / high).max(y * h / high + 1));
            let sum: usize = (top..bottom).map(|row| greys[row * w + left..row * w + right].iter().map(|&grey| grey as usize).sum::<usize>()).sum();
            picture.extend([(sum / ((right - left) * (bottom - top))) as u8; 3]);
        }
    }
    // By way of a second file: OUT is whole or not there.
    let part = format!("{out}.part");
    fs::write(&part, picture).and_then(|()| fs::rename(&part, out)).inspect_err(|_| drop(fs::remove_file(&part))).map_err(|e| format!("{out}: {e}"))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let size = |pixels: &String| pixels.parse::<usize>().ok().filter(|pixels| (1..=16384).contains(pixels));
    let done = match &args[..] {
        [file, out, width, height] => match (size(width), size(height)) {
            (Some(width), Some(height)) => thumb(file, out, width, height),
            _ => Err("WIDTH and HEIGHT are numbers of pixels".into()),
        },
        _ => Err("usage: note-thumb FILE OUT WIDTH HEIGHT".into()),
    };
    done.map_or_else(|error| (eprintln!("note-thumb: {error}"), ExitCode::FAILURE).1, |()| ExitCode::SUCCESS)
}
