// SPDX-License-Identifier: Apache-2.0
//! An EPUB taken apart: the archive, `META-INF/container.xml`, the package file (title, the
//! chapters in reading order, the cover), the contents list (`nav` of EPUB 3, else `toc.ncx`
//! of EPUB 2, else the chapters' own headings), and every chapter's XHTML as a list of
//! [`Block`]s: what the book says, without how its makers wanted it to look.
//!
//! shortcut: the book's CSS is ignored altogether; a table is its cells one under the other;
//! a picture in the middle of a line gets a line of its own; `<pre>` keeps its line breaks but
//! not its spaces. Books locked with DRM do not open.

use crate::{picture, pointer::{self, Trail}, store::Place, Entry};
use hypher::Lang;
use quick_xml::{escape::resolve_html5_entity, events::{BytesStart, Event}, Reader, XmlVersion};
use std::{collections::HashMap, io::{Cursor, Read}};
use ui::Face;

/// The most that is unpacked of one file, and of all chapters together: a damaged or hostile
/// archive must not fill the memory.
const MOST: u64 = 64 << 20;
const MOST_TEXT: usize = 256 << 20;

/// Letters that stay together on a line. `glue`: no space before it (it goes on in the
/// middle of a word, in another face); `line`: it starts a new line. Soft hyphens stay in
/// `text`: a line may end there, else they are not seen. `lang`: whose rules divide it.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub lang: Option<Lang>,
    pub face: Face,
    pub glue: bool,
    pub line: bool,
}

/// One thing in a chapter. The pieces of text, pictures and gaps of a chapter are counted
/// through from 0: that number is how a place in the book is remembered.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// A paragraph, or with `head` 1 to 3 a heading; `indent` counts the lists and quotes it
    /// is in, `mark` is the bullet or number before a list's item.
    Text { pieces: Vec<Piece>, head: u8, indent: u8, mark: String },
    /// A picture, by its name in the archive, and its size.
    Picture { name: String, w: usize, h: usize },
    /// White between two scenes.
    Gap,
}

impl Block {
    /// How many counted things it is.
    pub fn count(&self) -> usize {
        match self {
            Block::Text { pieces, .. } => pieces.len(),
            _ => 1,
        }
    }
}

/// The words of `pieces` with single spaces between.
pub fn words(pieces: &[Piece]) -> String {
    pieces.iter().enumerate().map(|(n, piece)| format!("{}{}", if n > 0 && !piece.glue { " " } else { "" }, piece.text.replace('\u{ad}', ""))).collect()
}

/// The language called `code` ("hu", "en-GB", or in three letters "hun"), if its words can be divided.
///
/// shortcut: Hungarian and English; another one is a feature of `hypher`, a line here and its
/// patterns' licence in `NOTICE`.
fn language(code: &str) -> Option<Lang> {
    match code.trim().split(['-', '_']).next()?.to_ascii_lowercase().as_str() {
        "hu" | "hun" => Some(Lang::Hungarian),
        "en" | "eng" => Some(Lang::English),
        _ => None,
    }
}

#[derive(Debug, Default)]
pub struct Chapter {
    /// Its file's name in the archive.
    pub name: String,
    /// The number of this file in the reading order as KOReader counts, from 1.
    pub fragment: usize,
    pub blocks: Vec<Block>,
    /// The `id`s in it, and the number of the thing each stands before.
    pub anchors: HashMap<String, usize>,
}

pub struct Book {
    pub title: String,
    pub chapters: Vec<Chapter>,
    pub contents: Vec<Entry>,
    /// The cover picture's name in the archive.
    pub cover: Option<String>,
    zip: zip::ZipArchive<Cursor<Vec<u8>>>,
}

/// A reader that goes on where a strict one would stop: books are full of small mistakes.
fn reader(text: &str) -> Reader<&[u8]> {
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    (config.check_end_names, config.allow_unmatched_ends, config.allow_dangling_amp) = (false, true, true);
    reader
}

/// A tag's name without its prefix, in small letters.
fn name(tag: impl AsRef<str>) -> String {
    tag.as_ref().rsplit(':').next().unwrap_or_default().to_ascii_lowercase()
}

/// The value of the attribute called `wanted` (whatever its prefix).
fn attr(tag: &BytesStart, wanted: &str) -> Option<String> {
    let found = tag.html_attributes().map_while(Result::ok).find(|attr| name(attr.key) == wanted)?;
    Some(found.normalized_value_with(XmlVersion::Implicit1_0, 1, resolve_html5_entity).map_or_else(|_| found.value.to_string(), |value| value.into_owned()))
}

