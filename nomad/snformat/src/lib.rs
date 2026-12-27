// SPDX-License-Identifier: Apache-2.0
//! Reads and writes the notebooks of Ratta's Supernote tablets (`.note`, and `.mark`, the
//! handwriting over a document).
//!
//! Sources: supernote-typescript (https://github.com/philips/supernote-typescript, Apache-2.0)
//! for reading, the stroke paths and the recognised text; supernote-tool
//! (https://github.com/jya-dev/supernote-tool, Apache-2.0, Copyright (c) 2021 jya), where the
//! first one's decoder comes from, for the bitmaps and for how a notebook is put together
//! again (`manipulator.py`). Ratta calls the format unstable, and nothing here comes from
//! Ratta's own code.
//!
//! # The model
//!
//! A [`Notebook`] is plain data and owns everything it holds; this crate knows nothing of
//! the notes app. It keeps what a file says in the file's own words, so that what this crate
//! does not understand still goes back the way it came:
//!
//! - [`Fields`] are the `<KEY:VALUE>` pairs of the header, a page, a layer, a title... in
//!   their order. Read them with [`get`], change them with [`set`]. A field that says where
//!   in the file something lies (`MAINLAYER`, `TOTALPATH`, `LAYERBITMAP`...) reads "0" and
//!   is filled in when the notebook is written.
//! - A [`Page`] has its [`Layer`]s, each with its bitmap as stored (`rle::decode` gives a
//!   colour byte per pixel, `rle::encode` takes them back), and `blocks`: the stroke paths
//!   (`TOTALPATH`), the recognised text and whatever else hangs off the page, as bytes.
//!   `Page::strokes` and `Page::set_strokes` turn the paths into [`Stroke`]s and back.
//! - Titles (headings), keywords and links are the [`Item`]s of the notebook; a star is a stroke
//!   of kind "fiveStarsSignal" plus a `FIVESTAR` field of its page (`Page::stars`).
//! - A template is the bitmap of a page's `BGLAYER`, named by the page's `PAGESTYLE`. One
//!   the user uploaded ("user_...") is a PNG, the others are bitmaps like the layers'.
//!
//! Pixels: a page is `Notebook::size` pixels, 1404 x 1872 on a Nomad and 1920 x 2560 on a
//! Manta, row after row from the top left. A page written with the tablet on its side
//! (`ORIENTATION` 1090 or 1270) is stored as it was seen then, wider than high: its bitmaps,
//! its picture and the pixels of its strokes are all `Notebook::page_size`.
//!
//! # For the notes app
//!
//! From a notebook: `Notebook::read`, then per page `Notebook::picture` for what it looks
//! like and `Page::strokes` for its lines (`Stroke::shown`, `Stroke::pixels`, and
//! `thickness / 100` for the width). To a notebook: `Notebook::new`, a `Notebook::blank`
//! page per page with the picture of the ink as the `MAINLAYER` bitmap, `Stroke::ink` for
//! every line, `Notebook::write`:
//!
//! ```
//! use snformat::{rle, stroke, Notebook, Stroke};
//! let mut notebook = Notebook::new("N6");
//! let (width, height) = notebook.size();
//! let mut page = notebook.blank();
//! let mut ink = vec![rle::CLEAR; width * height];
//! ink[20 * width + 10..20 * width + 30].fill(rle::BLACK);
//! page.layers[0].bitmap = Some(rle::encode(&ink));
//! let line = [(10.0, 20.0, 2000), (30.0, 20.0, 2000)];
//! page.set_strokes(&[Stroke::ink((width, height), stroke::pen::INK, stroke::colour::BLACK, 100, &line)]);
//! notebook.pages.push(page);
//! let file: Vec<u8> = notebook.write();
//!
//! let read = Notebook::read(&file).unwrap();
//! assert_eq!(read.picture(0).unwrap()[20 * width + 15], 0);
//! assert_eq!(read.pages[0].strokes().unwrap()[0].pixels(read.page_size(0)).len(), 2);
//! ```

pub mod rle;
pub mod stroke;
mod text;

pub use stroke::Stroke;
use text::Json;

/// `<KEY:VALUE>` pairs in their order; a key may stand more than once.
pub type Fields = Vec<(String, String)>;

/// The first value of `key`.
pub fn get<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields.iter().find(|(k, _)| k == key).map(|(_, value)| &value[..])
}

/// Gives `key` a value, in its place or as a new last field.
pub fn set(fields: &mut Fields, key: &str, value: impl Into<String>) {
    match fields.iter_mut().find(|(k, _)| k == key) {
        Some(field) => field.1 = value.into(),
        None => fields.push((key.into(), value.into())),
    }
}

fn fields(pairs: &[(&str, &str)]) -> Fields {
    pairs.iter().map(|&(key, value)| (key.into(), value.into())).collect()
}

/// The layers a page can have, as the page's fields name them, in the tablets' order.
pub const LAYERS: [&str; 5] = ["MAINLAYER", "LAYER1", "LAYER2", "LAYER3", "BGLAYER"];
/// The fields of a page that say where a block lies. `DATA` is the one bitmap of a page from
/// before there were layers.
// shortcut: EXTERNALLINKINFO is 0 in every sample; it is taken for a block like its
// neighbours when it is not. LAYERPATH, LAYERVECTORGRAPH and LAYERRECOGN of a layer are 0 in
// every sample too and are left as they are. Look again when a notebook has one set.
const BLOCKS: [&str; 6] = ["TOTALPATH", "RECOGNTEXT", "RECOGNFILE", "EXTERNALLINKINFO", "IDTABLE", "DATA"];

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Notebook {
    /// "note", or "mark" for the handwriting over a document.
    pub kind: String,
    /// The version of the format, as in the signature: 20260016 on tablets of 2026.
    pub version: u32,
    /// `APPLY_EQUIPMENT` (N6 the Nomad, N5 the Manta, A5X, A6X), `FILE_ID`,
    /// `FINALOPERATION_PAGE`, `FILE_RECOGN_TYPE` and so on.
    pub header: Fields,
    /// What the footer says beside where things lie: `COVER_0` and `DIRTY`, on a tablet of
    /// 2026. `DIRTY` counts changes appended to the file since it was last written in one
    /// piece; a notebook read from such a file is the tidy one, so it reads 0.
    pub footer: Fields,
    /// The picture on the cover, if the notebook has its own, as stored.
    // shortcut: no sample has one, so what it is (a bitmap like a layer's, or a PNG) is not
    // known here; it is carried as bytes. Look at it when a notebook with a cover turns up.
    pub cover: Option<Vec<u8>>,
    /// The templates the footer lists, by name (`STYLE_` left off; a user's has the checksum
    /// of the page's `PAGESTYLEMD5` after the name) with their bitmaps.
    pub styles: Vec<(String, Vec<u8>)>,
    pub pages: Vec<Page>,
    /// The titles, keywords and links, in the order the footer lists them. `titles`,
    /// `keywords` and `links` pick out each sort.
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Page {
    /// `PAGESTYLE`, `LAYERINFO`, `LAYERSEQ` (the layers from the top one down), `PAGEID`,
    /// `ORIENTATION`, `RECOGNSTATUS`, `FIVESTAR`...
    pub fields: Fields,
    /// The layers the page has, `MAINLAYER` first and `BGLAYER` last.
    pub layers: Vec<Layer>,
    /// What else hangs off the page, by the name of its field, in the order it lies in the
    /// file: `TOTALPATH`, `RECOGNTEXT`, `RECOGNFILE`, `IDTABLE`.
    pub blocks: Vec<(String, Vec<u8>)>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Layer {
    /// Which layer of the page it is: one of `LAYERS`.
    pub name: String,
    /// `LAYERTYPE`, `LAYERPROTOCOL` (RATTA_RLE), `LAYERNAME`...
    pub fields: Fields,
    /// The bitmap as stored: `rle` for all but a user's template, which is a PNG.
    pub bitmap: Option<Vec<u8>>,
}

/// A title, a keyword or a link.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Item {
    /// Its name in the footer, which says where it is: `TITLE_` page, y, x; `KEYWORD_` page,
    /// y; `LINKO_` page, y, x, height, width; four digits each, pages from 1.
    pub key: String,
    /// `TITLERECT`, `TITLESTYLE`...; `KEYWORDPAGE`, `KEYWORDRECT`...; `LINKTYPE`, `LINKFILE`...
    pub fields: Fields,
    /// A title's or a link's own small bitmap (`rle`, as large as its rectangle; tablets of
    /// 2022 stored a whole page for a title); a keyword's text.
    pub data: Option<Vec<u8>>,
}

/// What a page's `LAYERINFO` says of one layer.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerInfo {
    /// -1 the background, 0 the main layer, 1 to 3 the others.
    pub id: i32,
    /// The name the user sees.
    pub name: String,
    pub background: bool,
    pub allow_add: bool,
    pub current: bool,
    pub visible: bool,
    pub deleted: bool,
    pub allow_up: bool,
    pub allow_down: bool,
}

