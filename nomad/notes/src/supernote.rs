// SPDX-License-Identifier: Apache-2.0
//! Supernote notebooks (`.note`), read and written by the `snformat` crate.
//!
//! One that is opened here lies under the pages of a notebook of ours as paper, each page
//! the picture a tablet shows; its titles, keywords and links are ours at once (`marks`).
//! When the eraser, the lasso or the layers are first used on a page, the page is taken
//! (`take`): its pen strokes become strokes of ours, on the layers they were on, which can
//! be rubbed out and moved. What we have no word for (the pieces the tablet's eraser left
//! of a stroke, the box behind a title, the lines of the paper) stays where it was: the
//! paper is then the picture of the page with the ink of the taken strokes wiped off.
//! Pages that are only read or written on stay exactly the tablet's picture, and the file
//! of ours stays small.
//!
//! A notebook of ours is written out as one with `write`: every layer as the picture a
//! tablet shows, every stroke as the line a tablet can take up again. What was done here
//! to a Supernote notebook is written into that notebook with `merge`, page by page, the
//! same way; what was not touched in it stays the tablet's own, byte for byte.
// A Nomad's own notes app has opened a notebook written here, written on it, rubbed out
// parts of our lines and moved a star of ours (2026-12-26). A line on a layer we said was
// hidden showed there all the same.

use crate::{
    app::{paint, View, PAGE},
    book::{self, odd, Book, Layer, Mark, Page, Pen, Stroke, Target, What},
    canvas::{grey, Canvas, WHITE},
    ink,
};
use snformat::{get, rle, set, stroke, Item, LayerInfo, Notebook};
use std::{path::Path, rc::Rc};

/// Our pens, the tablets' numbers for them, and how wide a pen of ours is for a pixel of the
/// width a tablet says it is set to. (The numbers of `snformat::Stroke::ink`; the nib is
/// ours: its line is 0.6 of its width on average, a tablet's 0.42.)
const PENS: [(Pen, u32, f32); 4] =
    [(Pen::Fine, stroke::pen::NEEDLE, 1.0), (Pen::Ink, stroke::pen::INK, 0.76), (Pen::Marker, stroke::pen::MARKER, 1.0), (Pen::Nib, stroke::pen::CALLIGRAPHY, 0.7)];
/// How wide a Nomad draws its ink pen, in widths it is set to: this much when the pen hardly
/// presses, and this much more when it presses all it can. (The outlines of 4,000 strokes
/// a Nomad of 2026 wrote, against their pressures.)
const PRESSED: (f32, f32) = (0.31, 1.37);
/// The same for the ink pen of the tablets before (pen 1), which grew with the root of the
/// width it was set to. (11,000 strokes.)
const PRESSED_OLD: (f32, f32) = (0.8, 5.7);
/// Our greys and the tablets' colours.
const GREYS: [(u8, u32); 4] = [(0, stroke::colour::BLACK), (0x99, stroke::colour::DARK), (0xcc, stroke::colour::LIGHT), (0xff, stroke::colour::WHITE)];
/// A colour no ink has, for the pixels of a layer that nothing was drawn on.
const CLEAR: u32 = 0x0100_0000;
/// Our page as the tablets count it: a Nomad's.
const SIZE: (usize, usize) = (PAGE.0 as usize, PAGE.1 as usize);

/// Where a place of page `index` as the notebook stores it (in pixels, on its side if it was
/// written that way, larger on a larger tablet) is on a page of ours, and how much larger
/// things are there.
fn place(note: &Notebook, index: usize) -> (impl Fn(f32, f32) -> (f32, f32), f32) {
    let (wide, high) = note.page_size(index);
    let side = wide > high;
    let (w, h) = if side { (high, wide) } else { (wide, high) };
    let (sx, sy) = (PAGE.0 as f32 / w as f32, PAGE.1 as f32 / h as f32);
    // A page written on its side reads right with our screen on its side.
    (move |x: f32, y: f32| if side { ((w as f32 - 1.0 - y) * sx, x * sy) } else { (x * sx, y * sy) }, sx)
}