/// What an event says in letters: text as it stands, `&eacute;` and `&#337;` as the letter.
fn said(event: &Event) -> Option<String> {
    match event {
        Event::Text(text) => Some(text.to_string()),
        Event::CData(text) => Some(text.to_string()),
        Event::GeneralRef(entity) => Some(match entity.resolve_char_ref() {
            Ok(Some(letter)) => letter.to_string(),
            _ => resolve_html5_entity(entity).map_or_else(|| format!("&{};", &**entity), str::to_string),
        }),
        _ => None,
    }
}

/// Where `href`, written in the file `base`, leads: the file's name in the archive and what
/// follows the `#`. "%20" is a space, ".." a folder up.
fn resolve(base: &str, href: &str) -> (String, String) {
    let (path, anchor) = href.split_once('#').unwrap_or((href, ""));
    if path.is_empty() {
        return (base.to_string(), anchor.to_string());
    }
    let mut bytes = Vec::new();
    let mut rest = path.as_bytes();
    while let [first, tail @ ..] = rest {
        let code = (*first == b'%').then(|| tail.get(..2).and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok())).flatten();
        bytes.push(code.unwrap_or(*first));
        rest = if code.is_some() { &tail[2..] } else { tail };
    }
    let path = String::from_utf8_lossy(&bytes);
    let mut parts: Vec<&str> = if path.starts_with('/') { Vec::new() } else { base.split('/').collect() };
    parts.pop();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    (parts.join("/"), anchor.to_string())
}

/// What the package file says.
#[derive(Default)]
struct Package {
    title: String,
    lang: Option<Lang>,
    /// By `id`: the file's name in the archive, its kind, its properties.
    items: HashMap<String, (String, String, String)>,
    spine: Vec<String>,
    /// The `id`s of the EPUB 2 contents file and of the cover picture.
    ncx: String,
    cover: String,
}

fn package(text: &str, base: &str) -> Package {
    let (mut package, mut reader, mut in_title, mut in_lang) = (Package::default(), reader(text), false, false);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag) | Event::Empty(tag)) => {
                let get = |wanted: &str| attr(&tag, wanted).unwrap_or_default();
                match name(tag.name()).as_str() {
                    "title" => in_title = package.title.is_empty(),
                    "language" => in_lang = true,
                    "item" => drop(package.items.insert(get("id"), (resolve(base, &get("href")).0, get("media-type"), get("properties")))),
                    "itemref" => package.spine.push(get("idref")),
                    "spine" => package.ncx = get("toc"),
                    "meta" if get("name") == "cover" => package.cover = get("content"),
                    _ => {}
                }
            }
            Ok(Event::End(_)) => (in_title, in_lang) = (false, false),
            Ok(Event::Eof) | Err(_) => break,
            Ok(event) => {
                if let (true, Some(text)) = (in_title, said(&event)) {
                    package.title += &text;
                } else if let (true, Some(text)) = (in_lang, said(&event)) {
                    package.lang = package.lang.or(language(&text));
                }
            }
        }
    }
    package.title = package.title.split_whitespace().collect::<Vec<_>>().join(" ");
    package
}

/// A contents list as its file has it: how deep, the title, the file and the place in it.
type Listed = Vec<(usize, String, String, String)>;