/// A piece of the text a tablet recognised in the handwriting of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Recognised {
    /// "Text" for writing; the tablets know shapes and more.
    pub kind: String,
    pub text: String,
    /// The words and the white space between them. A word has the box it was written in: x,
    /// y, width, height, to be multiplied by `Notebook::recognition_scale` for pixels.
    pub words: Vec<(String, Option<[f32; 4]>)>,
}

/// The four-byte number at `at`.
fn number(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

/// The block at `address`: its length, then that many bytes. Address 0 means there is none.
fn block(bytes: &[u8], address: usize) -> Option<&[u8]> {
    let length = number(bytes, address).filter(|_| address != 0)?;
    bytes.get(address + 4..(address + 4).checked_add(length)?)
}

/// The `<KEY:VALUE>` pairs of `text`: a key has none of `:<>` in it, a value runs up to the
/// next `>` and may be empty (supernote-tool's rule; the other reference drops empty values).
fn pairs(text: &[u8]) -> Fields {
    let text = String::from_utf8_lossy(text);
    let (mut found, mut rest) = (Vec::new(), &text[..]);
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(end) = rest.find([':', '<', '>']) else { break };
        if end == 0 || !rest[end..].starts_with(':') {
            continue;
        }
        let value = &rest[end + 1..];
        let Some(close) = value.find('>') else { break };
        found.push((rest[..end].to_string(), value[..close].to_string()));
        rest = &value[close + 1..];
    }
    found
}

/// The pairs at `address`.
fn pairs_at(bytes: &[u8], address: usize) -> Fields {
    pairs(block(bytes, address).unwrap_or_default())
}

/// Appends a block to `out` and says where it lies.
fn put(out: &mut Vec<u8>, content: &[u8]) -> usize {
    let address = out.len();
    out.extend((content.len() as u32).to_le_bytes());
    out.extend(content);
    address
}

/// Appends `fields` as a block; `address` gives the value of a field that says where
/// something lies.
fn put_fields(out: &mut Vec<u8>, fields: &[(String, String)], mut address: impl FnMut(&str) -> Option<usize>) -> usize {
    let text: String = fields.iter().map(|(key, value)| format!("<{key}:{}>", address(key).map_or(value.clone(), |a| a.to_string()))).collect();
    put(out, text.as_bytes())
}

/// The field of an item that says where its data lies.
fn data_key(key: &str) -> &'static str {
    match key.as_bytes().first() {
        Some(b'T') => "TITLEBITMAP",
        Some(b'K') => "KEYWORDSITE",
        _ => "LINKBITMAP",
    }
}

/// The picture in a PNG (a user's own template): its width, its height and a grey per pixel,
/// 255 white, with what is see-through laid on white.
pub fn png_greys(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    // Palettes to colours, everything to 8 bits; and no more memory than a large page takes.
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_limits(png::Limits { bytes: 64 << 20 });
    let mut reader = decoder.read_info().ok()?;
    let mut samples = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut samples).ok()?;
    let channels = frame.color_type.samples();
    let grey = |pixel: &[u8]| {
        // One or two samples are a grey (and how solid it is), three or four a colour.
        let (grey, alpha) = match *pixel {
            [grey] => (grey as u32, 255),
            [grey, alpha] => (grey as u32, alpha as u32),
            [r, g, b, ref alpha @ ..] => ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000, alpha.first().map_or(255, |&a| a as u32)),
            _ => (255, 255),
        };
        ((grey * alpha + 255 * (255 - alpha)) / 255) as u8
    };
    let picture = samples[..frame.buffer_size()].chunks_exact(channels).map(grey).collect();
    Some((frame.width as usize, frame.height as usize, picture))
}