/// The lines of page `index` that become strokes of ours: which of the page's strokes each
/// is, the layer it is on (0 the main one), the stroke, and the outline of its ink on our page.
fn lines(note: &Notebook, index: usize) -> Vec<(usize, u32, Stroke, Vec<Vec<(f32, f32)>>)> {
    let (place, larger) = place(note, index);
    let size = note.page_size(index);
    let mut lines = Vec::new();
    for (record, theirs) in note.pages[index].strokes().unwrap_or_default().into_iter().enumerate() {
        // Ink that is still on the page and has its line: not the box behind a title, and
        // not what the eraser left of a stroke, which is an outline only.
        if !theirs.shown() || theirs.class != stroke::INK || theirs.points.is_empty() {
            continue;
        }
        let star = theirs.kind == "fiveStarsSignal";
        // Tablets before 2026 numbered the ink pen 1 and the marker 5.
        let set = theirs.thickness as f32 / 100.0;
        let (pen, per) = match theirs.pen {
            _ if star => (Pen::Fine, 1.0),
            1 => (Pen::Ink, (PRESSED_OLD.0 + 0.26 * PRESSED_OLD.1) / set.sqrt()),
            5 => (Pen::Marker, 1.0),
            number => PENS.iter().find(|pen| pen.1 == number).map_or((Pen::Fine, 1.0), |pen| (pen.0, pen.2)),
        };
        // How wide the ink pen's line is where it was pressed so hard.
        let pressed = |pressure: f32| match theirs.pen {
            1 => set.sqrt() * (PRESSED_OLD.0 + PRESSED_OLD.1 * pressure),
            _ => set * (PRESSED.0 + PRESSED.1 * pressure),
        };
        // The marker's colours are one more each.
        let grey = GREYS.iter().min_by_key(|grey| grey.1.abs_diff(theirs.colour)).map_or(0, |grey| grey.0);
        // (The nearest odd width, and of two as near the wider one: a line must not get thinner by being taken.)
        let width = odd((set * per * larger + 0.5).min(200.0));
        let mut ours = Stroke { pen, width, grey, star, ..Stroke::default() };
        for ((x, y), pressure) in theirs.pixels(size).into_iter().zip(theirs.pressures.iter().chain(std::iter::repeat(&2000))) {
            // Nothing is taken to lie far off the page, whatever a file says.
            let (x, y) = place(x, y);
            let at = ((x.round() as i32).clamp(-PAGE.0, 2 * PAGE.0), (y.round() as i32).clamp(-PAGE.1, 2 * PAGE.1));
            if ours.points.last() == Some(&at) {
                continue;
            }
            match pen {
                Pen::Ink => ours.widths.push(odd((pressed((*pressure).min(4095) as f32 / 4095.0) * larger + 0.5).min(200.0))),
                Pen::Nib => ours.widths.push(book::nib(width, &ours.points, at).or(ours.widths.last().copied()).unwrap_or(odd(width as f32 * 0.25))),
                _ => {}
            }
            ours.points.push(at);
        }
        let outline = theirs.contour.iter().map(|ring| ring.iter().map(|&[x, y]| place(x, y)).collect()).collect();
        lines.push((record, theirs.layer, ours, outline));
    }
    lines
}

/// Calls `dot` for every pixel inside the rings of an outline, and up to `around` pixels around.
fn fill(rings: &[Vec<(f32, f32)>], around: i32, mut dot: impl FnMut(i32, i32)) {
    let ys = || rings.iter().flatten().map(|at| at.1);
    let (top, bottom) = (ys().fold(f32::MAX, f32::min).floor() as i32, ys().fold(f32::MIN, f32::max).ceil() as i32);
    let mut crossings = Vec::new();
    for y in top.max(0)..=bottom.min(PAGE.1) {
        // Where the row through the middle of the pixels crosses the outline: inside from
        // every odd crossing to the next.
        let row = y as f32 + 0.5;
        crossings.clear();
        for ring in rings {
            for (i, &a) in ring.iter().enumerate() {
                let b = ring[(i + 1) % ring.len()];
                if (a.1 <= row) != (b.1 <= row) {
                    crossings.push(a.0 + (row - a.1) * (b.0 - a.0) / (b.1 - a.1));
                }
            }
        }
        crossings.sort_by(f32::total_cmp);
        for pair in crossings.chunks_exact(2) {
            for x in (pair[0].floor() as i32 - around).max(0)..=(pair[1].ceil() as i32 + around).min(PAGE.0 - 1) {
                (-around..=around).for_each(|dy| dot(x, y + dy));
            }
        }
    }
}

/// Calls `dot` for every pixel that the ink of a taken line may be on: where the tablet says
/// it is, and where we draw that line (a notebook written here has outlines that are only
/// roughly the ink).
fn wiped(line: &Stroke, outline: &[Vec<(f32, f32)>], mut dot: impl FnMut(i32, i32)) {
    fill(outline, 2, &mut dot);
    for i in 0..line.points.len() {
        ink::segment(line.points[i.saturating_sub(1)], line.points[i], line.width_at(i) + 2, &mut dot);
    }
}