/// The contents of an EPUB 3 `nav` file: the links in its `<nav epub:type="toc">`.
fn nav(text: &str, base: &str) -> Listed {
    let (mut listed, mut reader) = (Listed::new(), reader(text));
    let (mut inside, mut depth, mut link) = (false, 0usize, None::<(String, String)>);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => match name(tag.name()).as_str() {
                "nav" => inside = attr(&tag, "type").is_some_and(|kind| kind.contains("toc")),
                "ol" if inside => depth += 1,
                "a" if inside => link = Some((attr(&tag, "href").unwrap_or_default(), String::new())),
                _ => {}
            },
            Ok(Event::End(tag)) => match name(tag.name()).as_str() {
                "nav" => inside = false,
                "ol" => depth = depth.saturating_sub(1),
                "a" => {
                    if let Some((href, title)) = link.take() {
                        let (file, anchor) = resolve(base, &href);
                        listed.push((depth.saturating_sub(1), title, file, anchor));
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            Ok(event) => {
                if let (Some(link), Some(text)) = (&mut link, said(&event)) {
                    link.1 += &text;
                }
            }
        }
    }
    listed
}

/// The contents of an EPUB 2 `toc.ncx`: its `navPoint`s, one inside the other.
fn ncx(text: &str, base: &str) -> Listed {
    let (mut listed, mut reader) = (Listed::new(), reader(text));
    let (mut open, mut label) = (Vec::<usize>::new(), false);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag) | Event::Empty(tag)) => match name(tag.name()).as_str() {
                "navpoint" => {
                    listed.push((open.len(), String::new(), String::new(), String::new()));
                    open.push(listed.len() - 1);
                }
                "text" => label = true,
                "content" => {
                    if let (Some(&top), Some(src)) = (open.last(), attr(&tag, "src")) {
                        (listed[top].2, listed[top].3) = resolve(base, &src);
                    }
                }
                _ => {}
            },
            Ok(Event::End(tag)) => match name(tag.name()).as_str() {
                "navpoint" => drop(open.pop()),
                "text" => label = false,
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            Ok(event) => {
                if let (true, Some(&top), Some(text)) = (label, open.last(), said(&event)) {
                    listed[top].1 += &text;
                }
            }
        }
    }
    listed
}

/// Tags that end the paragraph before them and begin one of their own.
const BLOCKS: [&str; 27] = [
    "p", "div", "li", "dt", "dd", "td", "th", "tr", "table", "section", "article", "aside", "header", "footer", "nav", "figure", "figcaption", "caption", "body", "address", "center", "dl", "main",
    "details", "summary", "hgroup", "pre",
];

/// Makes a chapter's blocks while its XHTML is read through.
struct Maker<'a> {
    chapter: Chapter,
    /// How large the picture of that name is, if it is one that can be shown.
    sizes: &'a mut dyn FnMut(&str) -> Option<(usize, usize)>,
    /// The paragraph being read, and how many counted things stand before it.
    pieces: Vec<Piece>,
    count: usize,
    /// Inside so many of each: headings (its level), bold, italics, quotes, lists (0: bullets, else
    /// the next number), what is not shown, `<pre>`.
    head: u8,
    bold: u32,
    italic: u32,
    quote: u8,
    lists: Vec<u32>,
    hidden: u32,
    pre: u32,
    mark: String,
    /// Since the last letter: a space was read, a line break was asked for, an `id` was met.
    space: bool,
    line: bool,
    fresh: bool,
    /// The book's language, then that of each open element that names its own: the element, how
    /// many of that name are open inside it, the language.
    langs: Vec<(String, u32, Option<Lang>)>,
}

impl<'a> Maker<'a> {
    fn new(file: &str, lang: Option<Lang>, sizes: &'a mut dyn FnMut(&str) -> Option<(usize, usize)>) -> Self {
        let chapter = Chapter { name: file.to_string(), ..Chapter::default() };
        Maker { chapter, sizes, pieces: Vec::new(), count: 0, head: 0, bold: 0, italic: 0, quote: 0, lists: Vec::new(), hidden: 0, pre: 0, mark: String::new(), space: false, line: false, fresh: false, langs: vec![(String::new(), 0, lang)] }
    }

    /// The number that the next counted thing gets.
    fn next(&self) -> usize {
        self.count + self.pieces.len()
    }

    fn text(&mut self, text: &str) {
        if self.hidden > 0 {
            return;
        }
        for letter in text.chars() {
            match letter {
                '\n' if self.pre > 0 => (self.space, self.line) = (true, true),
                ' ' | '\t' | '\n' | '\r' | '\u{c}' => self.space = true,
                '\u{ad}' => {
                    if let (false, false, Some(last)) = (self.space, self.line, self.pieces.last_mut()) {
                        last.text.push(letter);
                    }
                }
                // Marks without width: nothing to draw.
                '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}' => {}
                _ => {
                    // A no-break space (and the like) keeps its words together: it stays in the piece.
                    let letter = if letter.is_whitespace() && !ui::text::has(letter) { '\u{a0}' } else { letter };
                    // shortcut: bold and italic together are bold, add the fourth font file if a book needs both.
                    let face = if self.bold > 0 || self.head > 0 { Face::Bold } else if self.italic > 0 { Face::Italic } else { Face::Regular };
                    let line = std::mem::take(&mut self.line) && !self.pieces.is_empty();
                    let glue = !std::mem::take(&mut self.space) && !self.pieces.is_empty() && !line;
                    match self.pieces.last_mut() {
                        Some(last) if glue && last.face == face && !self.fresh => last.text.push(letter),
                        _ => self.pieces.push(Piece { text: letter.to_string(), lang: self.langs.last().and_then(|lang| lang.2), face, glue, line }),
                    }
                    self.fresh = false;
                }
            }
        }
    }