/// An id the way the tablets make them: a letter (F for a notebook, P for a page), the time
/// to the microsecond, twelve letters and digits of chance.
pub fn id(letter: char) -> String {
    use std::hash::{BuildHasher, Hasher};
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let (days, seconds) = (now.as_secs() / 86400, now.as_secs() % 86400);
    // Days since 1970 to a date: Howard Hinnant's civil_from_days.
    let z = days + 719468;
    let (era, doe) = (z / 146097, z % 146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + u64::from(month <= 2);
    // The standard library's only source of chance: the keys of its hash maps.
    let mut chance = std::collections::hash_map::RandomState::new().build_hasher().finish() as u128
        | (std::collections::hash_map::RandomState::new().build_hasher().finish() as u128) << 64;
    let tail: String = (0..12)
        .map(|_| {
            let pick = (chance % 62) as usize;
            chance /= 62;
            b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"[pick] as char
        })
        .collect();
    format!("{letter}{year:04}{month:02}{day:02}{:02}{:02}{:02}{:06}{tail}", seconds / 3600, seconds / 60 % 60, seconds % 60, now.subsec_micros())
}

impl Notebook {
    /// An empty notebook for a tablet: `equipment` is "N6" for a Nomad, "N5" for a Manta.
    /// The fields are the ones a Nomad of late 2026 writes into a new notebook.
    pub fn new(equipment: &str) -> Notebook {
        let file = id('F');
        let header = fields(&[
            ("MODULE_LABEL", "none"),
            ("FILE_TYPE", "NOTE"),
            ("APPLY_EQUIPMENT", equipment),
            ("FINALOPERATION_PAGE", "1"),
            ("FINALOPERATION_LAYER", "1"),
            ("DEVICE_DPI", "0"),
            ("SOFT_DPI", "0"),
            ("FILE_PARSE_TYPE", "0"),
            ("RATTA_ETMD", "0"),
            ("APP_VERSION", "0"),
            ("FILE_ID", &file),
            ("FILE_RECOGN_TYPE", "0"),
            ("FILE_RECOGN_LANGUAGE", "none"),
            ("PDFSTYLE", "none"),
            ("PDFSTYLEMD5", "0"),
            ("STYLEUSAGETYPE", "0"),
            ("HIGHLIGHTINFO", "0"),
            ("HORIZONTAL_CHECK", "0"),
            ("IS_OLD_APPLY_EQUIPMENT", "1"),
            ("ANTIALIASING_CONVERT", "2"),
        ]);
        let mut notebook = Notebook { kind: "note".into(), version: 20260016, header, footer: fields(&[("COVER_0", "0"), ("DIRTY", "0")]), ..Notebook::default() };
        notebook.styles.push((notebook.white().into(), notebook.clear()));
        notebook
    }

    /// The name of the white paper on this tablet.
    fn white(&self) -> &'static str {
        if self.size().0 == 1920 { "style_white_a5x2" } else { "style_white" }
    }

    /// A bitmap with nothing on it.
    fn clear(&self) -> Vec<u8> {
        rle::encode(&vec![rle::CLEAR; self.size().0 * self.size().1])
    }

    /// A page of white paper with nothing on it, to fill and push onto `pages`.
    pub fn blank(&self) -> Page {
        let info: Vec<LayerInfo> = [3, 2, 1, 0, -1]
            .map(|id| LayerInfo {
                id,
                name: ["Background Layer".into(), "Main Layer".into(), format!("Layer {id}")][(id + 1).min(2) as usize].clone(),
                background: id < 0,
                allow_add: id < 0,
                current: id == 0,
                visible: true,
                deleted: id > 0,
                allow_up: false,
                allow_down: false,
            })
            .into();
        let page = fields(&[
            ("PAGESTYLE", self.white()),
            ("PAGESTYLEMD5", "0"),
            ("LAYERINFO", &LayerInfo::text(&info)),
            ("LAYERSEQ", "MAINLAYER,BGLAYER"),
            ("MAINLAYER", "0"),
            ("LAYER1", "0"),
            ("LAYER2", "0"),
            ("LAYER3", "0"),
            ("BGLAYER", "0"),
            ("TOTALPATH", "0"),
            ("THUMBNAILTYPE", "0"),
            ("RECOGNSTATUS", "0"),
            ("RECOGNTEXT", "0"),
            ("RECOGNFILE", "0"),
            ("PAGEID", &id('P')),
            ("RECOGNTYPE", "0"),
            ("RECOGNFILESTATUS", "0"),
            ("RECOGNLANGUAGE", "none"),
            ("EXTERNALLINKINFO", "0"),
            ("IDTABLE", "0"),
            ("ORIENTATION", "1000"),
            ("PAGETEXTBOX", "0"),
            ("DISABLE", "none"),
        ]);
        let layer = |name: &str| Layer { name: name.into(), fields: Layer::fields(name), bitmap: Some(self.clear()) };
        Page { fields: page, layers: vec![layer("MAINLAYER"), layer("BGLAYER")], blocks: Vec::new() }
    }

    pub fn titles(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| item.key.starts_with("TITLE_"))
    }

    pub fn keywords(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| item.key.starts_with("KEYWORD_"))
    }

    pub fn links(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| item.key.starts_with("LINK"))
    }

    /// How many pixels wide and high a page is, held upright.
    pub fn size(&self) -> (usize, usize) {
        // The Manta is the one tablet with another screen.
        if get(&self.header, "APPLY_EQUIPMENT") == Some("N5") { (1920, 2560) } else { (1404, 1872) }
    }

    /// The size of page `index` as it is stored: on its side, if it was written that way.
    pub fn page_size(&self, index: usize) -> (usize, usize) {
        let (width, height) = self.size();
        if self.pages.get(index).is_some_and(Page::turned) { (height, width) } else { (width, height) }
    }

    /// Whether the bitmaps hold greys of their own between the inks, see `rle::grey`.
    pub fn fine(&self) -> bool {
        self.version >= 20230015
    }

    /// What to multiply the boxes of `Recognised::words` by for pixels of a page.
    pub fn recognition_scale(&self) -> f32 {
        // The recogniser of an A5X saw its 1404 wide page 1920 wide, the reference found.
        if get(&self.header, "APPLY_EQUIPMENT") == Some("A5X") { 11.9 * 1404.0 / 1920.0 } else { 11.9 }
    }

    pub fn read(bytes: &[u8]) -> Result<Notebook, &'static str> {
        let signed = bytes.len() > 28
            && (bytes.starts_with(b"noteSN_FILE_VER_") || bytes.starts_with(b"markSN_FILE_VER_"))
            && bytes[16..24].iter().all(u8::is_ascii_digit);
        if !signed {
            // shortcut: the first Supernote's own format (SN_FILE_ASA_, zlib bitmaps, no
            // layers), which supernote-tool reads, is refused: there is no sample of it to
            // test against. Upgrade when someone has such a notebook.
            return Err("not a Supernote notebook");
        }
        // shortcut: every block is copied as often as the file names it, so a file made to
        // name one large block thousands of times takes that much memory. Share the blocks
        // (or cap the total) before reading notebooks from strangers.
        let ascii = |range: std::ops::Range<usize>| String::from_utf8_lossy(&bytes[range]).into_owned();
        let mut notebook = Notebook { kind: ascii(0..4), version: ascii(16..24).parse().unwrap_or(0), ..Notebook::default() };
        let footer = pairs_at(bytes, number(bytes, bytes.len() - 4).unwrap_or(0));
        notebook.header = pairs_at(bytes, get(&footer, "FILE_FEATURE").and_then(|v| v.parse().ok()).unwrap_or(24));
        let mut pages = Vec::new();
        for (key, value) in footer {
            let address = value.parse().unwrap_or(0);
            let item = || {
                let mut fields = pairs_at(bytes, address);
                let data = get(&fields, data_key(&key)).and_then(|v| block(bytes, v.parse().ok()?)).map(<[u8]>::to_vec);
                set(&mut fields, data_key(&key), "0");
                Item { key: key.clone(), fields, data }
            };
            if key == "FILE_FEATURE" {
            } else if let Some(page) = key.strip_prefix("PAGE").and_then(|n| n.parse::<usize>().ok()) {
                pages.push((page, address));
            } else if key.starts_with("TITLE_") || key.starts_with("KEYWORD_") || key.starts_with("LINK") {
                notebook.items.push(item());
            } else if let Some(name) = key.strip_prefix("STYLE_") {
                notebook.styles.push((name.into(), block(bytes, address).unwrap_or_default().to_vec()));
            } else if key.starts_with("COVER_") {
                notebook.cover = block(bytes, address).map(<[u8]>::to_vec).or(notebook.cover.take());
                notebook.footer.push((key, "0".into()));
            } else {
                notebook.footer.push((key.clone(), if key == "DIRTY" { "0".into() } else { value }));
            }
        }
        pages.sort();
        notebook.pages = pages.into_iter().map(|(_, address)| Page::read(bytes, address)).collect();
        Ok(notebook)
    }

    /// The file. Blocks lie in the order a tablet writes a notebook in one piece: header,
    /// keywords, titles, links, templates, then page after page, the footer, "tail" and where
    /// the footer is.
    pub fn write(&self) -> Vec<u8> {
        let mut out = format!("{:<4.4}SN_FILE_VER_{:08}", self.kind, self.version).into_bytes();
        let header = put_fields(&mut out, &self.header, |_| None);
        let cover = self.cover.as_ref().map(|cover| put(&mut out, cover));
        // In the file the keywords come first, then the titles, then the links, whatever the
        // order of the footer.
        let mut items = vec![String::new(); self.items.len()];
        for sort in ["KEYWORD_", "TITLE_", "LINK"] {
            for (item, address) in self.items.iter().zip(&mut items).filter(|(item, _)| item.key.starts_with(sort)) {
                let data = item.data.as_ref().map_or(0, |data| put(&mut out, data));
                *address = put_fields(&mut out, &item.fields, |key| (key == data_key(&item.key)).then_some(data)).to_string();
            }
        }
        // A template lies in the file once, however many pages are on it.
        let mut templates: Vec<(&[u8], usize)> = self.styles.iter().map(|(_, bitmap)| (&bitmap[..], put(&mut out, bitmap))).collect();
        let mut pages = Vec::new();
        for page in &self.pages {
            let mut lie = Vec::new();
            for layer in &page.layers {
                let bitmap = match &layer.bitmap {
                    None => 0,
                    Some(bitmap) if layer.name == "BGLAYER" => match templates.iter().find(|(known, _)| *known == &bitmap[..]) {
                        Some(&(_, address)) => address,
                        None => {
                            templates.push((bitmap, put(&mut out, bitmap)));
                            templates[templates.len() - 1].1
                        }
                    },
                    Some(bitmap) => put(&mut out, bitmap),
                };
                lie.push((&layer.name[..], put_fields(&mut out, &layer.fields, |key| (key == "LAYERBITMAP").then_some(bitmap))));
            }
            lie.extend(page.blocks.iter().map(|(key, content)| (&key[..], put(&mut out, content))));
            // Every field that says where something lies gets the place, or 0; what the
            // page's fields do not name is named after them.
            let mut fields = page.fields.clone();
            for &(key, _) in &lie {
                if get(&fields, key).is_none() {
                    fields.push((key.into(), "0".into()));
                }
            }
            let mut taken = vec![false; lie.len()];
            pages.push(put_fields(&mut out, &fields, |key| {
                if !LAYERS.contains(&key) && !BLOCKS.contains(&key) {
                    return None;
                }
                let found = (0..lie.len()).find(|&i| lie[i].0 == key && !taken[i]);
                found.inspect(|&i| taken[i] = true).map(|i| lie[i].1).or(Some(0))
            }));
        }
        let mut index: Fields = pages.iter().enumerate().map(|(i, address)| (format!("PAGE{}", i + 1), address.to_string())).collect();
        index.extend(self.items.iter().map(|item| item.key.clone()).zip(items));
        // The footer says "COVER_0:0" for no cover of its own, else where it lies: as
        // "COVER_2" (what supernote-tool writes) unless the file had another name for it.
        let mut covered = false;
        for (key, value) in &self.footer {
            let own = key.starts_with("COVER_") && !std::mem::replace(&mut covered, true);
            index.push(match (own, cover) {
                (true, Some(address)) => (if key == "COVER_0" { "COVER_2".into() } else { key.clone() }, address.to_string()),
                (true, None) => ("COVER_0".into(), "0".into()),
                _ => (key.clone(), value.clone()),
            });
        }
        index.extend(cover.filter(|_| !covered).map(|address| ("COVER_2".to_string(), address.to_string())));
        index.push(("FILE_FEATURE".into(), header.to_string()));
        index.extend(self.styles.iter().zip(&templates).map(|((name, _), (_, address))| (format!("STYLE_{name}"), address.to_string())));
        let footer = put_fields(&mut out, &index, |_| None);
        out.extend(b"tail");
        out.extend((footer as u32).to_le_bytes());
        out
    }

    /// The picture of page `index` (from 0): `page_size(index)` greys, row after row, 255
    /// for white paper. A page written with the tablet on its side comes the way it was
    /// seen then, wider than high. Nothing if a bitmap of the page cannot be read.
    pub fn picture(&self, index: usize) -> Option<Vec<u8>> {
        let page = self.pages.get(index)?;
        let (width, height) = self.page_size(index);
        let mut picture = vec![255; width * height];
        let template = get(&page.fields, "PAGESTYLE").unwrap_or_default();
        let visible = page.visible();
        // LAYERSEQ names the layers from the top one down.
        let order = get(&page.fields, "LAYERSEQ").unwrap_or("MAINLAYER,LAYER1,LAYER2,LAYER3,BGLAYER");
        let layers = order.split(',').rev().filter_map(|name| page.layers.iter().find(|layer| layer.name == name));
        let bitmaps = layers.filter(|layer| visible(&layer.name)).filter_map(|layer| Some((&layer.name[..], layer.bitmap.as_ref()?)));
        // A page from before there were layers is one bitmap.
        // shortcut: tested on one we made only, there is no sample that old; and its other
        // encoding (SN_ASA_COMPRESS) is not read at all. Upgrade when such a notebook turns up.
        let alone = page.blocks.iter().filter(|(key, _)| key == "DATA" && page.layers.is_empty()).map(|(_, data)| ("DATA", data));
        for (name, bitmap) in bitmaps.chain(alone).filter(|(_, bitmap)| !bitmap.is_empty()) {
            if name == "BGLAYER" && template.starts_with("user_") {
                // The user's own template: a PNG. One we cannot read leaves blank paper.
                if let Some((_, _, paper)) = png_greys(bitmap).filter(|&(wide, high, _)| (wide, high) == (width, height)) {
                    picture = paper;
                }
                continue;
            }
            // The white paper of old notebooks counts its runs differently (supernote-tool).
            let blank = name == "BGLAYER" && template == "style_white" && bitmap.len() == 0x140e;
            let mut cursor = 0;
            let whole = rle::runs(bitmap, picture.len(), blank, |colour, length| {
                if let Some(grey) = rle::grey(colour, self.fine()) {
                    picture[cursor..cursor + length].fill(grey);
                }
                cursor += length;
            });
            whole.then_some(())?;
        }
        Some(picture)
    }
}