/// The picture of page `index` of a Supernote notebook, as paper for a page of ours: `PAGE`
/// greys, 255 for white. With `taken`, without the ink of the lines that `take` made strokes of.
pub fn paper(note: &Notebook, index: usize, taken: bool) -> Option<Vec<u8>> {
    let ((wide, high), (width, height)) = (note.page_size(index), (PAGE.0 as usize, PAGE.1 as usize));
    let fit = |picture: Vec<u8>| {
        if (wide, high) == (width, height) {
            return picture;
        }
        // A page written on its side is laid as `place` says; a larger tablet's page is made
        // the size of ours.
        // shortcut: every so-manieth pixel of a larger page, which thins fine lines; average
        // them when somebody reads a Manta's notebooks here.
        let side = wide > high;
        let (w, h) = if side { (high, wide) } else { (wide, high) };
        let pixel = |at: usize| {
            let (x, y) = ((at % width) * w / width, (at / width) * h / height);
            if side { picture[(w - 1 - x) * wide + y] } else { picture[y * wide + x] }
        };
        (0..width * height).map(pixel).collect()
    };
    if !taken {
        return note.picture(index).map(fit);
    }
    // The background, and over it what is left of the layers, wiped where the ink of a line
    // is. The lines of the paper are not wiped with it.
    let page = &note.pages[index];
    let part = |ground: bool| {
        let layers = page.layers.iter().filter(|layer| (layer.name == "BGLAYER") == ground).cloned().collect();
        let only = Notebook { kind: note.kind.clone(), version: note.version, header: note.header.clone(), pages: vec![snformat::Page { fields: page.fields.clone(), layers, blocks: Vec::new() }], ..Notebook::default() };
        only.picture(0).map(fit)
    };
    let (mut paper, mut ink) = (part(true)?, part(false)?);
    let mut wipe = |x: i32, y: i32| {
        if (0..PAGE.0).contains(&x) && (0..PAGE.1).contains(&y) {
            ink[(y * PAGE.0 + x) as usize] = 255;
        }
    };
    for (_, _, line, outline) in lines(note, index) {
        wiped(&line, &outline, &mut wipe);
    }
    paper.iter_mut().zip(&ink).filter(|(_, ink)| **ink != 255).for_each(|(paper, ink)| *paper = *ink);
    Some(paper)
}

/// An item's rectangle on our page: its corners, in order, and on the page whatever the file says.
fn area(note: &Notebook, index: usize, item: &Item) -> Option<book::Rect> {
    let [x, y, w, h] = item.rect()?.map(|side| side as f32);
    let (place, _) = place(note, index);
    let (a, b) = (place(x, y), place(x + w, y + h));
    let on = |at: f32, most: i32| (at as i32).clamp(0, most);
    Some((on(a.0.min(b.0), PAGE.0), on(a.1.min(b.1), PAGE.1), on(a.0.max(b.0), PAGE.0), on(a.1.max(b.1), PAGE.1)))
}

/// Makes the pen strokes of page `index` of `note` strokes of `page`, which lies on it, on
/// the layers they were on. What was written on the page here goes onto the layer that was
/// written on there, over what is on it, so that one eraser reaches both; layers added here
/// stay layers, above.
pub fn take(page: &mut Page, note: &Notebook, index: usize) {
    let Some((mut layers, current)) = layers(note, index) else { return };
    for (_, layer, stroke, _) in lines(note, index) {
        let at = layers.iter().position(|(id, _)| *id == layer).unwrap_or(0);
        layers[at].1.strokes.push(Rc::new(stroke));
    }
    let mut layers: Vec<Layer> = layers.into_iter().map(|(_, layer)| layer).collect();
    let mut ours = std::mem::take(&mut page.layers).into_iter();
    layers[current].strokes.extend(ours.next().map(|bottom| bottom.strokes).unwrap_or_default());
    page.layer = if page.layer == 0 { current } else { layers.len() + page.layer - 1 };
    layers.extend(ours);
    (page.layers, page.taken) = (layers, true);
}

/// The layers of page `index` of `note` from the bottom one up, each with the tablet's number
/// for it and no strokes yet, and which of them is written on. Nothing for a page that
/// cannot be taken.
fn layers(note: &Notebook, index: usize) -> Option<(Vec<(u32, Layer)>, usize)> {
    let theirs = &note.pages[index];
    // Lines we cannot take apart stay a picture, and so does a page from before there
    // were layers.
    if theirs.layers.is_empty() || theirs.block("TOTALPATH").is_some() && theirs.strokes().is_none() {
        return None;
    }
    // The layers from the bottom one up, by the tablet's numbers for them.
    let info: Vec<LayerInfo> = theirs.layer_info().into_iter().filter(|layer| !layer.background && !layer.deleted).collect();
    let order = get(&theirs.fields, "LAYERSEQ").unwrap_or("MAINLAYER");
    let mut layers: Vec<(u32, Layer)> = Vec::new();
    for name in order.split(',').rev() {
        if let Some(layer) = info.iter().find(|layer| layer.layer() == name) {
            layers.push((layer.id as u32, Layer { name: layer.name.clone(), hidden: !layer.visible, strokes: Vec::new() }));
        }
    }
    if layers.is_empty() {
        layers.push((0, Layer { name: "Main".into(), hidden: false, strokes: Vec::new() }));
    }
    // The layer that was written on on the tablet, if it is in sight, else the top one that is.
    let current = info.iter().find(|layer| layer.current && layer.visible).and_then(|layer| layers.iter().position(|(id, _)| *id == layer.id as u32));
    let current = current.or(layers.iter().rposition(|(_, layer)| !layer.hidden)).unwrap_or(0);
    layers[current].1.hidden = false;
    Some((layers, current))
}

/// Makes the titles, keywords and links of `note` (which lies in `folder`) marks on the
/// pages of `book` that lie on its pages.
pub fn marks(book: &mut Book, note: &Notebook, folder: &Path) {
    let ids: Vec<u32> = book.pages.iter().map(|page| page.id).collect();
    for item in &note.items {
        let Some(index) = item.page().and_then(|page| page.checked_sub(1)).filter(|&index| index < note.pages.len().min(ids.len())) else { continue };
        book.pages[index].marks.extend(mark(note, index, item, folder, |page| ids.get(page).copied()));
    }
}