    /// The paragraph so far is complete.
    fn flush(&mut self) {
        let pieces = std::mem::take(&mut self.pieces);
        (self.space, self.line) = (false, false);
        if pieces.is_empty() {
            return;
        }
        // A paragraph of nothing but a no-break space is how many books leave a line empty.
        if pieces.iter().all(|piece| piece.text.trim().is_empty()) {
            return self.gap();
        }
        self.count += pieces.len();
        self.chapter.blocks.push(Block::Text { pieces, head: self.head, indent: (self.quote + self.lists.len() as u8).min(4), mark: std::mem::take(&mut self.mark) });
    }

    fn gap(&mut self) {
        if !matches!(self.chapter.blocks.last(), None | Some(Block::Gap)) {
            self.chapter.blocks.push(Block::Gap);
            self.count += 1;
        }
    }

    fn start(&mut self, tag: &BytesStart, base: &str, empty: bool) {
        let name = name(tag.name());
        if let Some(id) = attr(tag, "id").or_else(|| attr(tag, "name").filter(|_| name == "a")) {
            let next = self.next();
            self.chapter.anchors.entry(id).or_insert(next);
            self.fresh = true;
        }
        if !empty {
            if let Some(code) = attr(tag, "lang") {
                self.langs.push((name.clone(), 0, language(&code)));
            } else if let Some(last) = self.langs.last_mut().filter(|last| last.0 == name) {
                last.1 += 1;
            }
        }
        match name.as_str() {
            "br" => self.line = true,
            "hr" => {
                self.flush();
                self.gap();
            }
            "img" | "image" => {
                let Some(src) = attr(tag, "src").or_else(|| attr(tag, "href")) else { return };
                let name = resolve(base, &src).0;
                if let Some((w, h)) = (self.sizes)(&name).filter(|&(w, h)| w >= 8 && h >= 8) {
                    self.flush();
                    self.chapter.blocks.push(Block::Picture { name, w, h });
                    self.count += 1;
                }
            }
            name if BLOCKS.contains(&name) => {
                self.flush();
                match name {
                    "li" => {
                        self.mark = match self.lists.last_mut() {
                            None | Some(0) => "•".to_string(),
                            Some(number) => {
                                *number += 1;
                                format!("{}.", *number - 1)
                            }
                        }
                    }
                    "pre" if !empty => self.pre += 1,
                    _ => {}
                }
            }
            _ if empty => {}
            "head" | "script" | "style" => self.hidden += 1,
            "b" | "strong" => self.bold += 1,
            "i" | "em" | "cite" | "dfn" | "var" => self.italic += 1,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                self.head = (name.as_bytes()[1] - b'0').min(3);
            }
            "blockquote" => {
                self.flush();
                self.quote = (self.quote + 1).min(4);
            }
            "ul" | "ol" => {
                self.flush();
                self.lists.push((name == "ol") as u32);
            }
            _ => {}
        }
    }

    fn end(&mut self, name: &str) {
        match name {
            "head" | "script" | "style" => self.hidden = self.hidden.saturating_sub(1),
            "b" | "strong" => self.bold = self.bold.saturating_sub(1),
            "i" | "em" | "cite" | "dfn" | "var" => self.italic = self.italic.saturating_sub(1),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                self.head = 0;
            }
            "blockquote" => {
                self.flush();
                self.quote = self.quote.saturating_sub(1);
            }
            "ul" | "ol" => {
                self.flush();
                self.lists.pop();
            }
            name if BLOCKS.contains(&name) => {
                self.flush();
                match name {
                    "li" => self.mark.clear(),
                    "pre" => self.pre = self.pre.saturating_sub(1),
                    _ => {}
                }
            }
            _ => {}
        }
        match self.langs.last_mut().filter(|last| last.0 == name) {
            Some((_, 0, _)) => drop(self.langs.pop()),
            Some((_, inside, _)) => *inside -= 1,
            None => {}
        }
    }
}