impl Page {
    fn read(bytes: &[u8], address: usize) -> Page {
        let mut page = Page { fields: pairs_at(bytes, address), ..Page::default() };
        let mut blocks = Vec::new();
        for (key, value) in &mut page.fields {
            let address = value.parse().unwrap_or(0);
            if LAYERS.contains(&&key[..]) {
                if address != 0 {
                    let mut fields = pairs_at(bytes, address);
                    let bitmap = get(&fields, "LAYERBITMAP").and_then(|v| block(bytes, v.parse().ok()?)).map(<[u8]>::to_vec);
                    set(&mut fields, "LAYERBITMAP", "0");
                    page.layers.push(Layer { name: key.clone(), fields, bitmap });
                }
            } else if BLOCKS.contains(&&key[..]) {
                blocks.extend(block(bytes, address).map(|content| (address, key.clone(), content.to_vec())));
            } else {
                continue;
            }
            *value = "0".into();
        }
        blocks.sort();
        page.blocks = blocks.into_iter().map(|(_, key, content)| (key, content)).collect();
        page
    }

    /// The first block of the name `key`.
    pub fn block(&self, key: &str) -> Option<&[u8]> {
        self.blocks.iter().find(|(k, _)| k == key).map(|(_, content)| &content[..])
    }

    /// Whether the page was written with the tablet on its side.
    pub fn turned(&self) -> bool {
        matches!(get(&self.fields, "ORIENTATION"), Some("1090" | "1270"))
    }

