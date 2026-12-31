// SPDX-License-Identifier: Apache-2.0
//! What is remembered of each document: one small text file in `$NOMAD_STATE/reader/`, named
//! after the document's path (a number made from it), a `name=value` on each line.
//!
//!     path=PATH           the document, for a person who looks into the folder
//!     place=PART ITEM     where reading stopped: a PDF's page (from 0) and 0, or an EPUB's
//!                         chapter and the number of the first thing on the page in its text
//!     half_points=21 ...  how its pages are set (`style`); older files have size=0..3 instead
//!     mark=PART ITEM      a bookmark; one line for each
//!     seen=...            the last message of another device that was seen (`sync`)
//!
//! Beside them `style.txt` has how pages were set last, in whichever document: one that has not
//! been opened before begins with that.

use crate::style::{Set, Style};
use std::{fs, path::{Path, PathBuf}};

/// A place in a document, see above.
pub type Place = (usize, usize);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub place: Place,
    pub style: Style,
    pub marks: Vec<Place>,
    pub seen: String,
}

const STYLE: &str = "style.txt";

/// The file that remembers `document`. The name is the FNV-1a number of the path: the same on
/// every run, which the standard library's hasher does not promise.
fn file(folder: &Path, document: &Path) -> PathBuf {
    let number = document.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ *byte as u64).wrapping_mul(0x0100_0000_01b3));
    folder.join(format!("{number:016x}.txt"))
}

pub fn load(folder: &Path, document: &Path) -> Kept {
    let mut kept = Kept::default();
    for (name, value) in fs::read_to_string(folder.join(STYLE)).unwrap_or_default().lines().filter_map(|line| line.split_once('=')) {
        kept.style.read(name, value);
    }
    let place = |value: &str| value.split_once(' ').and_then(|(part, item)| Some((part.parse().ok()?, item.parse().ok()?)));
    for (name, value) in fs::read_to_string(file(folder, document)).unwrap_or_default().lines().filter_map(|line| line.split_once('=')) {
        match name {
            "place" => kept.place = place(value).unwrap_or_default(),
            // The four sizes there once were: 9, 10.5, 12 and 14 point.
            "size" => kept.style = kept.style.with(Set::Size, [18, 21, 24, 28][value.parse().unwrap_or(1).min(3)]),
            "mark" => kept.marks.extend(place(value)),
            "seen" => kept.seen = value.to_string(),
            name => kept.style.read(name, value),
        }
    }
    kept
}

/// Writes it beside and renames (`replace`), so that a tablet switched off in the middle keeps the old file.
pub fn save(folder: &Path, document: &Path, kept: &Kept) -> std::io::Result<()> {
    let mut text = format!("path={}\nplace={} {}\n{}", document.display(), kept.place.0, kept.place.1, kept.style.lines());
    kept.marks.iter().for_each(|mark| text += &format!("mark={} {}\n", mark.0, mark.1));
    if !kept.seen.is_empty() {
        text += &format!("seen={}\n", kept.seen);
    }
    replace(&file(folder, document), &text)
}

/// Keeps `style` for the documents that are opened for the first time from now on.
pub fn keep(folder: &Path, style: &Style) -> std::io::Result<()> {
    replace(&folder.join(STYLE), &style.lines())
}

fn replace(file: &Path, text: &str) -> std::io::Result<()> {
    fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
    let beside = file.with_extension("new");
    fs::write(&beside, text)?;
    fs::rename(beside, file)
}