/// The mark that a title, keyword or link on page `index` of `note` is here; nothing for
/// what else a tablet lists. `on` gives the id of our page that lies on one of its pages.
fn mark(note: &Notebook, index: usize, item: &Item, folder: &Path, on: impl Fn(usize) -> Option<u32>) -> Option<Mark> {
    let area = area(note, index, item)?;
    let what = if item.key.starts_with("TITLE_") {
        // As it looks on the paper: the tablet drew how it is set off.
        What::Title(4)
    } else if let Some(word) = item.word() {
        What::Keyword(word)
    } else if item.key.starts_with("LINKO_") {
        let (target, to) = (item.target().unwrap_or_default(), get(&item.fields, "PAGEID").unwrap_or("none"));
        let page = note.pages.iter().position(|page| to != "none" && get(&page.fields, "PAGEID") == Some(to)).and_then(on);
        What::Link(match (get(&item.fields, "LINKTYPE"), page) {
            (Some("4"), _) => Target::Web(target),
            (Some("0"), Some(id)) => Target::Page(id),
            // shortcut: another notebook is looked for next to this one, by its name;
            // follow the tablet's folders when notebooks are kept in them here too.
            _ => Target::File(folder.join(Path::new(&target).file_name().unwrap_or_default()).to_string_lossy().into_owned()),
        })
    } else {
        return None;
    };
    Some(Mark { area, what })
}

/// A pixel of a picture of ours as a tablet stores it in a layer's.
fn code(pixel: u32) -> u8 {
    match pixel {
        CLEAR => rle::CLEAR,
        0 => rle::BLACK,
        WHITE => rle::WHITE,
        // The two greys of the pens, ours and theirs; then greys that are their own number,
        // moved off the numbers that mean something else.
        0x99_9999 | 0x9d_9d9d | 0x9e_9e9e => rle::DARK,
        0xcc_cccc | 0xc9_c9c9 | 0xca_caca => rle::LIGHT,
        grey => match grey as u8 {
            0x61..=0x68 => 0x69,
            grey => grey,
        },
    }
}

/// A layer's picture as a tablet stores it, from a picture of ours.
fn bitmap(c: &Canvas) -> Vec<u8> {
    rle::encode(&c.pixels.iter().map(|&pixel| code(pixel)).collect::<Vec<u8>>())
}

/// What `paint` makes of a page, on a picture that is clear where nothing is drawn.
fn painted(page: &Page, paper: Option<&[u8]>) -> Canvas {
    let mut c = Canvas::new(PAGE.0, PAGE.1);
    c.pixels.fill(CLEAR);
    paint(&mut c, page, paper, View { turns: 1, shrink: 1, at: (0, 0) });
    c
}

/// A stroke of ours as the line a tablet can take up again.
fn inked(stroke: &Stroke) -> snformat::Stroke {
    let (pen, per) = PENS.iter().find(|pen| pen.0 == stroke.pen).map_or((stroke::pen::NEEDLE, 1.0), |pen| (pen.1, pen.2));
    let grey = GREYS.iter().find(|grey| grey.0 == stroke.grey).map_or(0, |grey| grey.1);
    let colour = if stroke.pen == Pen::Marker && grey != stroke::colour::WHITE { grey + 1 } else { grey };
    // How hard a tablet's pen is pressed where its line is as wide as ours.
    let set = (stroke.width as f32 / per * 100.0).round();
    let pressed = |i: usize| match stroke.pen {
        Pen::Ink => (((stroke.width_at(i) as f32 * 100.0 / set - PRESSED.0) / PRESSED.1).clamp(0.0, 1.0) * 4095.0).round() as u16,
        _ => 2000,
    };
    let line: Vec<(f32, f32, u16)> = stroke.points.iter().enumerate().map(|(i, &(x, y))| (x as f32, y as f32, pressed(i))).collect();
    snformat::Stroke::ink(SIZE, pen, colour, set as u32, &line)
}

/// Gives `theirs`, page `number` (from 0) of a notebook, these stars of ours, each on the
/// layer named with it: as a tablet makes a star, but as wide as ours and on its layer. (A
/// tablet's is a pixel wide, on the main layer.) False if the page's strokes cannot be added to.
fn starred(theirs: &mut snformat::Page, stars: &[(Rc<Stroke>, u32)], number: usize) -> bool {
    if stars.is_empty() {
        return true;
    }
    let corner = |star: &Stroke, i: usize| (star.points[i].0 as f32, star.points[i].1 as f32);
    if !stars.iter().all(|(star, _)| theirs.add_star(SIZE, [0, 1, 2, 3, 4].map(|i| corner(star, i)))) {
        return false;
    }
    let mut all = theirs.strokes().unwrap_or_default();
    let plain = all.len().saturating_sub(stars.len());
    for (stroke, (star, layer)) in all[plain..].iter_mut().zip(stars) {
        (stroke.page, stroke.thickness, stroke.layer) = (number as u32 + 1, star.width as u32 * 100, *layer);
    }
    theirs.set_strokes(&all);
    true
}