    /// The strokes of the page; nothing if it has none, or has records this crate cannot
    /// take apart (the block itself stays in `blocks`, and is written back as it is).
    pub fn strokes(&self) -> Option<Vec<Stroke>> {
        stroke::decode(self.block("TOTALPATH")?)
    }

    /// Gives the page these strokes in place of the ones it had.
    pub fn set_strokes(&mut self, strokes: &[Stroke]) {
        let block = stroke::encode(strokes);
        match self.blocks.iter_mut().find(|(key, _)| key == "TOTALPATH") {
            Some(paths) => paths.1 = block,
            None => self.blocks.push(("TOTALPATH".into(), block)),
        }
    }

    /// Takes the strokes at the places `gone` of `strokes()` off the page and puts `new` after
    /// the ones that stay, numbered on from the highest number there is and as drawn on page
    /// `number` (from 1). The strokes that stay go back byte for byte, and a star that goes
    /// takes its `FIVESTAR` field with it. False, and nothing done, if the page has strokes
    /// this crate cannot take apart or would not write back as they came, or a star to take
    /// off that the fields do not name.
    pub fn change_strokes(&mut self, gone: &[usize], new: Vec<Stroke>, number: u32) -> bool {
        let block = self.block("TOTALPATH");
        let Some(strokes) = block.map_or(Some(Vec::new()), stroke::decode) else { return false };
        if block.is_some_and(|block| stroke::encode(&strokes) != block) {
            return false;
        }
        if gone.is_empty() && new.is_empty() {
            return true;
        }
        let mut fields = self.fields.clone();
        for star in gone.iter().filter_map(|&at| strokes.get(at)).filter(|stroke| stroke.kind == "fiveStarsSignal") {
            let named = star.points.iter().take(5).flatten().map(u32::to_string).collect::<Vec<_>>().join(",") + ",1";
            let Some(at) = fields.iter().position(|(key, value)| key == "FIVESTAR" && *value == named) else { return false };
            fields.remove(at);
        }
        let mut last = strokes.iter().map(|stroke| stroke.number).max().unwrap_or(0);
        let mut all: Vec<Stroke> = strokes.into_iter().enumerate().filter(|(at, _)| !gone.contains(at)).map(|(_, stroke)| stroke).collect();
        for mut stroke in new {
            last += 1;
            (stroke.number, stroke.page) = (last, number);
            all.push(stroke);
        }
        self.fields = fields;
        self.set_strokes(&all);
        true
    }

    /// Hands the pixels of the layer `name` (one of `LAYERS`) to `change`, a colour byte each
    /// (see `rle`) for a page of `size`, and keeps what it leaves as the layer's bitmap.
    /// False, and nothing done, if the page has no such layer with a bitmap of that size (a
    /// user's own template, a PNG, is none).
    pub fn repaint(&mut self, name: &str, size: (usize, usize), change: impl FnOnce(&mut [u8])) -> bool {
        let Some(bitmap) = self.layers.iter_mut().find(|layer| layer.name == name).and_then(|layer| layer.bitmap.as_mut()) else { return false };
        let Some(mut pixels) = rle::decode(bitmap, size.0 * size.1, false) else { return false };
        change(&mut pixels);
        *bitmap = rle::encode(&pixels);
        true
    }

    /// What `LAYERINFO` says of the layers; nothing for a page without it (a `.mark`'s).
    pub fn layer_info(&self) -> Vec<LayerInfo> {
        let text = get(&self.fields, "LAYERINFO").unwrap_or_default();
        // Some notebooks have it in base64 (supernote-tool).
        let plain = text::unbase64(text.as_bytes()).and_then(|bytes| String::from_utf8(bytes).ok());
        let parsed = Json::parse(text).or_else(|| Json::parse(&plain?));
        let flag = |layer: &Json, key: &str| layer.get(key) == Some(&Json::Bool(true));
        let layer = |layer: &Json| LayerInfo {
            id: layer.get("layerId").and_then(Json::number).unwrap_or(0.0) as i32,
            name: layer.get("name").and_then(Json::text).unwrap_or_default().into(),
            background: flag(layer, "isBackgroundLayer"),
            allow_add: flag(layer, "isAllowAdd"),
            current: flag(layer, "isCurrentLayer"),
            visible: flag(layer, "isVisible"),
            deleted: flag(layer, "isDeleted"),
            allow_up: flag(layer, "isAllowUp"),
            allow_down: flag(layer, "isAllowDown"),
        };
        parsed.iter().flat_map(Json::list).map(layer).collect()
    }

    /// Says whether a layer, by its name in `LAYERS`, is to be seen.
    fn visible(&self) -> impl Fn(&str) -> bool {
        let info = self.layer_info();
        // Without LAYERINFO every layer shows. (supernote-tool shows only layers of type
        // MARK then; for the one such sample, a `.mark`, that is the same.)
        move |name| info.is_empty() || info.iter().find(|layer| layer.layer() == name).map_or(name == "MAINLAYER", |layer| layer.visible)
    }

    /// The stars of the page: the numbers of each `FIVESTAR` field, which are the five
    /// corners of the star in the units of `Stroke::points` and a 1.
    pub fn stars(&self) -> Vec<Vec<i64>> {
        let stars = self.fields.iter().filter(|(key, _)| key == "FIVESTAR");
        stars.map(|(_, value)| value.split(',').filter_map(|number| number.parse().ok()).collect()).collect()
    }

    /// Marks the page with a star: `corners` are its five points in pixels of a page of
    /// `size`, in the order the pen goes from one to the next. A tablet stores the star as a
    /// stroke of its own and names it in the page's fields; drawing it into the `MAINLAYER`
    /// bitmap is the caller's. False, and nothing done, if the page has strokes this crate
    /// cannot take apart.
    pub fn add_star(&mut self, size: (usize, usize), corners: [(f32, f32); 5]) -> bool {
        let Some(mut strokes) = self.strokes().or(self.block("TOTALPATH").is_none().then(Vec::new)) else { return false };
        // The one star among the samples is this: pen 5, a pixel wide, closed on its first point.
        let line: Vec<(f32, f32, u16)> = corners.iter().chain(&corners[..1]).map(|&(x, y)| (x, y, 2000)).collect();
        let mut star = Stroke::ink(size, 5, stroke::colour::BLACK, 100, &line);
        star.kind = "fiveStarsSignal".into();
        star.number = strokes.iter().map(|stroke| stroke.number).max().unwrap_or(0) + 1;
        let units: Vec<String> = star.points[..5].iter().flatten().map(u32::to_string).collect();
        self.fields.push(("FIVESTAR".into(), units.join(",") + ",1"));
        strokes.push(star);
        self.set_strokes(&strokes);
        true
    }