/// A chapter's XHTML as blocks. `file` is its name in the archive, `lang` the book's language,
/// `sizes` tells how large a picture is. What follows a mistake the reader cannot pass is left out.
pub fn chapter(text: &str, file: &str, lang: Option<Lang>, sizes: &mut dyn FnMut(&str) -> Option<(usize, usize)>) -> Chapter {
    let mut maker = Maker::new(file, lang, sizes);
    let mut reader = reader(text.trim_start_matches('\u{feff}'));
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => maker.start(&tag, file, false),
            Ok(Event::Empty(tag)) => maker.start(&tag, file, true),
            Ok(Event::End(tag)) => maker.end(&name(tag.name())),
            Ok(Event::Eof) | Err(_) => break,
            Ok(event) => {
                if let Some(text) = said(&event) {
                    maker.text(&text);
                }
            }
        }
    }
    maker.flush();
    if maker.chapter.blocks.last() == Some(&Block::Gap) {
        maker.chapter.blocks.pop();
    }
    maker.chapter
}

/// Where in a chapter's XHTML the things are that `chapter` makes of it with the same `sizes`.
pub fn trail(text: &str, file: &str, sizes: &mut dyn FnMut(&str) -> Option<(usize, usize)>) -> Trail {
    let (mut maker, mut trail) = (Maker::new(file, None, sizes), Trail::default());
    let mut reader = reader(text.trim_start_matches('\u{feff}'));
    loop {
        let event = match reader.read_event() {
            Ok(Event::Eof) | Err(_) => break trail,
            Ok(event) => event,
        };
        match &event {
            Event::Start(tag) | Event::Empty(tag) => {
                let (name, empty) = (name(tag.name()), matches!(event, Event::Empty(_)));
                let block = BLOCKS.contains(&&*name) || ["h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "ul", "ol", "hr"].contains(&&*name);
                trail.open(&name, block, maker.next());
                let blocks = maker.chapter.blocks.len();
                maker.start(tag, file, empty);
                if ["img", "image", "hr"].contains(&&*name) && maker.chapter.blocks[blocks..].last().is_some_and(|last| matches!(last, Block::Picture { .. } | Block::Gap)) {
                    trail.is(maker.next() - 1);
                }
                trail.empty(&name, empty);
            }
            Event::End(tag) => {
                let name = name(tag.name());
                trail.close(&name);
                maker.end(&name);
            }
            event => match said(event) {
                Some(text) => {
                    for letter in text.chars() {
                        let next = maker.next();
                        let before = trail.letter(letter, matches!(event, Event::GeneralRef(_)), next);
                        maker.text(letter.encode_utf8(&mut [0; 4]));
                        if maker.next() > next {
                            trail.word(next, before);
                        }
                    }
                }
                None => trail.cut(),
            },
        }
    }
}

impl Book {
    /// The trail through a chapter. It is made when it is asked for: it takes as long as reading the
    /// chapter did, and nobody needs it to read.
    pub fn trail(&mut self, chapter: usize) -> Option<Trail> {
        let (name, blocks) = self.chapters.get(chapter).map(|chapter| (chapter.name.clone(), &chapter.blocks))?;
        let sizes: HashMap<String, (usize, usize)> = blocks.iter().filter_map(|block| if let Block::Picture { name, w, h } = block { Some((name.clone(), (*w, *h))) } else { None }).collect();
        Some(trail(&self.text(&name)?, &name, &mut |name| sizes.get(name).copied()))
    }

    /// `place` as KOReader writes it (see `pointer`).
    pub fn pointer(&mut self, place: Place) -> Option<String> {
        let way = self.trail(place.0)?.way(place.1);
        Some(format!("/body/DocFragment[{}]/{}", self.chapters[place.0].fragment, way.unwrap_or("body[1].0".into())))
    }

    /// The place that KOReader means by `pointer`.
    pub fn place(&mut self, pointer: &str) -> Option<Place> {
        let (fragment, way) = pointer::split(pointer)?;
        let chapter = self.chapters.iter().position(|chapter| chapter.fragment == fragment)?;
        Some((chapter, self.trail(chapter)?.item(way).unwrap_or(0)))
    }

    /// The file called `name` in the archive, or its first `most` bytes.
    fn part(&mut self, name: &str, most: u64) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        self.zip.by_name(name).ok()?.take(most).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    pub fn file(&mut self, name: &str) -> Option<Vec<u8>> {
        self.part(name, MOST)
    }

    fn text(&mut self, name: &str) -> Option<String> {
        Some(String::from_utf8_lossy(&self.file(name)?).into_owned())
    }

    /// Reads the EPUB in `file`; `named` is its title if the book gives none.
    pub fn read(file: Vec<u8>, named: &str) -> Result<Book, String> {
        let zip = zip::ZipArchive::new(Cursor::new(file)).map_err(|e| format!("not an archive: {e}"))?;
        let mut book = Book { title: String::new(), chapters: Vec::new(), contents: Vec::new(), cover: None, zip };
        let container = book.text("META-INF/container.xml").ok_or("no META-INF/container.xml")?;
        let mut reader = reader(&container);
        let root = loop {
            match reader.read_event() {
                Ok(Event::Start(tag) | Event::Empty(tag)) if name(tag.name()) == "rootfile" => break attr(&tag, "full-path").unwrap_or_default(),
                Ok(Event::Eof) | Err(_) => return Err("no package named in container.xml".into()),
                _ => {}
            }
        };
        let root = resolve("", &root).0;
        let package = package(&book.text(&root).ok_or("the package file is missing")?, &root);
        book.title = if package.title.is_empty() { named.to_string() } else { package.title.clone() };

        let (mut sizes, mut read) = (HashMap::<String, Option<(usize, usize)>>::new(), 0);
        // KOReader counts only what is declared as XHTML, or everything where nothing is; there or not.
        let xhtml = |kind: &str| kind == "application/xhtml+xml";
        let (strict, mut fragment) = (package.spine.iter().filter_map(|id| package.items.get(id)).any(|item| xhtml(&item.1)), 0);
        for id in &package.spine {
            let Some((file, kind, _)) = package.items.get(id) else { continue };
            let counted = !strict || xhtml(kind);
            fragment += counted as usize;
            if !kind.contains("html") && !file.ends_with("html") && !file.ends_with(".htm") {
                continue;
            }
            let Some(text) = book.text(file) else { continue };
            read += text.len();
            if read > MOST_TEXT {
                return Err("too much text".into());
            }
            // A picture's size stands in its first bytes; only if not, all of it is unpacked.
            let mut size = |name: &str| *sizes.entry(name.to_string()).or_insert_with(|| picture::size(&book.part(name, 256 << 10)?).or_else(|| picture::size(&book.file(name)?)));
            let chapter = chapter(&text, file, package.lang, &mut size);
            book.chapters.push(Chapter { fragment: if counted { fragment } else { 0 }, ..chapter });
        }
        if book.chapters.iter().all(|chapter| chapter.blocks.is_empty()) {
            return Err("no chapter with anything in it".into());
        }

        let kinds = |wanted: &dyn Fn(&(String, String, String)) -> bool| package.items.values().find(|item| wanted(item)).map(|item| item.0.clone());
        let mut listed = Listed::new();
        if let Some(file) = kinds(&|item| item.2.split_whitespace().any(|property| property == "nav")) {
            listed = nav(&book.text(&file).unwrap_or_default(), &file);
        }
        if listed.is_empty() {
            if let Some(file) = package.items.get(&package.ncx).map(|item| item.0.clone()).or_else(|| kinds(&|item| item.1 == "application/x-dtbncx+xml")) {
                listed = ncx(&book.text(&file).unwrap_or_default(), &file);
            }
        }
        for (depth, title, file, anchor) in listed {
            let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
            if let (Some(chapter), false) = (book.chapters.iter().position(|chapter| chapter.name == file), title.is_empty()) {
                book.contents.push(Entry { title, depth: depth.min(3), place: (chapter, book.chapters[chapter].anchors.get(&anchor).copied().unwrap_or(0)) });
            }
        }
        if book.contents.is_empty() {
            // No list in the book: the first heading of each chapter stands for it.
            for (number, chapter) in book.chapters.iter().enumerate() {
                let mut before = 0;
                for block in &chapter.blocks {
                    if let Block::Text { pieces, head: 1..=3, .. } = block {
                        book.contents.push(Entry { title: words(pieces), depth: 0, place: (number, before) });
                        break;
                    }
                    before += block.count();
                }
            }
        }

        let picture = |item: &&(String, String, String)| item.1.starts_with("image/");
        let cover = package.items.values().find(|item| picture(item) && item.2.split_whitespace().any(|property| property == "cover-image"));
        let cover = cover.or_else(|| package.items.get(&package.cover).filter(picture));
        book.cover = cover.or_else(|| package.items.iter().find(|(id, item)| picture(item) && id.to_lowercase().contains("cover")).map(|(_, item)| item)).map(|item| item.0.clone());
        Ok(book)
    }
}