/// A page of ours as a new page for `note`, the one at place `number` (from 0). `paper` is
/// the picture under it, if it has one.
fn sheet(note: &mut Notebook, page: &Page, number: usize, paper: Option<&[u8]>) -> snformat::Page {
    let mut theirs = note.blank();
    // The lines of the paper are the background. A blank page keeps the tablet's own;
    // paper that is a picture goes out with the main layer, as `paper` gives it.
    if !page.template.is_empty() && !page.template.ends_with(".png") && !page.bare {
        let lines = bitmap(&painted(&Page { layers: Vec::new(), marks: Vec::new(), ..page.clone() }, None));
        let style = format!("style_notes_{}", page.template);
        if !note.styles.iter().any(|(known, _)| *known == style) {
            note.styles.push((style.clone(), lines.clone()));
        }
        set(&mut theirs.fields, "PAGESTYLE", style);
        theirs.layers[1].bitmap = Some(lines);
    }
    // Our layers from the bottom up are the main layer and layers 1 to 3; what we have
    // above those (a taken page that was written on before can have more) goes with the
    // last. With the bottom one goes what a tablet has no strokes for: the paper under
    // the page, typed text, and how titles, keywords and links are set off.
    let (mut strokes, mut stars, mut info) = (Vec::new(), Vec::new(), theirs.layer_info());
    let mut order = vec!["BGLAYER".to_string()];
    for (id, layer) in page.layers.iter().enumerate().take(4) {
        let mut layer = layer.clone();
        if id == 3 {
            page.layers[4..].iter().for_each(|above| layer.strokes.extend(above.strokes.iter().cloned()));
        }
        let layer = &layer;
        let shown = vec![Layer { hidden: false, ..layer.clone() }];
        let picture = match id {
            0 => painted(&Page { layers: shown, template: String::new(), ..page.clone() }, paper),
            _ => painted(&Page { layers: shown, template: String::new(), marks: Vec::new(), bare: true, ..page.clone() }, None),
        };
        let name = if id == 0 { "MAINLAYER".to_string() } else { format!("LAYER{id}") };
        match id {
            0 => theirs.layers[0].bitmap = Some(bitmap(&picture)),
            _ => theirs.layers.insert(id, snformat::Layer { name: name.clone(), fields: snformat::Layer::fields(&name), bitmap: Some(bitmap(&picture)) }),
        }
        order.insert(0, name);
        if let Some(said) = info.iter_mut().find(|said| said.id == id as i32) {
            (said.name, said.visible, said.deleted, said.current) = (layer.name.clone(), !layer.hidden, false, id == page.layer.min(3));
        }
        for stroke in &layer.strokes {
            if stroke.star && stroke.points.len() > 4 {
                stars.push((stroke.clone(), id as u32));
                continue;
            }
            let mut ink = inked(stroke);
            (ink.page, ink.layer, ink.number) = (number as u32 + 1, id as u32, strokes.len() as i32 + 1);
            strokes.push(ink);
        }
    }
    set(&mut theirs.fields, "LAYERINFO", LayerInfo::text(&info));
    set(&mut theirs.fields, "LAYERSEQ", order.join(","));
    theirs.set_strokes(&strokes);
    starred(&mut theirs, &stars, number);
    theirs
}

/// A mark of ours on page `number` (from 0) as a tablet lists it; nothing for typed text,
/// which is picture only. `whole` is the picture of the page, `name` and `file` are the
/// notebook's name and id, and `to` gives a tablet's id for the page of ours with an id.
fn item(mark: &Mark, number: usize, whole: &Canvas, name: &str, file: &str, to: impl Fn(u32) -> String) -> Option<Item> {
    let (left, top) = (mark.area.0.clamp(0, PAGE.0 - 1), mark.area.1.clamp(0, PAGE.1 - 1));
    let (right, bottom) = (mark.area.2.clamp(left + 1, PAGE.0), mark.area.3.clamp(top + 1, PAGE.1));
    let rect = [left, top, right - left, bottom - top].map(|side| side as u32);
    // The picture of the part, for the tablet's lists.
    let part = || {
        let mut part = Canvas::new(right - left, bottom - top);
        (top..bottom).for_each(|y| (left..right).for_each(|x| part.dot(x - left, y - top, whole.get(x, y))));
        bitmap(&part)
    };
    // shortcut: the notebook is taken to lie in the tablet's folder Note, and so
    // are the notebooks it has links to; ask where when that is not so.
    let there = |name: &str| format!("/storage/emulated/0/Note/{name}.note");
    Some(match &mark.what {
        // White on black is one of the tablet's ways to set a title off; the others
        // are not ours, and ours are in the picture.
        What::Title(style) => Item::title(number + 1, rect, if *style == 2 { 1000254 } else { 1000000 }, part()),
        What::Keyword(word) => Item::keyword(number + 1, rect, word),
        What::Link(Target::Web(address)) => Item::link(number + 1, rect, 4, address, "none", "none", part()),
        What::Link(Target::File(path)) => {
            let stem = Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
            Item::link(number + 1, rect, 1, &there(&stem), "none", "none", part())
        }
        What::Link(Target::Page(id)) => Item::link(number + 1, rect, 0, &there(name), file, &to(*id), part()),
        What::Text(..) => return None,
    })
}

