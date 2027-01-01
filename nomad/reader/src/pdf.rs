// SPDX-License-Identifier: Apache-2.0
//! PDF documents: opened and drawn by the `hayro` crates (Rust alone, no C library). Pages are
//! drawn at the screen's own resolution by a thread of their own, which is asked for a page
//! and answers when it is done, so that touches never wait for a page.
//!
//! shortcut: documents that ask for a password do not open; the contents list knows only
//! places inside the document (no links to other files, no actions but "go to").
//! shortcut: a page the crate never finishes drawing (none was found by damaging some 1000
//! files) would leave the page before it up for good, and one it panics on would close the
//! program; give the drawing thread a time limit and a restart if such a document turns up.

use crate::{picture::Grey, Entry};
use hayro::{
    hayro_interpret::{font::{Glyph, GlyphRun}, hayro_cmap::BfString, interpret_page, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt, BlendMode},
    hayro_syntax::{object::{Array, Dict, Object, ObjectIdentifier}, page::Page, Pdf as File},
    kurbo::{self, BezPath},
    vello_cpu::color::palette::css::WHITE,
    PixmapSettings, RenderCache, RenderSettings,
};
use std::{collections::HashMap, sync::mpsc, thread, time::Duration};

/// A screen's width and height.
type Screen = (i32, i32);
/// What a page is drawn for: a screen, and whether letters get soft (grey) edges.
type Look = (Screen, bool);

pub struct Pdf {
    pub title: String,
    /// Every page's width and height, in points.
    pub sizes: Vec<(f32, f32)>,
    pub contents: Vec<Entry>,
    /// What the drawing thread is asked for: a page drawn, or its words.
    ask: mpsc::Sender<(usize, Option<Look>)>,
    words: mpsc::Receiver<Vec<Word>>,
    /// The pages that were asked for, as they get done: the page, what it was drawn for,
    /// its picture in four greys.
    pub done: mpsc::Receiver<(usize, Look, Grey)>,
}

/// How a page of that size is shown on that screen: how many pixels a point becomes, and in
/// how many screens one under the other. A page whose proportions are near the screen's is
/// shown whole; one much taller than the screen (a letter page on the lying tablet) fills the
/// width and is read in two or three steps.
pub fn fit(page: (f32, f32), screen: Screen) -> (f32, usize) {
    let (wide, high) = (screen.0 as f32 / page.0.max(1.0), screen.1 as f32 / page.1.max(1.0));
    let steps = (page.1 * wide / screen.1 as f32 - 0.02).ceil().max(1.0) as usize;
    if high >= wide * 0.8 || steps > 6 {
        (wide.min(high), 1)
    } else {
        (wide, steps)
    }
}

fn read(file: Vec<u8>) -> Result<File, String> {
    let file = File::new(file).map_err(|e| e.to_string())?;
    if file.pages().is_empty() {
        return Err("no pages".into());
    }
    Ok(file)
}

/// Draws a page, `scale` pixels to the point, and reduces it to the four greys: letters keep
/// their edge (without `smooth` a hard one), photographs their tones.
fn draw<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, scale: f32, smooth: bool) -> Grey {
    let settings = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
    let picture = hayro::render(page, cache, &InterpreterSettings::default(), &RenderSettings::default(), &settings);
    let light = |pixel: &[u8]| ((pixel[0] as u32 * 77 + pixel[1] as u32 * 150 + pixel[2] as u32 * 29) >> 8) as u8;
    let mut grey = Grey { w: picture.width() as usize, h: picture.height() as usize, data: picture.data_as_u8_slice().chunks_exact(4).map(light).collect() };
    if !smooth {
        ui::text::sharp(&mut grey.data, grey.w, |_| false);
    }
    grey.four(true);
    grey
}

/// A word of a page, in points from its top left corner: where it begins, the top of its
/// capitals, how wide it is and how far down the line it stands on is. `line`: it begins one.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub at: (f64, f64),
    pub size: (f64, f64),
    pub text: String,
    pub line: bool,
}

/// Collects the words of a page instead of drawing it: letters that follow each other on a
/// line, up to a space or to white that is as wide as one.
///
/// shortcut: the words come in the order in which the document draws them, which is the order of
/// reading in all but odd ones; text that does not run from left to right is left out.
#[derive(Default)]
struct Words {
    all: Vec<Word>,
    /// There was a space after the last letter; and where the letters drawn last began.
    ended: bool,
    run: Option<(f64, f64)>,
}

