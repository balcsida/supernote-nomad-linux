// SPDX-License-Identifier: Apache-2.0
//! Letters and icons, from outlines, in black and white.
//!
//! The typeface is Atkinson Hyperlegible Next, regular and bold (SIL Open Font License 1.1, see
//! `font/AtkinsonHyperlegibleNext-OFL.txt`): made to stay readable at low contrast, with sturdy
//! strokes that e-ink does not thin out. The icons are Phosphor's (see [`crate::icon`]).
//!
//! E-ink: the screen driver shows black and white at once and drives greys in a second pass, which
//! touches only the pixels that are to be grey. So greys are left to pictures, and a screen
//! without one needs no second pass. A canvas that is set to `smooth` (the reader's "Font
//! smoothing") gives letters grey edges, and only in the two greys between that the panel's quick
//! four-grey waveform has (0x55 and 0xaa).

use crate::{icon, kit::PALE, Canvas, Rect, BLACK, WHITE};
use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Regular,
    Bold,
    Icon,
    /// Only with the feature `italic`: the font file is 70 KB in every program that has it.
    #[cfg(feature = "italic")]
    Italic,
}

/// A face at a size: `px` is the height of the typeface's own square, as in print.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Type {
    pub face: Face,
    pub px: i32,
}

/// The sizes the programs share. At the panel's 300 dots an inch, 46 is about 11 point.
pub const TITLE: Type = Type { face: Face::Bold, px: 54 };
pub const BODY: Type = Type { face: Face::Regular, px: 46 };
pub const STRONG: Type = Type { face: Face::Bold, px: 46 };
pub const SMALL: Type = Type { face: Face::Regular, px: 36 };
pub const HEAD: Type = Type { face: Face::Bold, px: 36 };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Centre,
    Right,
}

/// One letter drawn: how much of each pixel it covers, row after row.
struct Glyph {
    /// From the pen's place to the left edge, and from the baseline up to the top row.
    left: i32,
    top: i32,
    width: usize,
    advance: f32,
    cover: Vec<u8>,
}

/// Reads the font files now, each on a thread of its own, so that the first text need not wait
/// for them: a program calls this first thing, before it connects to the screen and reads its
/// own files. On the tablet the letters take 25 ms each and the icons our programs use 15 ms.
pub fn warm() {
    for face in [Face::Icon, Face::Regular, Face::Bold] {
        std::thread::spawn(move || font(face));
    }
}

fn font(face: Face) -> &'static Font {
    static FONTS: [OnceLock<Font>; 4] = [const { OnceLock::new() }; 4];
    FONTS[face as usize].get_or_init(|| {
        let file: &[u8] = match face {
            Face::Regular => include_bytes!("../font/AtkinsonHyperlegibleNext-Regular.ttf"),
            Face::Bold => include_bytes!("../font/AtkinsonHyperlegibleNext-Bold.ttf"),
            #[cfg(feature = "italic")]
            Face::Italic => include_bytes!("../font/AtkinsonHyperlegibleNext-Italic.ttf"),
            // Only the icons our programs name (`font/used-icons.sh` makes it): the whole font
            // takes 130 ms to read on the tablet, this one a tenth of that.
            Face::Icon => include_bytes!("../font/Phosphor-used.ttf"),
        };
        let font = Font::from_bytes(file, FontSettings::default()).expect("a font file of this crate");
        crate::mark(&format!("font {face:?} read"));
        font
    })
}

/// The whole icon font, for an icon that `font/used-icons.sh` did not find in the sources: it
/// works, and costs the program 130 ms once.
fn every_icon() -> &'static Font {
    static WHOLE: OnceLock<Font> = OnceLock::new();
    WHOLE.get_or_init(|| {
        assert!(std::env::var_os("NOMAD_ICONS_STRICT").is_none(), "an icon that is not in font/Phosphor-used.ttf: run font/used-icons.sh");
        crate::mark("the whole icon font is read");
        Font::from_bytes(include_bytes!("../font/Phosphor.ttf") as &[u8], FontSettings::default()).expect("a font file of this crate")
    })
}

/// Whether the typeface has `letter`; one it lacks is drawn as a question mark.
pub fn has(letter: char) -> bool {
    font(Face::Regular).lookup_glyph_index(letter) != 0
}