/// `pages` as a Supernote notebook for a Nomad, to be kept as `name`.note. `paper` gives the
/// picture under a page, if it has one.
pub fn write(pages: &[Page], name: &str, paper: impl Fn(&Page) -> Option<Vec<u8>>) -> Vec<u8> {
    let mut note = Notebook::new("N6");
    for (number, page) in pages.iter().enumerate() {
        let theirs = sheet(&mut note, page, number, paper(page).as_deref());
        note.pages.push(theirs);
    }
    let file = get(&note.header, "FILE_ID").unwrap_or("none").to_string();
    let to = |id: u32| pages.iter().position(|page| page.id == id).and_then(|page| get(&note.pages[page].fields, "PAGEID")).unwrap_or("none").to_string();
    let mut items = Vec::new();
    for (number, page) in pages.iter().enumerate() {
        if page.marks.iter().all(|mark| matches!(mark.what, What::Text(..))) {
            continue;
        }
        let whole = painted(page, paper(page).as_deref());
        items.extend(page.marks.iter().filter_map(|mark| item(mark, number, &whole, name, &file, to)));
    }
    note.items = items;
    note.write()
}

/// Page `index` of `note` with what `page`, which lies on it, has that it has not: the
/// strokes written here as lines a tablet can take up again, on the layers they are on and
/// in those layers' pictures; without the lines of the tablet's that were rubbed out or moved
/// here once the page was taken; and with `set_off` (typed text, and how titles made here
/// are set off) in the picture of the bottom layer. All else on the page is the tablet's
/// own, and a page nothing was done to here comes back as it is. Or why that cannot be done
/// without losing something.
fn written_on(page: &Page, note: &Notebook, index: usize, number: usize, set_off: &[Mark]) -> Result<snformat::Page, String> {
    let mut theirs = note.pages[index].clone();
    let written = page.layers.iter().any(|layer| !layer.strokes.is_empty()) || !set_off.is_empty();
    if !written && !page.taken {
        return Ok(theirs);
    }
    let Some((base, _)) = layers(note, index) else {
        return if written { Err("its strokes are not ones that can be added to".into()) } else { Ok(theirs) };
    };
    // As if taken: the tablet's lines on their layers, and ours on the one written on.
    let mut ours = page.clone();
    if !ours.taken {
        take(&mut ours, note, index);
    }
    // shortcut: layers added or deleted here on a tablet's page are not written into it;
    // give the tablet's layers their numbers in our file when somebody uses layers on these.
    if ours.layers.len() != base.len() {
        return Err("layers were added to it or taken off it here".into());
    }
    // Which of the tablet's lines are still here as they were (those stay the tablet's own
    // records and ink), which are gone, and what is new.
    let mut left: Vec<Vec<Option<&Rc<Stroke>>>> = ours.layers.iter().map(|layer| layer.strokes.iter().map(Some).collect()).collect();
    let (mut kept, mut gone) = (vec![Vec::new(); base.len()], Vec::new());
    for (record, layer, line, outline) in lines(note, index) {
        let at = base.iter().position(|(id, _)| *id == layer);
        let here = &mut left[at.unwrap_or(0)];
        match (here.iter().position(|stroke| stroke.is_some_and(|stroke| **stroke == line)), at) {
            (Some(found), _) => {
                here[found] = None;
                if let Some(at) = at {
                    kept[at].push(Rc::new(line));
                }
            }
            (None, Some(at)) => gone.push((record, at, line, outline)),
            (None, None) => return Err("a line that is gone here was on a layer the page does not have".into()),
        }
    }
    let new: Vec<Vec<Rc<Stroke>>> = left.into_iter().map(|layer| layer.into_iter().flatten().cloned().collect()).collect();
    let flipped = |at: usize| ours.layers[at].hidden != base[at].1.hidden;
    if gone.is_empty() && new.iter().all(Vec::is_empty) && set_off.is_empty() && !(0..base.len()).any(flipped) {
        return Ok(theirs);
    }
    // shortcut: our pixels are a Nomad's of today; a page on its side, a Manta's larger one
    // and the four inks of the tablets before 2023 are not written on. Fit the strokes and
    // their pictures the other way round (`place`, `paper`) when somebody has such notebooks.
    if note.page_size(index) != SIZE || !note.fine() {
        return Err("it is not a page as a Nomad of today writes it".into());
    }
    // The strokes: only if the tablet's go back byte for byte. What is new is numbered after
    // the highest number the page had.
    let all = note.pages[index].strokes().unwrap_or_default();
    if theirs.block("TOTALPATH").is_some_and(|block| stroke::encode(&all) != block) {
        return Err("its strokes would not go back as they came".into());
    }
    let (mut plain, mut stars) = (Vec::new(), Vec::new());
    for (at, stroke) in new.iter().enumerate().flat_map(|(at, layer)| layer.iter().map(move |stroke| (at, stroke))) {
        if stroke.star && stroke.points.len() > 4 {
            stars.push((stroke.clone(), base[at].0));
            continue;
        }
        let mut ink = inked(stroke);
        ink.layer = base[at].0;
        plain.push(ink);
    }
    let records: Vec<usize> = gone.iter().map(|gone| gone.0).collect();
    if !starred(&mut theirs, &stars, number) || !theirs.change_strokes(&records, plain, number as u32 + 1) {
        return Err("its strokes cannot be added to".into());
    }
    // The pictures of the layers.
    let view = View { turns: 1, shrink: 1, at: (0, 0) };
    let only = |strokes: &[Rc<Stroke>], marks: &[Mark]| Page { layers: vec![Layer { name: String::new(), hidden: false, strokes: strokes.to_vec() }], marks: marks.to_vec(), template: String::new(), bare: true, layer: 0, ..page.clone() };
    for (at, (id, _)) in base.iter().enumerate() {
        let gone: Vec<_> = gone.iter().filter(|gone| gone.1 == at).collect();
        let marks = if at == 0 { set_off } else { &[] };
        if gone.is_empty() && new[at].is_empty() && marks.is_empty() {
            continue;
        }
        let name = if *id == 0 { "MAINLAYER".to_string() } else { format!("LAYER{id}") };
        let painted = theirs.repaint(&name, SIZE, |pixels| {
            if !gone.is_empty() {
                // The ink of the lines that are gone is wiped as `paper` wipes it. What was
                // wiped with it of lines that stay is drawn again, as we draw them: first
                // what the tablet's eraser left of a line, which is an outline only.
                let mut wipe = vec![false; pixels.len()];
                for (_, _, line, outline) in &gone {
                    wiped(line, outline, |x, y| {
                        if (0..PAGE.0).contains(&x) && (0..PAGE.1).contains(&y) {
                            wipe[(y * PAGE.0 + x) as usize] = true;
                        }
                    });
                }
                let mut c = Canvas::new(PAGE.0, PAGE.1);
                c.pixels.fill(CLEAR);
                for piece in all.iter().filter(|piece| piece.shown() && piece.class == stroke::INK && piece.points.is_empty() && piece.layer == *id) {
                    let ink = grey(GREYS.iter().min_by_key(|grey| grey.1.abs_diff(piece.colour)).map_or(0, |grey| grey.0));
                    let rings: Vec<Vec<(f32, f32)>> = piece.contour.iter().map(|ring| ring.iter().map(|&[x, y]| (x, y)).collect()).collect();
                    fill(&rings, 0, |x, y| c.dot(x, y, ink));
                }
                paint(&mut c, &only(&kept[at], &[]), None, view);
                wipe.iter().enumerate().filter(|(_, wiped)| **wiped).for_each(|(i, _)| pixels[i] = code(c.pixels[i]));
            }
            // What is new is drawn onto the layer as it is: a marker leaves what is darker.
            if !new[at].is_empty() || !marks.is_empty() {
                let mut c = Canvas::new(PAGE.0, PAGE.1);
                c.pixels = pixels.iter().map(|&pixel| rle::grey(pixel, true).map_or(CLEAR, grey)).collect();
                let before = c.pixels.clone();
                paint(&mut c, &only(&new[at], marks), None, view);
                (0..pixels.len()).filter(|&i| c.pixels[i] != before[i]).for_each(|i| pixels[i] = code(c.pixels[i]));
            }
        });
        if !painted {
            return Err("a layer of it has no picture to draw on".into());
        }
    }
    // A layer shown or hidden here is that there.
    if (0..base.len()).any(flipped) {
        let mut info = theirs.layer_info();
        for (at, (id, _)) in base.iter().enumerate() {
            info.iter_mut().filter(|said| !said.background && said.id == *id as i32).for_each(|said| said.visible = !ours.layers[at].hidden);
        }
        set(&mut theirs.fields, "LAYERINFO", LayerInfo::text(&info));
    }
    Ok(theirs)
}