impl<'a> Device<'a> for Words {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        let places = run.glyphs().iter().map(|glyph| props.transform * glyph.transform());
        // Letters that are filled and then outlined come twice.
        let start = places.clone().next().map(|place| (place.as_coeffs()[4], place.as_coeffs()[5]));
        if std::mem::replace(&mut self.run, start) == start {
            return;
        }
        for (glyph, place) in run.glyphs().iter().zip(places) {
            let [a, b, _, d, x, y] = place.as_coeffs();
            let (text, em) = (glyph.as_unicode().map(|text| match text {
                BfString::Char(letter) => letter.to_string(),
                BfString::String(letters) => letters,
            }), -d * 1000.0);
            let Some(text) = text.filter(|_| a > 0.0 && b.abs() < a * 0.1 && em > 0.5) else { continue };
            if text.trim().is_empty() {
                self.ended = true;
                continue;
            }
            let wide = match &**glyph {
                Glyph::Outline(outline) => outline.advance_width().map(|wide| wide as f64 * a),
                Glyph::Type3(_) => None,
            }.unwrap_or(em * 0.5);
            let (capital, last) = (em * 0.7, self.all.last_mut());
            let line = last.as_ref().is_none_or(|last| (last.at.1 + last.size.1 - y).abs() > em * 0.3 || x < last.at.0);
            // Some documents take a space back again: it counts only with white behind it.
            let white = if self.ended { 0.05 } else { 0.12 };
            match last.filter(|last| !line && (-0.3..white).contains(&((x - last.at.0 - last.size.0) / em))) {
                Some(word) => {
                    word.text.push_str(&text);
                    word.size.0 = x + wide - word.at.0;
                }
                None => self.all.push(Word { at: (x, y - capital), size: (wide, capital), text, line }),
            }
            self.ended = false;
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn words<'a>(page: &'a Page<'a>) -> Vec<Word> {
    let (cache, mut words, (w, h)) = (InterpreterCache::new(), Words::default(), page.render_dimensions());
    let mut context = Context::new(page.initial_transform(true).to_kurbo(), kurbo::Rect::new(0.0, 0.0, w as f64, h as f64), &cache, page.xref(), InterpreterSettings::default());
    interpret_page(page, &mut context, &mut words);
    words.all
}

/// What those words say; one that was divided at the end of a line is whole again.
pub fn said(words: &[Word]) -> String {
    let mut text = String::new();
    for word in words {
        // shortcut: "well-known", divided after its own hyphen, loses it.
        if word.line && text.ends_with(['-', '\u{ad}', '\u{2010}']) && word.text.starts_with(char::is_lowercase) {
            text.pop();
        } else if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    // Letters that a font draws as one are letters again.
    [("\u{ad}", ""), ("ﬀ", "ff"), ("ﬁ", "fi"), ("ﬂ", "fl"), ("ﬃ", "ffi"), ("ﬄ", "ffl"), ("ﬅ", "st"), ("ﬆ", "st")].iter().fold(text, |text, (one, letters)| text.replace(one, letters))
}

/// A PDF string as text: UTF-16 or UTF-8 if it says so at its start, else one byte a letter.
// shortcut: the few letters where PDF's own one-byte table differs from Latin-1 (curly quotes, dashes) come out wrong in titles written that way.
fn text(bytes: &[u8]) -> String {
    let text = match bytes {
        [0xfe, 0xff, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect::<Vec<_>>()),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|&byte| byte as char).collect(),
    };
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The place called `name` from the document's list of named places.
fn named<'a>(root: &Dict<'a>, name: &[u8]) -> Option<Object<'a>> {
    if let Some(found) = root.get::<Dict>("Dests").and_then(|places| places.get::<Object>(name)) {
        return Some(found);
    }
    // A tree: a node has its names and values in turn, or nodes below it and the first and
    // last name they hold.
    let mut nodes = vec![root.get::<Dict>("Names")?.get::<Dict>("Dests")?];
    for _ in 0..10_000 {
        let node = nodes.pop()?;
        if node.get::<Array>("Limits").is_some_and(|limits| {
            let limits: Vec<Object> = limits.iter::<Object>().collect();
            matches!(&limits[..], [Object::String(first), Object::String(last)] if name < first.as_bytes() || name > last.as_bytes())
        }) {
            continue;
        }
        let pairs: Vec<Object> = node.get::<Array>("Names").map(|names| names.iter::<Object>().collect()).unwrap_or_default();
        if let Some(pair) = pairs.chunks_exact(2).find(|pair| matches!(&pair[0], Object::String(key) if key.as_bytes() == name)) {
            return Some(pair[1].clone());
        }
        nodes.extend(node.get::<Array>("Kids").into_iter().flat_map(|kids| kids.iter::<Dict>().collect::<Vec<_>>()));
    }
    None
}