    /// What the tablet recognised in the handwriting of the page, piece by piece; nothing if
    /// it has not looked at the page (or wrote what this crate cannot read).
    pub fn recognised(&self) -> Option<Vec<Recognised>> {
        let json = Json::parse(&String::from_utf8_lossy(&text::unbase64(self.block("RECOGNTEXT")?)?))?;
        let text = |json: &Json| json.get("label").and_then(Json::text).unwrap_or_default().to_string();
        let word = |word: &Json| {
            let side = |key: &str| Some(word.get("bounding-box")?.get(key)?.number()? as f32);
            (text(word), (|| Some([side("x")?, side("y")?, side("width")?, side("height")?]))())
        };
        let piece = |piece: &Json| Recognised {
            kind: piece.get("type").and_then(Json::text).unwrap_or_default().into(),
            text: text(piece),
            words: piece.get("words").map(|words| words.list().iter().map(word).collect()).unwrap_or_default(),
        };
        Some(json.get("elements")?.list().iter().map(piece).collect())
    }

    /// The recognised writing of the page as text, a line per piece.
    pub fn text(&self) -> String {
        let pieces = self.recognised().unwrap_or_default();
        pieces.iter().filter(|piece| piece.kind == "Text").map(|piece| &piece.text[..]).collect::<Vec<_>>().join("\n")
    }
}

impl Layer {
    /// The fields of a new layer `name`.
    pub fn fields(name: &str) -> Fields {
        fields(&[
            ("LAYERTYPE", "NOTE"),
            ("LAYERPROTOCOL", "RATTA_RLE"),
            ("LAYERNAME", name),
            ("LAYERPATH", "0"),
            ("LAYERBITMAP", "0"),
            ("LAYERVECTORGRAPH", "0"),
            ("LAYERRECOGN", "0"),
        ])
    }
}

impl LayerInfo {
    /// The layer's name in `LAYERS`.
    pub fn layer(&self) -> String {
        match self.id {
            _ if self.background => "BGLAYER".into(),
            0 => "MAINLAYER".into(),
            id => format!("LAYER{id}"),
        }
    }

    /// The value of `LAYERINFO` for these layers: JSON, but with `#` for the colons.
    pub fn text(layers: &[LayerInfo]) -> String {
        let layer = |layer: &LayerInfo| {
            let name = layer.name.replace('\\', "\\\\").replace('"', "\\\"");
            format!(
                "{{\"layerId\"#{},\"name\"#\"{name}\",\"isBackgroundLayer\"#{},\"isAllowAdd\"#{},\"isCurrentLayer\"#{},\"isVisible\"#{},\"isDeleted\"#{},\"isAllowUp\"#{},\"isAllowDown\"#{}}}",
                layer.id, layer.background, layer.allow_add, layer.current, layer.visible, layer.deleted, layer.allow_up, layer.allow_down
            )
        };
        format!("[{}]", layers.iter().map(layer).collect::<Vec<_>>().join(","))
    }
}

impl Item {
    /// A title on `page` (from 1) in the rectangle `rect` (x, y, width, height in pixels).
    /// `style` is 1, three digits for the grey behind the title and three for the grey of
    /// its writing: 1000254 white on black, 1157254, 1201000, and 1000000 for hatching.
    /// `bitmap` is the picture of the rectangle for the list of titles.
    pub fn title(page: usize, rect: [u32; 4], style: u32, bitmap: Vec<u8>) -> Item {
        let place = rect.map(|side| side.to_string()).join(",");
        Item {
            key: format!("TITLE_{page:04}{:04}{:04}", rect[1], rect[0]),
            fields: fields(&[
                ("TITLESEQNO", "0"),
                ("TITLELEVEL", "1"),
                ("TITLERECT", &place),
                ("TITLERECTORI", &place),
                ("TITLEBITMAP", "0"),
                ("TITLEPROTOCOL", "RATTA_RLE"),
                ("TITLESTYLE", &style.to_string()),
            ]),
            data: Some(bitmap),
        }
    }

    /// A keyword on `page` (from 1) in the rectangle `rect`: the word and where it stands.
    pub fn keyword(page: usize, rect: [u32; 4], word: &str) -> Item {
        let place = rect.map(|side| side.to_string()).join(",");
        Item {
            key: format!("KEYWORD_{page:04}{:04}", rect[1]),
            fields: fields(&[
                ("KEYWORDPAGE", &page.to_string()),
                ("KEYWORDSEQNO", "0"),
                ("KEYWORDRECT", &place),
                ("KEYWORDRECTORI", &place),
                ("KEYWORDSITE", "0"),
                ("KEYWORDLEN", &word.len().to_string()),
                ("KEYWORD", word),
            ]),
            data: Some(word.as_bytes().to_vec()),
        }
    }

    /// A link on `page` (from 1) in the rectangle `rect`, made now. `kind` is 0 for a page
    /// of a notebook, 1 for a notebook, 2 for a document, 4 for the web; `file` is the path
    /// on the tablet (/storage/emulated/0/Note/...) or the address; `file_id` and `page_id`
    /// are the `FILE_ID` and `PAGEID` it leads to, or "none"; `bitmap` is the picture of
    /// the rectangle.
    pub fn link(page: usize, rect: [u32; 4], kind: u32, file: &str, file_id: &str, page_id: &str, bitmap: Vec<u8>) -> Item {
        // The time as twenty digits, down to the microsecond: an id without its ends.
        let time = &id('L')[1..21];
        let place = rect.map(|side| side.to_string()).join(",");
        Item {
            key: format!("LINKO_{page:04}{:04}{:04}{:04}{:04}", rect[1], rect[0], rect[3], rect[2]),
            fields: fields(&[
                ("LINKTYPE", &kind.to_string()),
                ("LINKINOUT", "0"),
                ("LINKBITMAP", "0"),
                ("LINKSTYLE", "20000000"),
                ("LINKTIMESTAMP", time),
                ("LINKRECT", &place),
                ("LINKRECTORI", &place),
                ("LINKPROTOCAL", "RATTA_RLE"),
                ("LINKFILE", &text::base64(file.as_bytes())),
                ("LINKFILEID", file_id),
                ("PAGEID", page_id),
                ("OBJPAGE", "0"),
                ("FONTSIZE", "0.000000"),
                ("FONTPATH", "none"),
                ("FULLTEXT", "none"),
                ("SHOWTEXT", "none"),
                ("ANTI", "1"),
                ("BOLD", "0"),
                ("ITALIC", "0"),
            ]),
            data: Some(bitmap),
        }
    }

    /// The page it is on, from 1.
    pub fn page(&self) -> Option<usize> {
        self.key.split_once('_')?.1.get(..4)?.parse().ok()
    }

    /// Moves it to another page: the page is part of its name.
    pub fn set_page(&mut self, page: usize) {
        if let Some((kind, place)) = self.key.split_once('_').filter(|(_, place)| place.len() >= 4) {
            self.key = format!("{kind}_{page:04}{}", &place[4..]);
        }
        if self.key.starts_with("KEYWORD_") {
            set(&mut self.fields, "KEYWORDPAGE", page.to_string());
        }
    }

