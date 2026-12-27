// SPDX-License-Identifier: Apache-2.0
//! What is remembered of each document: one small text file in `$NOMAD_STATE/reader/`, named
//! after the document's path (a number made from it), a `name=value` on each line.
//!
//!     path=PATH           the document, for a person who looks into the folder
//!     place=PART ITEM     where reading stopped: a PDF's page (from 0) and 0, or an EPUB's
//!                         chapter and the number of the first thing on the page in its text
//!     size=0..3           the EPUB's text size
//!     mark=PART ITEM      a bookmark; one line for each

use std::{fs, path::{Path, PathBuf}};

/// A place in a document, see above.
pub type Place = (usize, usize);

#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub place: Place,
    pub size: usize,
    pub marks: Vec<Place>,
}

impl Default for Kept {
    fn default() -> Self {
        Self { place: (0, 0), size: 1, marks: Vec::new() }
    }
}

/// The file that remembers `document`. The name is the FNV-1a number of the path: the same on
/// every run, which the standard library's hasher does not promise.
fn file(folder: &Path, document: &Path) -> PathBuf {
    let number = document.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| (hash ^ *byte as u64).wrapping_mul(0x0100_0000_01b3));
    folder.join(format!("{number:016x}.txt"))
}

pub fn load(folder: &Path, document: &Path) -> Kept {
    let mut kept = Kept::default();
    let place = |value: &str| value.split_once(' ').and_then(|(part, item)| Some((part.parse().ok()?, item.parse().ok()?)));
    for (name, value) in fs::read_to_string(file(folder, document)).unwrap_or_default().lines().filter_map(|line| line.split_once('=')) {
        match name {
            "place" => kept.place = place(value).unwrap_or_default(),
            "size" => kept.size = value.parse().unwrap_or(1).min(3),
            "mark" => kept.marks.extend(place(value)),
            _ => {}
        }
    }
    kept
}

/// Writes it beside and renames, so that a tablet switched off in the middle keeps the old file.
pub fn save(folder: &Path, document: &Path, kept: &Kept) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    let mut text = format!("path={}\nplace={} {}\nsize={}\n", document.display(), kept.place.0, kept.place.1, kept.size);
    kept.marks.iter().for_each(|mark| text += &format!("mark={} {}\n", mark.0, mark.1));
    let (file, beside) = (file(folder, document), file(folder, document).with_extension("new"));
    fs::write(&beside, text)?;
    fs::rename(beside, file)
}
