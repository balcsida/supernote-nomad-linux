// SPDX-License-Identifier: Apache-2.0
//! Small pictures of first pages. `notes thumb` and `reader thumb` make them (PPM files); they
//! are kept in `.thumbs` of the files folder under a name made from the file's path, size and
//! time of change, so a file that changed gets a new one. Before a picture is drawn it is
//! reduced to the four greys the panel shows quickly.

use std::{fs, path::Path, time::SystemTime};
use ui::{Canvas, Rect};

/// The largest a picture is asked for: a page upright is 258 x 344 in it.
pub const BOX: (i32, i32) = (344, 344);
/// How much the pictures may take together: storage is small.
pub const ROOM: u64 = 20 << 20;

/// A picture in the four greys (0x00, 0x55, 0xaa, 0xff), a byte a pixel.
#[derive(Clone, Debug, PartialEq)]
pub struct Thumb {
    pub w: i32,
    pub h: i32,
    pub grey: Vec<u8>,
}

/// The same for the same text on every run (FNV-1a); the standard library's does not promise that.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

/// What the names of all pictures of the file at `path` (below the files folder) start with.
pub fn prefix(path: &str) -> String {
    format!("{:016x}-", hash(path))
}

// shortcut: the time of change is in whole seconds; a file changed twice in one second without
// changing its size keeps the first picture.
pub fn name(path: &str, size: u64, changed: i64) -> String {
    format!("{}{size}-{changed}.ppm", prefix(path))
}

/// The nearest of the four greys, leaning to the dark: a thin pen line that came out pale
/// when the page was made small is still seen, and paper that is nearly white stays white.
pub fn four(light: u32) -> u8 {
    match light {
        0..=71 => 0x00,
        72..=159 => 0x55,
        160..=231 => 0xaa,
        _ => 0xff,
    }
}

/// Reads a binary PPM no larger than `BOX`: "P6", width, height and 255 with white space
/// between, one white space, then three bytes a pixel.
pub fn parse(file: &[u8]) -> Option<Thumb> {
    let mut rest = file;
    let mut word = || {
        let start = rest.iter().position(|byte| !byte.is_ascii_whitespace())?;
        let end = start + rest[start..].iter().position(|byte| byte.is_ascii_whitespace())?;
        let word = std::str::from_utf8(&rest[start..end]).ok()?;
        rest = &rest[end + 1..];
        Some(word)
    };
    let kind = word()?;
    let (w, h, most) = (word()?.parse::<i32>().ok()?, word()?.parse::<i32>().ok()?, word()?);
    if kind != "P6" || most != "255" || w < 1 || h < 1 || w > BOX.0 || h > BOX.1 || rest.len() < (w * h * 3) as usize {
        return None;
    }
    let grey = rest.as_chunks::<3>().0.iter().take((w * h) as usize).map(|rgb| four((rgb[0] as u32 * 299 + rgb[1] as u32 * 587 + rgb[2] as u32 * 114) / 1000)).collect();
    Some(Thumb { w, h, grey })
}

pub fn read(file: &Path) -> Option<Thumb> {
    parse(&fs::read(file).ok()?)
}

impl Thumb {
    /// The picture made smaller until it is inside `w` x `h`, in its proportions; as it is if
    /// it is already.
    pub fn fit(&self, w: i32, h: i32) -> Thumb {
        if self.w <= w && self.h <= h {
            return self.clone();
        }
        let (nw, nh) = if self.w * h > self.h * w { (w, (self.h * w / self.w).max(1)) } else { ((self.w * h / self.h).max(1), h) };
        let mut grey = Vec::with_capacity((nw * nh) as usize);
        for y in 0..nh {
            for x in 0..nw {
                // The mean of what falls on this pixel, then to the four greys again.
                let (left, top) = (x * self.w / nw, y * self.h / nh);
                let (right, bottom) = (((x + 1) * self.w / nw).max(left + 1), ((y + 1) * self.h / nh).max(top + 1));
                let sum: u32 = (top..bottom).flat_map(|row| (left..right).map(move |column| (row * self.w + column) as usize)).map(|at| self.grey[at] as u32).sum();
                grey.push(four(sum / ((right - left) * (bottom - top)) as u32));
            }
        }
        Thumb { w: nw, h: nh, grey }
    }

    /// Draws it with its top left corner at (`x`, `y`).
    pub fn draw(&self, canvas: &mut Canvas, x: i32, y: i32) {
        for (row, line) in self.grey.chunks_exact(self.w as usize).enumerate() {
            let mut from = 0;
            while from < line.len() {
                let run = line[from..].iter().take_while(|grey| **grey == line[from]).count();
                canvas.fill(Rect::new(x + from as i32, y + row as i32, run as i32, 1), line[from] as u32 * 0x01_0101);
                from += run;
            }
        }
    }
}

/// Removes the pictures in `folder` of the file at `path`, all but the one called `keep`.
pub fn forget(folder: &Path, path: &str, keep: Option<&str>) {
    // Never through a link put in the folder's place.
    if !fs::symlink_metadata(folder).is_ok_and(|about| about.is_dir()) {
        return;
    }
    let prefix = prefix(path);
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        if file.file_name().to_str().is_some_and(|name| name.starts_with(&prefix) && Some(name) != keep) {
            let _ = fs::remove_file(file.path());
        }
    }
}

/// Removes the oldest pictures in `folder` until the rest takes no more than `room` bytes.
pub fn trim(folder: &Path, room: u64) {
    let about = |file: fs::DirEntry| file.metadata().ok().map(|about| (about.modified().unwrap_or(SystemTime::UNIX_EPOCH), about.len(), file.path()));
    let mut files: Vec<_> = fs::read_dir(folder).into_iter().flatten().flatten().filter_map(about).collect();
    files.sort();
    let mut total: u64 = files.iter().map(|file| file.1).sum();
    for (_, size, file) in files {
        if total <= room {
            return;
        }
        if fs::remove_file(file).is_ok() {
            total -= size;
        }
    }
}