fn glyph(kind: Type, letter: char) -> Arc<Glyph> {
    static DRAWN: OnceLock<Mutex<HashMap<(Type, char), Arc<Glyph>>>> = OnceLock::new();
    let mut drawn = DRAWN.get_or_init(Default::default).lock().unwrap();
    drawn
        .entry((kind, letter))
        .or_insert_with(|| {
            let font = match font(kind.face) {
                quick if kind.face == Face::Icon && quick.lookup_glyph_index(letter) == 0 => every_icon(),
                font => font,
            };
            // shortcut: letters the typeface lacks (Greek, Cyrillic, Chinese) are question marks; add a second font file when a user's file names need one.
            let letter = if font.lookup_glyph_index(letter) == 0 { '?' } else { letter };
            let (metrics, cover) = font.rasterize(letter, kind.px as f32);
            Arc::new(Glyph { left: metrics.xmin, top: metrics.ymin + metrics.height as i32, width: metrics.width, advance: metrics.advance_width, cover })
        })
        .clone()
}

impl Type {
    /// How wide `text` is drawn.
    pub fn width(&self, text: &str) -> i32 {
        // shortcut: no kerning (the rasteriser reads only the old kern table, the typeface has the new one); a shaper such as rustybuzz if "To" and "AV" look loose.
        // The Latin letters' advances by themselves, NaN until asked for: a book asks a million times
        // when its pages are set, and looking each letter up in the drawn ones took most of that.
        // A list, not a map: a program has a handful of types, and finding one is half the work for a short word.
        static ADVANCES: Mutex<Vec<(Type, [f32; 0x180])>> = Mutex::new(Vec::new());
        let mut advances = ADVANCES.lock().unwrap();
        let at = advances.iter().position(|known| known.0 == *self).unwrap_or_else(|| {
            advances.push((*self, [f32::NAN; 0x180]));
            advances.len() - 1
        });
        let known = &mut advances[at].1;
        let mut advance = |letter: char| match known.get_mut(letter as usize) {
            Some(known) => {
                if known.is_nan() {
                    *known = glyph(*self, letter).advance;
                }
                *known
            }
            None => glyph(*self, letter).advance,
        };
        text.chars().map(&mut advance).sum::<f32>().ceil() as i32
    }

    /// The height of a capital letter: what lines of text are placed by.
    pub fn cap(&self) -> i32 {
        glyph(*self, 'H').top
    }

    /// From one line's capitals to the next line's, for running text.
    pub fn line(&self) -> i32 {
        self.px * 5 / 4
    }

    /// `text` in at most `room` pixels, with dots where it was cut.
    pub fn fit(&self, text: &str, room: i32) -> String {
        if self.width(text) <= room {
            return text.to_string();
        }
        let mut kept: String = text.to_string();
        while kept.pop().is_some() {
            let cut = format!("{}…", kept.trim_end());
            if self.width(&cut) <= room {
                return cut;
            }
        }
        String::new()
    }

    /// `text` broken into lines of at most `room` pixels, at spaces; a line break in it is kept.
    pub fn wrap(&self, text: &str, room: i32) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let mut line = String::new();
            for word in paragraph.split_whitespace() {
                let longer = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if self.width(&longer) > room && !line.is_empty() {
                    lines.push(core::mem::replace(&mut line, word.to_string()));
                } else {
                    line = longer;
                }
            }
            lines.push(line);
        }
        lines
    }
}

/// The nearest of the four greys the panel changes between quickly.
fn four(shade: u32) -> u32 {
    (shade + 42) / 85 * 85
}

/// What a pixel that is drawn in `colour` becomes.
pub(crate) fn ink(colour: u32, x: i32, y: i32) -> u32 {
    match colour {
        PALE if (x + y) % 2 == 0 => BLACK,
        PALE => WHITE,
        _ => colour & 0xff_ffff,
    }
}

/// Gives the letters and lines of a picture (rows of `width` greys) a hard edge: a tone beside
/// pure white or pure black becomes the nearer of the two. Tones among tones, which is what a
/// photograph has, stay, and so does every tone that `stays` names. Two rounds, because in the
/// corner of a letter an edge can be two pixels wide.
pub fn sharp(greys: &mut [u8], width: usize, stays: impl Fn(u8) -> bool) {
    for _ in 0..2 {
        let before = greys.to_vec();
        let flat = |at: usize| before.get(at).is_some_and(|&v| v <= 8 || v >= 247);
        for (at, pixel) in greys.iter_mut().enumerate() {
            if !flat(at) && !stays(*pixel) && (flat(at.wrapping_sub(1)) || flat(at + 1) || flat(at.wrapping_sub(width)) || flat(at + width)) {
                *pixel = if *pixel < 128 { 0 } else { 255 };
            }
        }
    }
}