/// `note` with what was done here to `pages`, which lie on its pages: see `written_on` for a
/// page that lies on one of its own. A page that is new here is made as `write` makes one,
/// a page that is gone here is gone, and the pages are in our order. Titles, keywords and
/// links that are still as the tablet listed them stay its own; those made here are listed
/// as `write` lists them, and those taken off here are not listed any more. Of our marks
/// only typed text and how a title is set off go into the picture: the frame of a keyword
/// and the line under a link are drawn here from the lists, the tablet's and ours alike.
/// `name` is the notebook's, `folder` where it lies, `paper` gives the picture under a page.
///
/// Or why not: if a page cannot be written without losing something, none is.
pub fn merge(pages: &[Page], note: &Notebook, name: &str, folder: &Path, paper: impl Fn(&Page) -> Option<Vec<u8>>) -> Result<Notebook, String> {
    // A page that was turned to after the last one and left empty is no page yet: reading a
    // notebook to its end does not change it.
    let blank = pages.iter().rev().take_while(|page| page.paper.is_none() && page.is_empty()).count().min(pages.len().saturating_sub(1));
    let pages = &pages[..pages.len() - blank];
    let mut out = Notebook { kind: note.kind.clone(), version: note.version, header: note.header.clone(), footer: note.footer.clone(), cover: note.cover.clone(), styles: note.styles.clone(), pages: Vec::new(), items: Vec::new() };
    // The page of ours that lies on one of theirs: the first that did, not a copy of it.
    let on = |index: usize| pages.iter().filter(|page| page.paper == Some(index)).map(|page| page.id).min();
    let (mut laid, mut made, mut whys) = (vec![false; note.pages.len()], Vec::new(), Vec::new());
    for (number, page) in pages.iter().enumerate() {
        let listed: Vec<(&Item, Option<Mark>)> = match page.paper {
            Some(index) => note.items.iter().filter(|item| item.page() == Some(index + 1)).map(|item| (item, mark(note, index, item, folder, on))).collect(),
            None => Vec::new(),
        };
        let (mut still, mut set_off, mut new) = (vec![false; listed.len()], Vec::new(), Vec::new());
        for ours in &page.marks {
            match (0..listed.len()).find(|&i| !still[i] && listed[i].1.as_ref() == Some(ours)) {
                Some(i) => still[i] = true,
                None => {
                    if matches!(ours.what, What::Text(..) | What::Title(0..=3)) {
                        set_off.push(ours.clone());
                    }
                    new.push(ours);
                }
            }
        }
        // What a tablet lists that is no mark here stays with the first page on its page.
        let first = page.paper.is_some_and(|index| index < laid.len() && !std::mem::replace(&mut laid[index], true));
        for (item, _) in listed.iter().zip(&still).filter(|((_, mark), still)| **still || mark.is_none() && first).map(|(listed, _)| listed) {
            let mut item = (*item).clone();
            if item.page() != Some(number + 1) {
                item.set_page(number + 1);
            }
            out.items.push(item);
        }
        let theirs = match page.paper {
            Some(index) if index < note.pages.len() => written_on(page, note, index, number, &set_off).map(|mut theirs| {
                // A copy of a page is a page of its own.
                if !first {
                    set(&mut theirs.fields, "PAGEID", snformat::id('P'));
                }
                theirs
            }),
            Some(_) => Err("it lies on a page that is not there".into()),
            None if note.size() != SIZE || !note.fine() => Err("it is new, and the notebook is not one as a Nomad of today writes it".into()),
            None => {
                let theirs = sheet(&mut out, &Page { marks: set_off, ..page.clone() }, number, paper(page).as_deref());
                // White paper is in the tablet's list of the notebook's papers, like any other.
                let style = get(&theirs.fields, "PAGESTYLE").unwrap_or_default();
                if !out.styles.iter().any(|(known, _)| known == style) {
                    out.styles.push((style.to_string(), theirs.layers.last().and_then(|ground| ground.bitmap.clone()).unwrap_or_default()));
                }
                Ok(theirs)
            }
        };
        out.pages.push(theirs.unwrap_or_else(|why| {
            whys.push(format!("page {}: {why}", number + 1));
            snformat::Page::default()
        }));
        made.push(new);
    }
    if !whys.is_empty() {
        return Err(format!("{} of {} pages cannot be written into it ({})", whys.len(), pages.len(), whys.join("; ")));
    }
    // What a tablet lists on no page of its own stays where it is.
    out.items.extend(note.items.iter().filter(|item| item.page().and_then(|page| page.checked_sub(1)).is_none_or(|index| index >= note.pages.len())).cloned());
    let file = get(&note.header, "FILE_ID").unwrap_or("none").to_string();
    let to = |id: u32| pages.iter().position(|page| page.id == id).and_then(|page| get(&out.pages[page].fields, "PAGEID")).unwrap_or("none").to_string();
    let mut items = Vec::new();
    for (number, (page, new)) in pages.iter().zip(&made).enumerate().filter(|(_, (_, new))| !new.is_empty()) {
        let whole = painted(page, paper(page).as_deref());
        items.extend(new.iter().filter_map(|mark| item(mark, number, &whole, name, &file, to)));
    }
    out.items.extend(items);
    // In the order the tablets list them: titles, keywords, links, each sort by its names.
    let sort = |item: &Item| ["TITLE_", "KEYWORD_"].iter().position(|sort| item.key.starts_with(sort)).unwrap_or(2);
    out.items.sort_by(|a, b| sort(a).cmp(&sort(b)).then_with(|| a.key.cmp(&b.key)));
    // The page that was last worked on is one of the pages.
    if get(&out.header, "FINALOPERATION_PAGE").and_then(|page| page.parse::<usize>().ok()).is_some_and(|page| page > out.pages.len()) {
        set(&mut out.header, "FINALOPERATION_PAGE", out.pages.len().to_string());
    }
    Ok(out)
}