    /// Its rectangle: x, y, width, height in pixels. (The fields have a second one, `...RECTORI`,
    /// the rectangle as it was first drawn, which its name in the footer is made from; a
    /// tablet may have tightened this one around the ink since.)
    pub fn rect(&self) -> Option<[u32; 4]> {
        let place = ["TITLERECT", "KEYWORDRECT", "LINKRECT"].iter().find_map(|key| get(&self.fields, key))?;
        let sides: Vec<u32> = place.split(',').filter_map(|side| side.parse().ok()).collect();
        sides.try_into().ok()
    }

    /// Where a link leads: the path or address behind `LINKFILE`.
    pub fn target(&self) -> Option<String> {
        String::from_utf8(text::unbase64(get(&self.fields, "LINKFILE")?.as_bytes())?).ok()
    }

    /// A keyword's word.
    pub fn word(&self) -> Option<String> {
        self.key.starts_with("KEYWORD_").then(|| String::from_utf8_lossy(self.data.as_deref().unwrap_or_default()).trim_matches('\0').trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_of_a_block() {
        // An empty value, a colon in a value, text between, a key without a value, and an end
        // that is missing.
        assert_eq!(pairs(b"<A:1><B:><C:x:y>junk<D><E:2><F:3"), fields(&[("A", "1"), ("B", ""), ("C", "x:y"), ("E", "2")]));
        assert_eq!(pairs(b"<:1><<G:1>>"), fields(&[("G", "1")]));
        let mut some = fields(&[("A", "1"), ("A", "2")]);
        set(&mut some, "A", "3");
        set(&mut some, "B", "4");
        assert_eq!((get(&some, "A"), get(&some, "B"), get(&some, "C"), some.len()), (Some("3"), Some("4"), None, 3));
        // A block: none at 0, none that runs past the end.
        let bytes = [9, 9, 9, 9, 2, 0, 0, 0, 7, 8, 5, 0, 0, 0, 1];
        assert_eq!((block(&bytes, 4), block(&bytes, 0), block(&bytes, 10), block(&bytes, 13), block(&bytes, usize::MAX)), (Some(&[7, 8][..]), None, None, None, None));
    }

    #[test]
    fn ids() {
        let (file, page) = (id('F'), id('P'));
        assert!(file.starts_with("F20") && page.starts_with("P20") && file.len() == 33, "{file}");
        assert!(file[1..21].bytes().all(|b| b.is_ascii_digit()) && file[21..].bytes().all(|b| b.is_ascii_alphanumeric()), "{file}");
        let (month, day, hour): (u32, u32, u32) = (file[5..7].parse().unwrap(), file[7..9].parse().unwrap(), file[9..11].parse().unwrap());
        assert!((1..=12).contains(&month) && (1..=31).contains(&day) && hour < 24, "{file}");
        assert_ne!(file[21..], page[21..]);
    }

    #[test]
    fn layers_named() {
        let page = Notebook::new("N6").blank();
        // What a Nomad writes for a new page, to the letter.
        let main = r##"{"layerId"#0,"name"#"Main Layer","isBackgroundLayer"#false,"isAllowAdd"#false,"isCurrentLayer"#true,"isVisible"#true,"isDeleted"#false,"isAllowUp"#false,"isAllowDown"#false}"##;
        let text = get(&page.fields, "LAYERINFO").unwrap();
        assert!(text.starts_with(r##"[{"layerId"#3,"name"#"Layer 3","isBackgroundLayer"#false,"isAllowAdd"#false,"isCurrentLayer"#false,"isVisible"#true,"isDeleted"#true,"##));
        assert!(text.contains(main) && text.ends_with(r##"{"layerId"#-1,"name"#"Background Layer","isBackgroundLayer"#true,"isAllowAdd"#true,"isCurrentLayer"#false,"isVisible"#true,"isDeleted"#false,"isAllowUp"#false,"isAllowDown"#false}]"##));
        let info = page.layer_info();
        assert_eq!(info.iter().map(LayerInfo::layer).collect::<Vec<_>>(), ["LAYER3", "LAYER2", "LAYER1", "MAINLAYER", "BGLAYER"]);
        assert_eq!(LayerInfo::text(&info), text);
        // Some notebooks have it in base64, and with JSON's own colons; a name may have quotes.
        let mut odd = Page::default();
        let named = LayerInfo { name: "a \"b\" \\ #c".into(), ..info[3].clone() };
        set(&mut odd.fields, "LAYERINFO", text::base64(LayerInfo::text(std::slice::from_ref(&named)).replace("\"#", "\":").as_bytes()));
        assert_eq!(odd.layer_info(), [named]);
        assert!(Page::default().layer_info().is_empty());
        // Hidden is hidden; a layer LAYERINFO does not know shows only if it is the main one.
        let mut hidden = info.clone();
        hidden[3].visible = false;
        hidden.remove(2);
        set(&mut odd.fields, "LAYERINFO", LayerInfo::text(&hidden));
        let visible = odd.visible();
        assert_eq!(["MAINLAYER", "LAYER1", "LAYER2", "BGLAYER"].map(visible), [false, false, true, true]);
    }

    #[test]
    fn items() {
        let mut title = Item::title(3, [120, 45, 300, 60], 1000254, vec![1, 2]);
        assert_eq!((&title.key[..], title.page(), title.rect()), ("TITLE_000300450120", Some(3), Some([120, 45, 300, 60])));
        assert_eq!((get(&title.fields, "TITLERECTORI"), get(&title.fields, "TITLESTYLE")), (Some("120,45,300,60"), Some("1000254")));
        title.set_page(12);
        assert_eq!((&title.key[..], title.page(), title.word(), title.target()), ("TITLE_001200450120", Some(12), None, None));
        let mut keyword = Item::keyword(1, [5, 1544, 40, 30], "árvíz");
        assert_eq!((&keyword.key[..], get(&keyword.fields, "KEYWORDLEN"), keyword.word().as_deref()), ("KEYWORD_00011544", Some("7"), Some("árvíz")));
        keyword.set_page(2);
        assert_eq!((&keyword.key[..], get(&keyword.fields, "KEYWORDPAGE")), ("KEYWORD_00021544", Some("2")));
        let link = Item::link(2, [118, 1253, 743, 132], 0, "/storage/emulated/0/Note/a.note", "F1", "P1", Vec::new());
        assert_eq!((&link.key[..], link.rect()), ("LINKO_00021253011801320743", Some([118, 1253, 743, 132])));
        assert_eq!((link.target().as_deref(), get(&link.fields, "LINKFILEID"), get(&link.fields, "PAGEID")), (Some("/storage/emulated/0/Note/a.note"), Some("F1"), Some("P1")));
        assert!(get(&link.fields, "LINKTIMESTAMP").is_some_and(|time| time.len() == 20 && time.starts_with("20")));
        assert_eq!((Item::default().page(), Item::default().rect()), (None, None));
    }

    #[test]
    fn recognised_text() {
        let json = r#"{"elements":[{"label":"Hello there","type":"Text","words":[{"bounding-box":{"height":4.5,"width":10,"x":1.5,"y":2},"label":"Hello"},{"label":" "},{"label":"there"}]},{"type":"Raw Content"},{"label":"more","type":"Text"}],"type":"Raw Content"}"#;
        let mut page = Page::default();
        assert_eq!((page.recognised(), page.text()), (None, String::new()));
        page.blocks.push(("RECOGNTEXT".into(), text::base64(json.as_bytes()).into_bytes()));
        let pieces = page.recognised().unwrap();
        assert_eq!((pieces.len(), &pieces[0].kind[..], &pieces[0].text[..], &pieces[1].kind[..]), (3, "Text", "Hello there", "Raw Content"));
        assert_eq!(pieces[0].words, [("Hello".to_string(), Some([1.5, 2.0, 10.0, 4.5])), (" ".to_string(), None), ("there".to_string(), None)]);
        assert_eq!(page.text(), "Hello there\nmore");
        // Looked at, and nothing found; and not what we know.
        page.blocks[0].1 = text::base64(br#"{"elements":[],"type":"Raw Content"}"#).into_bytes();
        assert_eq!(page.recognised(), Some(Vec::new()));
        page.blocks[0].1 = b"***".to_vec();
        assert_eq!(page.recognised(), None);
        // An A5X's boxes are of a wider page.
        let mut old = Notebook::new("A5X");
        assert!((Notebook::new("N6").recognition_scale() - 11.9).abs() < 1e-6 && (old.recognition_scale() - 8.701875).abs() < 1e-4);
        assert_eq!((old.size(), old.fine()), ((1404, 1872), true));
        old.version = 20220011;
        assert!(!old.fine());
    }

    #[test]
    fn strokes_and_pixels_changed_in_place() {
        let notebook = Notebook::new("N6");
        let (size, mut page) = (notebook.size(), notebook.blank());
        let line = |y: f32| Stroke::ink(size, stroke::pen::INK, stroke::colour::BLACK, 300, &[(100.0, y, 2000), (300.0, y, 2000)]);
        // A page without strokes takes new ones, and nothing asked is nothing done.
        let untouched = page.clone();
        assert!(page.change_strokes(&[], Vec::new(), 1) && page == untouched);
        assert!(page.change_strokes(&[], vec![line(100.0), line(200.0)], 4));
        assert!(page.add_star(size, [(10.0, 10.0), (20.0, 30.0), (0.0, 18.0), (20.0, 18.0), (0.0, 30.0)]));
        let before = page.strokes().unwrap();
        assert_eq!(before.iter().map(|stroke| (stroke.number, stroke.page)).collect::<Vec<_>>(), [(1, 4), (2, 4), (3, 1)]);
        // A tablet's record with something in it that we do not know stays as it is; the new
        // stroke is numbered after the highest, whatever the order.
        let mut theirs = before.clone();
        theirs[1].record = theirs[1].encode();
        let end = theirs[1].record.len() - 1;
        theirs[1].record[end] = 9;
        (theirs[0].number, theirs[1].number) = (7, 2);
        page.set_strokes(&theirs);
        let theirs = page.strokes().unwrap();
        assert!(page.change_strokes(&[0], vec![line(300.0)], 2));
        let after = page.strokes().unwrap();
        assert_eq!(after.iter().map(|stroke| (stroke.number, stroke.page)).collect::<Vec<_>>(), [(2, 4), (3, 1), (8, 2)]);
        assert!(after[0] == theirs[1] && after[0].record[end] == 9 && after[1] == theirs[2] && page.stars().len() == 1);
        // The star goes with its field; one the fields do not name stays, and so does all else.
        let mut unnamed = page.clone();
        unnamed.fields.retain(|(key, _)| key != "FIVESTAR");
        let kept = unnamed.clone();
        assert!(!unnamed.change_strokes(&[1], Vec::new(), 2) && unnamed == kept);
        assert!(page.change_strokes(&[1], Vec::new(), 2) && page.stars().is_empty() && page.strokes().unwrap().len() == 2);
        // Strokes that cannot be taken apart are not added to.
        let mut broken = page.clone();
        broken.blocks[0].1.push(0);
        let kept = broken.clone();
        assert!(!broken.change_strokes(&[], vec![line(400.0)], 1) && broken == kept);

        // A layer's pixels: changed where asked, the same bytes where not.
        let clear = page.layers[0].bitmap.clone();
        assert!(page.repaint("MAINLAYER", size, |_| {}) && page.layers[0].bitmap == clear);
        assert!(page.repaint("MAINLAYER", size, |pixels| pixels[5 * size.0 + 7] = rle::BLACK));
        let pixels = rle::decode(page.layers[0].bitmap.as_ref().unwrap(), size.0 * size.1, false).unwrap();
        assert_eq!((pixels[5 * size.0 + 7], pixels.iter().filter(|&&pixel| pixel != rle::CLEAR).count()), (rle::BLACK, 1));
        // No such layer, and not a bitmap of that size.
        let kept = page.clone();
        assert!(!page.repaint("LAYER1", size, |_| {}) && !page.repaint("MAINLAYER", (size.1, size.0 + 1), |_| {}) && page == kept);
    }

    #[test]
    fn covers_changes_and_old_pages() {
        let mut notebook = Notebook::new("N6");
        notebook.pages.push(notebook.blank());
        // A cover gets a name of its own in the footer and keeps it; none is "COVER_0:0".
        notebook.cover = Some(vec![1, 2, 3]);
        let bytes = notebook.write();
        let footer = String::from_utf8_lossy(&bytes[bytes.len() - 150..]).into_owned();
        assert!(footer.contains("<COVER_2:") && !footer.contains("COVER_0"), "{footer}");
        let mut read = Notebook::read(&bytes).unwrap();
        assert_eq!((read.cover.as_deref(), get(&read.footer, "COVER_2")), (Some(&[1, 2, 3][..]), Some("0")));
        assert!(read.write() == bytes);
        read.cover = None;
        assert_eq!(get(&Notebook::read(&read.write()).unwrap().footer, "COVER_0"), Some("0"));
        // A file with changes appended reads as the tidy one.
        let at = bytes.windows(9).rposition(|window| window == b"<DIRTY:0>").unwrap();
        let mut dirty = bytes.clone();
        dirty[at + 7] = b'7';
        assert_eq!(Notebook::read(&dirty).unwrap(), Notebook::read(&bytes).unwrap());
        // A block the page's fields do not name is named when written.
        let mut page = notebook.blank();
        page.fields.retain(|(key, _)| key != "TOTALPATH");
        page.set_strokes(&[]);
        notebook.pages = vec![page];
        let read = Notebook::read(&notebook.write()).unwrap();
        assert_eq!((read.pages[0].strokes(), read.pages[0].fields.last().map(|field| &field.0[..])), (Some(Vec::new()), Some("TOTALPATH")));
        // A page from before there were layers is one bitmap.
        let mut old = Notebook::new("N6");
        old.pages.push(Page { fields: fields(&[("DATA", "0")]), layers: Vec::new(), blocks: vec![("DATA".into(), rle::encode(&vec![rle::BLACK; 1404 * 1872]))] });
        let old = Notebook::read(&old.write()).unwrap();
        assert_eq!(old.picture(0), Some(vec![0; 1404 * 1872]));
    }
}