/// The contents list: the document's outline, each line with the page it leads to.
fn outline(file: &File) -> Vec<Entry> {
    let mut entries = Vec::new();
    let xref = file.xref();
    let Some(root) = xref.get::<Dict>(xref.root_id()) else { return entries };
    let pages: HashMap<ObjectIdentifier, usize> = file.pages().iter().enumerate().filter_map(|(number, page)| Some((page.raw().obj_id()?, number))).collect();
    // Where an outline's line leads: a list that begins with the page, or the name of one.
    let page = |item: &Dict| {
        let mut place = item.get::<Object>("Dest").or_else(|| item.get::<Dict>("A")?.get::<Object>("D"))?;
        for _ in 0..4 {
            place = match place {
                Object::String(name) => named(&root, name.as_bytes())?,
                Object::Name(name) => named(&root, &name)?,
                Object::Dict(dict) => dict.get::<Object>("D")?,
                Object::Array(list) => return pages.get(&list.raw_iter().next()?.as_obj_ref()?.into()).copied(),
                _ => return None,
            };
        }
        None
    };
    // The lines of one level hang on each other by "Next", the level below on "First".
    let mut open: Vec<(Dict, usize)> = root.get::<Dict>("Outlines").and_then(|outlines| outlines.get::<Dict>("First")).map(|first| (first, 0)).into_iter().collect();
    for _ in 0..20_000 {
        let Some((item, depth)) = open.pop() else { break };
        open.extend(item.get::<Dict>("Next").map(|next| (next, depth)));
        open.extend(item.get::<Dict>("First").map(|first| (first, depth + 1)));
        let title = item.get::<hayro::hayro_syntax::object::String>("Title").map(|title| text(title.as_bytes())).unwrap_or_default();
        if let (false, Some(page)) = (title.is_empty(), page(&item)) {
            entries.push(Entry { title, depth: depth.min(3), place: (page, 0) });
        }
    }
    entries
}

/// Opens the PDF in `file`; `named` is its title if the document gives none.
pub fn open(file: Vec<u8>, named: &str) -> Result<Pdf, String> {
    let file = read(file)?;
    let title = file.metadata().title.as_deref().map(text).filter(|title| !title.is_empty()).unwrap_or(named.to_string());
    let sizes: Vec<(f32, f32)> = file.pages().iter().map(Page::render_dimensions).collect();
    let contents = outline(&file);
    let (ask, asked) = mpsc::channel::<(usize, Option<Look>)>();
    let (done, results) = mpsc::channel();
    let (say, said) = mpsc::channel();
    thread::spawn(move || {
        let mut cache = RenderCache::new();
        for (count, (number, look)) in asked.iter().enumerate() {
            let Some(look) = look else {
                let _ = say.send(file.pages().get(number).map(words).unwrap_or_default());
                continue;
            };
            // shortcut: the cache cannot forget single pages; a new one every 16 pages keeps a long document from filling the memory.
            if count % 16 == 15 {
                cache = RenderCache::new();
            }
            let grey = file.pages().get(number).map(|page| draw(page, &cache, fit(page.render_dimensions(), look.0).0, look.1)).unwrap_or_default();
            if done.send((number, look, grey)).is_err() {
                break;
            }
        }
    });
    Ok(Pdf { title, sizes, contents, ask, words: said, done: results })
}

impl Pdf {
    /// Asks for page `number` (from 0) drawn for `look`; it arrives in `done`.
    pub fn ask(&self, number: usize, look: Look) {
        let _ = self.ask.send((number, Some(look)));
    }

    /// The words of page `number`: waits for the page that is being drawn, if there is one.
    /// None if it takes longer than anybody waits.
    pub fn words(&self, number: usize) -> Vec<Word> {
        // An answer that came too late the last time is not one to this question.
        while self.words.try_recv().is_ok() {}
        let _ = self.ask.send((number, None));
        self.words.recv_timeout(Duration::from_secs(5)).unwrap_or_default()
    }
}

/// The first page of the PDF in `file`, no larger than `width` x `height`.
pub fn first(file: Vec<u8>, width: usize, height: usize) -> Result<Grey, String> {
    let file = read(file)?;
    let page = &file.pages()[0];
    let (w, h) = page.render_dimensions();
    Ok(draw(page, &RenderCache::new(), (width as f32 / w).min(height as f32 / h), true))
}