impl Canvas<'_> {
    /// Lays `colour` over the pixel, `cover` parts of 255: all of it from a half on and nothing
    /// below, or if the canvas is `smooth`, as one of the four quick greys.
    pub(crate) fn blend(&mut self, x: i32, y: i32, colour: u32, cover: u8) {
        if cover == 0 || x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let pixel = &mut self.pixels[(y * self.width + x) as usize];
        if !self.smooth {
            if cover >= 128 {
                *pixel = ink(colour, x, y);
            }
            return;
        }
        let cover = cover as u32;
        let mix = |shift: u32| {
            let (under, over) = (*pixel >> shift & 255, colour >> shift & 255);
            if cover == 255 { over } else { four((under * (255 - cover) + over * cover + 127) / 255) }
        };
        *pixel = mix(16) << 16 | mix(8) << 8 | mix(0);
    }

    /// `blend` for every pixel of `cover` (rows of `width`), its top left at (`left`, `top`),
    /// row by row: no division to find a pixel's place, the edges of the picture are looked at
    /// once a row, and a grey on a grey, which is what text is, is worked out once and not for
    /// red, green and blue each.
    fn stamp(&mut self, left: i32, top: i32, width: usize, cover: &[u8], colour: u32) {
        // The columns of `cover` that are inside the picture.
        let (from, to) = ((-left).clamp(0, width as i32) as usize, (self.width - left).clamp(0, width as i32) as usize);
        if from >= to {
            return;
        }
        let grey = |colour: u32| colour & 0xffff == colour >> 8 & 0xffff;
        for (y, line) in (top..self.height).zip(cover.chunks(width)).filter(|(y, _)| *y >= 0) {
            let Some(line) = line.get(from..to.min(line.len())) else { continue };
            let start = (y * self.width + left + from as i32) as usize;
            for ((pixel, &cover), x) in self.pixels[start..start + line.len()].iter_mut().zip(line).zip(left + from as i32..) {
                let cover = cover as u32;
                let mix = |shift: u32| four(((*pixel >> shift & 255) * (255 - cover) + (colour >> shift & 255) * cover + 127) / 255);
                *pixel = match cover {
                    0 => continue,
                    _ if !self.smooth => if cover < 128 { continue } else { ink(colour, x, y) },
                    255 => colour & 0xff_ffff,
                    _ if grey(colour) && grey(*pixel) => mix(0) * 0x01_0101,
                    _ => mix(16) << 16 | mix(8) << 8 | mix(0),
                };
            }
        }
    }

    fn glyphs(&mut self, kind: Type, letters: impl Iterator<Item = char>, x: i32, baseline: i32, colour: u32) -> i32 {
        let mut pen = x as f32;
        for letter in letters {
            let glyph = glyph(kind, letter);
            let (left, top) = (pen.round() as i32 + glyph.left, baseline - glyph.top);
            self.stamp(left, top, glyph.width, &glyph.cover, colour);
            if glyph.width > 0 {
                self.touched(Rect::new(left, top, glyph.width as i32, (glyph.cover.len() / glyph.width) as i32));
            }
            pen += glyph.advance;
        }
        pen.ceil() as i32
    }

    /// `text` from `x` on, the top of its capital letters at `y`; returns where it ends.
    pub fn text(&mut self, text: &str, x: i32, y: i32, kind: Type, colour: u32) -> i32 {
        self.glyphs(kind, text.chars(), x, y + kind.cap(), colour)
    }

    /// One line of `text` in `rect`: in the middle of its height, at the side `align` says,
    /// cut short with dots if it is too long.
    pub fn label(&mut self, rect: Rect, text: &str, kind: Type, colour: u32, align: Align) {
        let text = kind.fit(text, rect.w);
        let x = match align {
            Align::Left => rect.x,
            Align::Centre => rect.x + (rect.w - kind.width(&text)) / 2,
            Align::Right => rect.x + rect.w - kind.width(&text),
        };
        self.text(&text, x, rect.y + (rect.h - kind.cap()) / 2, kind, colour);
    }

    /// Running text in `rect` from its top, broken at spaces; returns the y below the last line.
    pub fn lines(&mut self, rect: Rect, text: &str, kind: Type, colour: u32) -> i32 {
        let mut y = rect.y;
        for line in kind.wrap(text, rect.w) {
            self.text(&line, rect.x, y, kind, colour);
            y += kind.line();
        }
        y
    }

    /// The icon called `name` (a Phosphor name, such as "caret-left"), `px` high, its ink in
    /// the middle of `rect`. A name the font does not have panics: a test should draw every
    /// screen once.
    pub fn icon(&mut self, rect: Rect, name: &str, px: i32, colour: u32) {
        let letter = icon::find(name).unwrap_or_else(|| panic!("no icon called {name}"));
        let kind = Type { face: Face::Icon, px };
        let glyph = glyph(kind, letter);
        let height = (glyph.cover.len() / glyph.width.max(1)) as i32;
        let x = rect.x + (rect.w - glyph.width as i32) / 2 - glyph.left;
        self.glyphs(kind, [letter].into_iter(), x, rect.y + (rect.h - height) / 2 + glyph.top, colour);
    }

    /// `rect` filled, its corners rounded with `radius`.
    pub fn round(&mut self, rect: Rect, radius: i32, colour: u32) {
        let radius = radius.min(rect.w / 2).min(rect.h / 2).max(0);
        self.fill(Rect::new(rect.x, rect.y + radius, rect.w, rect.h - 2 * radius), colour);
        self.corners(rect, radius, radius, colour);
        self.fill(Rect::new(rect.x + radius, rect.y, rect.w - 2 * radius, radius), colour);
        self.fill(Rect::new(rect.x + radius, rect.y + rect.h - radius, rect.w - 2 * radius, radius), colour);
    }

    /// The outline of `rect` with rounded corners, `thick` pixels wide, inside it.
    pub fn ring(&mut self, rect: Rect, radius: i32, thick: i32, colour: u32) {
        let Rect { x, y, w, h } = rect;
        let radius = radius.min(w / 2).min(h / 2).max(0);
        let thick = thick.min(w / 2).min(h / 2);
        // The straight parts.
        self.fill(Rect::new(x + radius, y, w - 2 * radius, thick), colour);
        self.fill(Rect::new(x + radius, y + h - thick, w - 2 * radius, thick), colour);
        self.fill(Rect::new(x, y + radius, thick, h - 2 * radius), colour);
        self.fill(Rect::new(x + w - thick, y + radius, thick, h - 2 * radius), colour);
        self.corners(rect, radius, thick, colour);
    }

    /// The four corners of a rounded box: how far a pixel's middle is from the corner's centre
    /// decides its share.
    fn corners(&mut self, rect: Rect, radius: i32, thick: i32, colour: u32) {
        let Rect { x, y, w, h } = rect;
        let (outer, inner) = (radius as f32, (radius - thick) as f32);
        for (cx, cy, sx, sy) in [(x + radius, y + radius, -1, -1), (x + w - radius, y + radius, 1, -1), (x + radius, y + h - radius, -1, 1), (x + w - radius, y + h - radius, 1, 1)] {
            for dy in 0..radius {
                for dx in 0..radius {
                    let far = ((dx as f32 + 0.5).powi(2) + (dy as f32 + 0.5).powi(2)).sqrt();
                    let cover = (outer - far + 0.5).clamp(0.0, 1.0) - (inner - far + 0.5).clamp(0.0, 1.0);
                    let px = if sx < 0 { cx - 1 - dx } else { cx + dx };
                    let py = if sy < 0 { cy - 1 - dy } else { cy + dy };
                    self.blend(px, py, colour, (cover * 255.0) as u8);
                }
            }
        }
        self.touched(rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Image, BLACK, WHITE};

    #[test]
    fn an_icon_outside_the_small_font_comes_from_the_whole_one() {
        // "gear" is in every program; nothing of ours shows an acorn. Its name is put together here
        // so that `font/used-icons.sh`, which looks for quoted names, does not take it for one in use.
        let (gear, acorn) = (icon::find("gear").unwrap(), icon::find(concat!("ac", "orn")).unwrap());
        assert!(font(Face::Icon).lookup_glyph_index(gear) != 0 && font(Face::Icon).lookup_glyph_index(acorn) == 0);
        if std::env::var_os("NOMAD_ICONS_STRICT").is_none() {
            let mut image = Image::new(200, 100);
            image.canvas().icon(Rect::new(0, 0, 100, 100), "gear", 64, BLACK);
            image.canvas().icon(Rect::new(100, 0, 100, 100), concat!("ac", "orn"), 64, BLACK);
            let black = |from: usize| (0..100).flat_map(|y| (from..from + 100).map(move |x| y * 200 + x)).filter(|&at| image.pixels()[at] == BLACK).count();
            assert!(black(0) > 100 && black(100) > 100);
        }
    }

    #[test]
    fn the_typeface_has_what_we_write() {
        let wanted = "ABCXYZabcxyz0123456789 áéíóöőúüűÁÉÍÓÖŐÚÜŰ äßçñøåæ .,:;!?'\"()[]{}/\\@#%&*+-=<>_|~ …•–—’“”×°€";
        let missing: String = wanted.chars().filter(|&letter| !has(letter)).collect();
        assert_eq!(missing, "", "letters the typeface lacks");
        // A letter it lacks takes the question mark's place and width.
        assert_eq!(BODY.width("中"), BODY.width("?"));
    }

    #[test]
    fn black_and_white_unless_smooth() {
        let draw = |smooth: bool, colour: u32| {
            let mut image = Image::new(600, 200);
            let mut canvas = image.canvas();
            canvas.smooth = smooth;
            let end = canvas.text("Hamburgefőnstiv", 10, 40, BODY, colour);
            canvas.icon(Rect::new(450, 20, 100, 100), "gear", 64, colour);
            canvas.ring(Rect::new(10, 120, 200, 60), 16, 4, colour);
            assert!(end > 250 && end < 440, "{end}");
            image
        };
        let seen = |image: &Image| image.pixels().iter().copied().collect::<std::collections::BTreeSet<u32>>().into_iter().collect::<Vec<_>>();
        let black = |image: &Image| image.pixels().iter().filter(|&&pixel| pixel == BLACK).count();
        let (hard, pale) = (draw(false, BLACK), draw(false, PALE));
        assert_eq!((seen(&hard), seen(&pale)), (vec![BLACK, WHITE], vec![BLACK, WHITE]));
        // What is off has half the ink, and never two black pixels side by side.
        assert!((black(&hard) * 9 / 20..black(&hard) * 11 / 20).contains(&black(&pale)), "{} of {}", black(&pale), black(&hard));
        assert!(pale.pixels().windows(2).all(|pair| pair != [BLACK, BLACK]));
        let mut image = draw(true, BLACK);
        assert_eq!(seen(&image), [0, 0x0055_5555, 0x00aa_aaaa, WHITE]);
        let canvas = image.canvas();
        // The stem of the H is solid: black pixels outnumber each grey.
        let count = |colour| canvas.pixels().iter().filter(|&&pixel| pixel == colour).count();
        assert!(count(BLACK) > count(0x0055_5555) + count(0x00aa_aaaa));
        // White on black works the same way.
        let mut image = Image::new(200, 100);
        let mut canvas = image.canvas();
        canvas.smooth = true;
        canvas.fill(Rect::new(0, 0, 200, 100), BLACK);
        canvas.label(Rect::new(0, 0, 200, 100), "On", STRONG, WHITE, Align::Centre);
        assert!(canvas.pixels().contains(&WHITE) && canvas.pixels().iter().all(|pixel| [0, 0x0055_5555, 0x00aa_aaaa, WHITE].contains(pixel)));
    }

    #[test]
    fn text_is_measured_cut_and_placed() {
        assert!(BODY.width("mmm") > BODY.width("iii") && STRONG.width("abc") > BODY.width("abc") && BODY.width("") == 0);
        assert_eq!(BODY.fit("short", 1000), "short");
        let cut = BODY.fit("a very long name of a notebook", 300);
        assert!(cut.ends_with('…') && BODY.width(&cut) <= 300 && cut.len() > 5, "{cut}");
        assert_eq!(BODY.fit("anything", 3), "");
        assert_eq!(SMALL.wrap("one two three\nfour", SMALL.width("one two") + 4), ["one two", "three", "four"]);
        // In the middle of a box: as much white left as right, and above the capitals as below.
        let mut image = Image::new(400, 120);
        let mut canvas = image.canvas();
        canvas.label(Rect::new(0, 0, 400, 120), "HH", BODY, BLACK, Align::Centre);
        let d = canvas.damage().unwrap();
        assert!((d.x - (400 - d.x - d.w)).abs() <= 3 && (d.y - (120 - d.y - d.h)).abs() <= 2, "{d:?}");
        // At the right: the ink ends at the box's edge. Too long: cut, not drawn outside.
        let mut image = Image::new(400, 120);
        let mut canvas = image.canvas();
        canvas.label(Rect::new(100, 0, 200, 120), "wwwwwwwwwwwwwwwww", BODY, BLACK, Align::Right);
        let d = canvas.damage().unwrap();
        assert!(d.x >= 100 && d.x + d.w <= 302, "{d:?}");
    }

    #[test]
    fn an_icon_sits_in_the_middle() {
        let mut image = Image::new(200, 200);
        let mut canvas = image.canvas();
        canvas.icon(Rect::new(0, 0, 200, 200), "circle", 96, BLACK);
        let d = canvas.damage().unwrap();
        assert!((d.x - (200 - d.x - d.w)).abs() <= 1 && (d.y - (200 - d.y - d.h)).abs() <= 1 && d.w > 60, "{d:?}");
        assert!(icon::find("no-such-picture").is_none() && icon::find("x").is_some() && icon::find("yin-yang").is_some());
    }

    #[test]
    fn rounded_boxes() {
        let mut image = Image::new(100, 60);
        let mut canvas = image.canvas();
        canvas.round(Rect::new(10, 10, 80, 40), 12, BLACK);
        let at = |x: usize, y: usize| image.pixels()[y * 100 + x];
        assert_eq!((at(10, 10), at(50, 10), at(50, 30), at(10, 30), at(89, 49), at(50, 49)), (WHITE, BLACK, BLACK, BLACK, WHITE, BLACK));
        let mut image = Image::new(100, 60);
        image.canvas().ring(Rect::new(10, 10, 80, 40), 12, 4, BLACK);
        let at = |x: usize, y: usize| image.pixels()[y * 100 + x];
        assert_eq!((at(10, 10), at(50, 10), at(50, 13), at(50, 14), at(50, 30), at(10, 30), at(13, 30), at(14, 30)), (WHITE, BLACK, BLACK, WHITE, WHITE, BLACK, BLACK, WHITE));
    }

    #[test]
    fn a_stamp_is_its_blends() {
        let mut dice = crate::wide::tests::Dice(3);
        for round in 0..3000 {
            // Pictures and letters from one pixel on, also letters of no width.
            let (w, h, width) = (1 + dice.below(20) as i32, 1 + dice.below(20) as i32, dice.below(12));
            // Greys and colours under it, with and without something in the byte that is no colour.
            let under: Vec<u32> = (0..w * h).map(|_| [0x00ff_ffff, 0xff55_5555, 0x00aa_aaaa, dice.roll() as u32][dice.below(4)]).collect();
            // Rows of mostly nothing and all, as letters are; the last row may be cut short.
            let cover: Vec<u8> = (0..width * dice.below(12) + dice.below(3).min(width)).map(|_| [0, 0, 255, 255, 1, 254, dice.roll() as u8][dice.below(7)]).collect();
            let colour = [0, 0x0055_5555, 0x00ff_ffff, 0xff00_0000, dice.roll() as u32][round % 5];
            // Inside the picture, over each of its edges, and outside it.
            let (left, top) = (dice.below(40) as i32 - 15, dice.below(40) as i32 - 15);
            let (mut slow, mut fast) = (under.clone(), under);
            // What `text` did for each letter before there was `stamp`.
            let mut canvas = Canvas::new(&mut slow, w, h);
            canvas.smooth = round % 2 == 0;
            for (at, &cover) in cover.iter().enumerate() {
                canvas.blend(left + (at % width) as i32, top + (at / width) as i32, colour, cover);
            }
            let mut canvas = Canvas::new(&mut fast, w, h);
            canvas.smooth = round % 2 == 0;
            canvas.stamp(left, top, width, &cover, colour);
            assert_eq!(slow, fast, "{w} x {h}, {width} wide at {left}, {top}, colour {colour:#x}");
        }
    }
}
