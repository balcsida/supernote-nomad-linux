// SPDX-License-Identifier: Apache-2.0
//! The reader, proven on documents made here: a small PDF written out by hand (text, an
//! outline, a picture) and a small EPUB (headings, Hungarian text, lists, a picture, contents
//! in both the new and the old way). Screens are touched where they are drawn.
//!
//! For a look at the screens: `READER_SHOTS=/some/folder cargo test --release screens`, then
//! `ffmpeg -i NAME.ppm NAME.png`. For a look at a real document and how long its pages take,
//! see `a_real_document`.

use super::*;
use epub::{Block, Book, Piece};
use layout::{Part, Sheet};
use std::{
    io::Write as _,
    sync::{atomic::{AtomicU32, Ordering}, Arc, Mutex},
    time::Instant,
};
use ui::{Face, Image, Type};

const LYING: (i32, i32) = (1872, 1404);
/// Text sizes in half points, from small to large.
const LOOKS: [i32; 4] = [18, 21, 24, 28];

fn sized(half_points: i32) -> Style {
    Style::default().with(Set::Size, half_points)
}

/// A PDF of `pages` pages of that size in points: a heading and lines of text on each, a
/// picture on the second, an outline of three lines (the second under the first, and led to
/// its page by a name), a title in UTF-16.
fn pdf_file(pages: usize, (w, h): (i32, i32)) -> Vec<u8> {
    let hex = |text: &str| format!("<FEFF{}>", text.encode_utf16().map(|unit| format!("{unit:04X}")).collect::<String>());
    let stream = |dict: &str, data: &[u8]| [format!("<< {dict} /Length {} >>\nstream\n", data.len()).as_bytes(), data, b"\nendstream"].concat();
    let (page, lines) = (|n: usize| 6 + 2 * n, 6 + 2 * pages);
    let picture: Vec<u8> = (0..64 * 64).map(|at| ((at % 64) * 2 + (at / 64) * 2) as u8).collect();
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R /Outlines 3 0 R /Names << /Dests << /Names [(picture) [{} 0 R /Fit]] >> >> >>", page(1)).into_bytes(),
        format!("<< /Type /Pages /Kids [{}] /Count {pages} >>", (0..pages).map(|n| format!("{} 0 R", page(n))).collect::<Vec<_>>().join(" ")).into_bytes(),
        format!("<< /Type /Outlines /First {lines} 0 R /Last {} 0 R /Count 3 >>", lines + 2).into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        stream("/Type /XObject /Subtype /Image /Width 64 /Height 64 /ColorSpace /DeviceGray /BitsPerComponent 8", &picture),
    ];
    for n in 0..pages {
        let mut text = format!("BT /F1 22 Tf 72 {} Td (Part {} of the trial document) Tj ET\nBT /F1 11 Tf 72 {} Td 16 TL\n", h - 90, n + 1, h - 130);
        for line in 0..((h - 420) / 16).max(1) {
            text += &format!("(Line {} of page {}: a lamp, a kettle, nine grey stones and the sound of rain on a tin roof.) Tj T*\n", line + 1, n + 1);
        }
        text += "ET\n";
        if n == 1 {
            text += "q 200 0 0 200 72 60 cm /Im1 Do Q\n";
        }
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /Font << /F1 4 0 R >> /XObject << /Im1 5 0 R >> >> /Contents {} 0 R >>", page(n) + 1).into_bytes());
        objects.push(stream("", text.as_bytes()));
    }
    objects.push(format!("<< /Title {} /Parent 3 0 R /Next {} 0 R /First {} 0 R /Last {} 0 R /Count 1 /Dest [{} 0 R /Fit] >>", hex("Első rész"), lines + 2, lines + 1, lines + 1, page(0)).into_bytes());
    objects.push(format!("<< /Title (The picture) /Parent {lines} 0 R /A << /S /GoTo /D (picture) >> >>").into_bytes());
    objects.push(format!("<< /Title (Last words) /Parent 3 0 R /Prev {lines} 0 R /Dest [{} 0 R /XYZ 0 {h} 0] >>", page(pages - 1)).into_bytes());
    objects.push(format!("<< /Title {} >>", hex("Próba – egy kis PDF")).into_bytes());

    let (mut file, mut starts) = (b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec(), Vec::new());
    for (n, object) in objects.iter().enumerate() {
        starts.push(file.len());
        file.extend([format!("{} 0 obj\n", n + 1).as_bytes(), object, b"\nendobj\n"].concat());
    }
    let table = file.len();
    file.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    starts.iter().for_each(|start| file.extend(format!("{start:010} 00000 n \n").bytes()));
    file.extend(format!("trailer\n<< /Size {} /Root 1 0 R /Info {} 0 R >>\nstartxref\n{table}\n%%EOF\n", objects.len() + 1, objects.len()).bytes());
    file
}

/// A PNG file of greys: slanted bands over a slope from dark to light.
fn png_file(width: u32, height: u32) -> Vec<u8> {
    let pixels: Vec<u8> = (0..width * height).map(|at| ((at % width) * 200 / width + if ((at % width + at / width) / 24).is_multiple_of(2) { 40 } else { 0 }) as u8).collect();
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
    file
}

/// The first chapter's XHTML: headings, numbered paragraphs, letters written as entities, a
/// list of each kind, a quote, a line break, a picture, and things that must not be shown.
fn first_chapter() -> String {
    let mut text = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml">
<head><title>Nem látszik</title><style>p { color: red; font-family: "Nem Számít" }</style></head>
<body>
<h1 id="top">Első fejezet</h1>
<h2>A kikötő</h2>
<p>Az öreg hajós a kikötő fölött lakott, egy szűk, kőlépcsős utcában. Reggelente <b>erős kávét</b> főzött, és <i>hosszan</i> nézte a vizet, ameddig a köd engedte.</p>
<p>&bdquo;J&oacute; reggelt, Ilka n&eacute;ni!&rdquo; &ndash; k&ouml;sz&ouml;nt &#337; mindig, &#x171;zve a s&ouml;t&eacute;tet&hellip;</p>
<p>T&#369;z&nbsp;&amp;&nbsp;v&iacute;z: fél<b>kövér</b>szó.</p>
"#,
    );
    for n in 1..=36 {
        text += &format!("<p>{n}§ A hetedik napon megjött a szél, és a zsalukat rázta. Ő csak ült a küszöbön, űrmértékkel mérte a lisztet, írt egy sort a füzetbe – „még {n} zsák” –, aztán újra a tengert figyelte.</p>\n");
    }
    text += r#"<h2 id="lista">A lista</h2>
<ul><li>első tétel</li><li>második tétel, amely elég hosszú ahhoz, hogy több sorba törjön, mert a hasáb nem végtelenül széles, és ez így van jól</li></ul>
<ol><li>kötél</li><li>vitorlavászon</li></ol>
<blockquote><p>A tenger nem felejt, csak vár.</p></blockquote>
<p>Sor egy<br/>sor kettő</p>
<hr/>
<p><img src="../images/pic.png" alt="kép"/></p>
<p>https://pelda.example/egy/nagyon/hosszu/cim/amely/sehol/sem/torik/es/ezert/a/sor/vegen/kell/eltorni/mert/kulonben/kilogna/a/hasabbol/ami/nem/szep/latvany/egy/konyvoldalon</p>
<script>nem.latszik()</script>
</body></html>"#;
    text
}

/// An EPUB of three chapters. `new`: with the `nav` contents of EPUB 3, else with `toc.ncx`.
/// `cover`: with a cover picture.
fn epub_file(new: bool, cover: bool) -> Vec<u8> {
    let chapter = |title: &str, id: &str, words: &str| {
        let body: String = (1..=12).map(|n| format!("<p>{n}§ {words}</p>\n")).collect();
        format!("<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>x</title></head><body><h1>{title}</h1>\n{body}<p id=\"{id}\">Vége.</p></body></html>")
    };
    // The files are listed in another order than they are read in.
    let package = format!(
        r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>A sz&#233;l &#233;s a k&#337;</dc:title><dc:creator>Senki</dc:creator>{}</metadata>
<manifest>
<item id="c3" href="text/ch%203.xhtml" media-type="application/xhtml+xml"/>
<item id="c2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
<item id="c1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
<item id="pic" href="images/pic.png" media-type="image/png"/>
{}{}
</manifest>
<spine{}><itemref idref="c1"/><itemref idref="c2"/><itemref idref="c3"/></spine>
</package>"#,
        if cover && !new { r#"<meta name="cover" content="front"/>"# } else { "" },
        if cover { format!(r#"<item id="front" href="images/front.png" media-type="image/png"{}/>"#, if new { r#" properties="cover-image""# } else { "" }) } else { String::new() },
        if new { r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"# } else { r#"<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"# },
        if new { "" } else { r#" toc="ncx""# },
    );
    let nav = r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
<nav epub:type="landmarks"><ol><li><a href="text/ch2.xhtml">Nem ez</a></li></ol></nav>
<nav epub:type="toc"><h1>Tartalom</h1><ol>
<li><a href="text/ch1.xhtml">Első fejezet</a><ol><li><a href="text/ch1.xhtml#lista">A  <span>lista</span></a></li></ol></li>
<li><a href="text/ch2.xhtml">Második &ndash; a vihar</a></li>
<li><a href="text/ch%203.xhtml#vege">Harmadik fejezet, amelynek olyan hosszú a címe, hogy a tartalomjegyzék sorában el sem fér</a></li>
</ol></nav></body></html>"#;
    let ncx = r#"<?xml version="1.0"?><ncx xmlns="http://www.daisy.org/z3986/2005/ncx/"><docTitle><text>Nem ez</text></docTitle><navMap>
<navPoint id="a" playOrder="1"><navLabel><text>Első fejezet</text></navLabel><content src="text/ch1.xhtml"/>
<navPoint id="b" playOrder="2"><navLabel><text>A lista</text></navLabel><content src="text/ch1.xhtml#lista"/></navPoint></navPoint>
<navPoint id="c" playOrder="3"><navLabel><text>Második &#8211; a vihar</text></navLabel><content src="text/ch2.xhtml"/></navPoint>
<navPoint id="d" playOrder="4"><content src="text/ch%203.xhtml#vege"/><navLabel><text>Harmadik fejezet</text></navLabel></navPoint>
</navMap></ncx>"#;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut put = |name: &str, data: &[u8], packed: bool| {
        let how = if packed { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
        zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(how)).unwrap();
        zip.write_all(data).unwrap();
    };
    put("mimetype", b"application/epub+zip", false);
    put("META-INF/container.xml", br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#, true);
    put("OEBPS/content.opf", package.as_bytes(), true);
    put(if new { "OEBPS/nav.xhtml" } else { "OEBPS/toc.ncx" }, if new { nav } else { ncx }.as_bytes(), true);
    put("OEBPS/text/ch1.xhtml", first_chapter().as_bytes(), true);
    put("OEBPS/text/ch2.xhtml", chapter("Második – a vihar", "x", "Éjfélre a hullámok átcsaptak a mólón; a lámpás őre fütyült, mintha mi sem történt volna.").as_bytes(), true);
    put("OEBPS/text/ch 3.xhtml", chapter("Harmadik fejezet", "vege", "Reggelre elült a szél. A kövek között üvegszilánk csillogott, zöld és víztiszta.").as_bytes(), true);
    put("OEBPS/images/pic.png", &png_file(300, 200), false);
    if cover {
        put("OEBPS/images/front.png", &png_file(600, 800), true);
    }
    zip.finish().unwrap().into_inner()
}

use std::io::Cursor;

static COUNT: AtomicU32 = AtomicU32::new(0);

/// A made-up tablet: a folder with one document and the place where things are remembered,
/// the reader, and the screen it draws on.
struct Tablet {
    root: PathBuf,
    name: String,
    reader: Reader,
    screen: Image,
}

/// A folder of a test's own.
fn folder() -> PathBuf {
    let root = std::env::temp_dir().join(format!("reader-test-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(&root).unwrap();
    root
}

impl Tablet {
    fn new(name: &str, file: &[u8], size: (i32, i32)) -> Self {
        let root = folder();
        fs::write(root.join(name), file).unwrap();
        let mut reader = Reader::new(&root.join(name), &root.join("state/reader"));
        // A document opens with its bar, which holds the way out; the tests start from the bare page.
        assert_eq!(reader.screen, Screen::Bar);
        reader.screen = Screen::Page;
        let mut tablet = Self { root, name: name.to_string(), reader, screen: Image::new(size.0, size.1) };
        tablet.draw();
        tablet
    }

    /// The program is started anew, on a screen of that size.
    fn again(&mut self, size: (i32, i32)) {
        self.reader = Reader::new(&self.root.join(&self.name), &self.root.join("state/reader"));
        self.reader.screen = Screen::Page;
        self.screen = Image::new(size.0, size.1);
        self.draw();
    }

    fn draw(&mut self) {
        self.reader.draw(&mut self.screen.canvas());
        self.settle();
    }

    /// Waits until the PDF pages that were asked for, and a book's next page, are drawn.
    fn settle(&mut self) {
        let since = Instant::now();
        while self.reader.wait().is_some() {
            assert!(since.elapsed() < Duration::from_secs(60), "a page takes too long");
            std::thread::sleep(Duration::from_millis(2));
            self.reader.tick(&mut self.screen.canvas());
        }
    }

    fn swipe(&mut self, from: (i32, i32), to: (i32, i32)) {
        self.reader.release(&mut self.screen.canvas(), from, to, Duration::from_millis(80));
        self.settle();
    }

    fn tap(&mut self, x: i32, y: i32) {
        self.swipe((x, y), (x, y));
    }

    /// Sets how pages look, back to the bare page.
    fn look(&mut self, style: Style) {
        self.reader.act(Act::Look(style));
        self.reader.act(Act::Page);
        self.draw();
    }

    /// Touches the middle of what is drawn to do `act`.
    fn press(&mut self, act: Act) {
        let place = self.reader.spots.iter().rev().find(|(_, does)| *does == act).unwrap_or_else(|| panic!("nothing on the screen does {act:?}")).0;
        self.tap(place.x + place.w / 2, place.y + place.h / 2);
    }

    /// Types on the keyboard as it is drawn: digits, and `\n` for enter.
    fn type_in(&mut self, text: &str) {
        let (w, h) = self.screen.size();
        for letter in text.chars() {
            match "123456789 0".find(letter).map(|key| key as i32) {
                Some(key) => self.tap(w * (key % 3 * 2 + 1) / 8, h - KEYS + KEYS * (key / 3 * 2 + 1) / 8),
                None => self.tap(w * 7 / 8, h - KEYS / 4),
            }
        }
    }

    /// The words on the EPUB page shown.
    fn words(&self) -> String {
        said(&self.reader.sheets[self.reader.at])
    }

    /// The screen must hold nothing but the four quick greys; with `READER_SHOTS` set it is
    /// written there for a look.
    fn shot(&mut self, name: &str) {
        let canvas = self.screen.canvas();
        assert!(canvas.pixels().iter().all(|pixel| [0, 0x0055_5555, 0x00aa_aaaa, WHITE].contains(pixel)), "{name}: a grey the panel is slow to show");
        if let Some(folder) = std::env::var_os("READER_SHOTS") {
            fs::write(Path::new(&folder).join(format!("{name}.ppm")), canvas.ppm()).unwrap();
        }
    }

    fn ink(&self) -> usize {
        self.screen.pixels().iter().filter(|&&pixel| pixel != WHITE).count()
    }
}

impl Drop for Tablet {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A page's words, without the spaces.
fn said(sheet: &Sheet) -> String {
    sheet.parts.iter().filter_map(|part| if let Part::Text { text, .. } = part { Some(text.replace(' ', "")) } else { None }).collect()
}

fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn book(new: bool) -> Book {
    Book::read(epub_file(new, true), "named").unwrap()
}

#[test]
fn an_epub_is_read_in_the_order_of_its_spine_with_its_contents() {
    for new in [true, false] {
        let book = book(new);
        assert_eq!(book.title, "A szél és a kő");
        assert_eq!(book.chapters.iter().map(|chapter| chapter.name.as_str()).collect::<Vec<_>>(), ["OEBPS/text/ch1.xhtml", "OEBPS/text/ch2.xhtml", "OEBPS/text/ch 3.xhtml"]);
        assert_eq!(book.cover.as_deref(), Some("OEBPS/images/front.png"));
        // Contents: titles put together from their parts, how deep, and where: the file, and
        // in it the thing that carries the id.
        let list = book.chapters[0].anchors["lista"];
        let end = book.chapters[2].anchors["vege"];
        assert!(list > 100 && end > 100);
        let titles: Vec<(&str, usize, Place)> = book.contents.iter().map(|entry| (entry.title.as_str(), entry.depth, entry.place)).collect();
        let third = if new { "Harmadik fejezet, amelynek olyan hosszú a címe, hogy a tartalomjegyzék sorában el sem fér" } else { "Harmadik fejezet" };
        assert_eq!(titles, [("Első fejezet", 0, (0, 0)), ("A lista", 1, (0, list)), ("Második – a vihar", 0, (1, 0)), (third, 0, (2, end))]);
        // The id stands before the heading it is on.
        let mut before = 0;
        let heading = book.chapters[0].blocks.iter().find(|block| {
            before += block.count();
            matches!(block, Block::Text { head: 2, pieces, .. } if epub::words(pieces) == "A lista")
        });
        assert_eq!(before - heading.unwrap().count(), list);
    }
    // Without a contents file, the chapters' headings stand in; without a title, the file's name.
    let plain = zipped(&[
        ("META-INF/container.xml", r#"<container><rootfiles><rootfile full-path="p.opf"/></rootfiles></container>"#),
        ("p.opf", r#"<package><manifest><item id="a" href="a.html" media-type="text/html"/><item id="b" href="b.html" media-type="text/html"/></manifest><spine><itemref idref="b"/><itemref idref="a"/><itemref idref="gone"/></spine></package>"#),
        ("a.html", "<html><body><p>Before.</p><h2>Second <b>part</b></h2><p>Text.</p></body></html>"),
        ("b.html", "<html><body><h1>First part</h1><p>Text.</p></body></html>"),
    ]);
    let plain = Book::read(plain, "The file's name").unwrap();
    assert_eq!((plain.title.as_str(), plain.cover.as_deref()), ("The file's name", None));
    assert_eq!(plain.contents, [Entry { title: "First part".into(), depth: 0, place: (0, 0) }, Entry { title: "Second part".into(), depth: 0, place: (1, 1) }]);
}

#[test]
fn letters_entities_and_what_a_chapter_is_made_of() {
    // The typeface has what Hungarian needs.
    assert!("áéíóöőúüűÁÉÍÓÖŐÚÜŰ„”“’‘–—…«»•§".chars().all(ui::text::has));
    let book = book(true);
    let blocks = &book.chapters[0].blocks;
    let texts: Vec<String> = blocks.iter().filter_map(|block| if let Block::Text { pieces, .. } = block { Some(epub::words(pieces).replace('\u{a0}', " ")) } else { None }).collect();
    assert_eq!(&texts[..2], ["Első fejezet", "A kikötő"]);
    assert_eq!(texts[3], "„Jó reggelt, Ilka néni!” – köszönt ő mindig, űzve a sötétet…");
    assert_eq!(texts[4], "Tűz & víz: félkövérszó.");
    // Nothing of the head, the style sheet or a script.
    assert!(texts.iter().all(|text| !text.contains("látszik") && !text.contains("color") && !text.contains("Számít")));
    // Headings by level; bold and italics are kept; a no-break space does not part its
    // words; a word that changes weight in its middle stays one word.
    let Block::Text { pieces, head: 0, .. } = &blocks[2] else { panic!() };
    assert_eq!(pieces.iter().filter(|piece| piece.face == Face::Bold).map(|piece| piece.text.as_str()).collect::<Vec<_>>(), ["erős", "kávét"]);
    assert!(matches!(&blocks[0], Block::Text { head: 1, pieces, .. } if pieces.iter().all(|piece| piece.face == Face::Bold)) && matches!(&blocks[1], Block::Text { head: 2, .. }));
    let Block::Text { pieces, .. } = &blocks[4] else { panic!() };
    assert_eq!(pieces.iter().map(|piece| (piece.text.replace('\u{a0}', " "), piece.face == Face::Bold, piece.glue)).collect::<Vec<_>>(), [("Tűz & víz:".to_string(), false, false), ("fél".into(), false, false), ("kövér".into(), true, true), ("szó.".into(), false, true)]);
    // Lists with their marks, a quote moved in, a line break, a gap for the rule, the picture.
    let marks: Vec<(&str, u8)> = blocks.iter().filter_map(|block| if let Block::Text { mark, indent, .. } = block { Some((mark.as_str(), *indent)) } else { None }).filter(|(mark, indent)| !mark.is_empty() || *indent > 0).collect();
    assert_eq!(marks, [("•", 1), ("•", 1), ("1.", 1), ("2.", 1), ("", 1)]);
    assert!(blocks.iter().any(|block| matches!(block, Block::Text { pieces, .. } if pieces.len() == 4 && pieces[2].line && !pieces[1].line)));
    let tail: Vec<&Block> = blocks.iter().rev().take(3).collect();
    assert!(matches!(tail[..], [Block::Text { .. }, Block::Picture { w: 300, h: 200, .. }, Block::Gap]), "{tail:?}");
    assert_eq!(book.chapters[0].anchors["top"], 0);
}

#[test]
fn pages_keep_to_the_column_and_lose_nothing() {
    let book = book(true);
    for (width, height) in [UPRIGHT, LYING] {
        for style in LOOKS.map(sized) {
            let column = layout::column(width, height, &style);
            assert!(column.x >= 118 && column.x + column.w <= width - 118 && column.y >= 100 && column.y + column.h <= height - 100, "margins of a centimetre or more");
            for (number, chapter) in book.chapters.iter().enumerate() {
                let sheets = layout::chapter(&chapter.blocks, number, width, height, &style);
                assert!(sheets.len() > 1 || number > 0);
                for (n, sheet) in sheets.iter().enumerate() {
                    assert!(!sheet.parts.is_empty() && sheet.chapter == number && (n == 0 || sheet.first > sheets[n - 1].first));
                    for part in &sheet.parts {
                        let (place, bottom) = match part {
                            Part::Text { x, y, kind, text, .. } => (Rect::new(*x, *y, kind.width(text), kind.px), kind.px * 11 / 10),
                            Part::Picture { place, .. } => (*place, place.h),
                        };
                        assert!(place.x >= column.x && place.x + place.w <= column.x + column.w, "{part:?} leaves the column {column:?}");
                        assert!(place.y >= column.y && place.y + bottom <= column.y + column.h + 4, "{part:?} leaves the page {column:?}");
                    }
                }
                // Every word and mark once, in order; every picture once.
                let wanted: String = chapter.blocks.iter().filter_map(|block| if let Block::Text { pieces, mark, .. } = block { Some(format!("{mark}{}", epub::words(pieces))) } else { None }).collect();
                assert_eq!(sheets.iter().map(said).collect::<String>(), wanted.replace(' ', ""));
                let pictures = |sheets: &[Sheet]| sheets.iter().flat_map(|sheet| &sheet.parts).filter(|part| matches!(part, Part::Picture { .. })).count();
                assert_eq!(pictures(&sheets), chapter.blocks.iter().filter(|block| matches!(block, Block::Picture { .. })).count());
            }
        }
    }
}

#[test]
fn a_paragraph_is_set_like_in_a_book() {
    let book = book(true);
    let sheets = layout::chapter(&book.chapters[0].blocks, 0, UPRIGHT.0, UPRIGHT.1, &Style::default());
    let column = layout::column(UPRIGHT.0, UPRIGHT.1, &Style::default());
    let lines = |sheet: &Sheet| sheet.parts.iter().filter_map(|part| if let Part::Text { x, y, kind, text, .. } = part { Some((*x, *y, *kind, text.clone())) } else { None }).collect::<Vec<_>>();
    let first = lines(&sheets[0]);
    // The chapter's heading stands lower than a page's first line, larger and bold; the
    // paragraph after a heading begins at the margin, the next one is drawn in.
    assert!(first[0].1 > column.y + 100 && first[0].2.px > 60 && first[0].2.face == Face::Bold && first[0].3 == "Első fejezet");
    assert!(first[1].2.px > 44 && first[1].2.px < first[0].2.px);
    let start = |words: &str| first.iter().find(|line| line.3.starts_with(words)).unwrap_or_else(|| panic!("no line begins with {words}")).0;
    assert_eq!((start("Az öreg"), start("„Jó reggelt"), start("1§")), (column.x, column.x + 44, column.x + 44));
    // Lines are well filled: the first reaches into the last quarter, the longest nearly to the edge.
    let second = first.iter().position(|line| line.3.starts_with("Az öreg")).unwrap();
    assert!(first[second].0 + first[second].2.width(&first[second].3) > column.x + column.w * 3 / 4);
    assert!(first.iter().map(|line| line.0 + line.2.width(&line.3)).max().unwrap() > column.x + column.w * 19 / 20);
    // Bold words are their own run in the bold face, on the same line as their neighbours.
    let bold = first.iter().find(|line| line.3.starts_with("erős")).unwrap();
    assert!(bold.2.face == Face::Bold && first.iter().any(|line| line.1 == bold.1 && line.2.face == Face::Regular));
    // Lines of a paragraph stand at even steps.
    let ys: Vec<i32> = first.iter().filter(|line| line.2.px == 44 && line.2.face == Face::Regular).map(|line| line.1).collect();
    assert!(ys.windows(2).all(|pair| pair[1] == pair[0] || pair[1] - pair[0] >= 63));
    // A list's mark hangs left of its text; a quote is moved in.
    let all: Vec<_> = sheets.iter().flat_map(lines).collect();
    let (mark, item) = (all.iter().position(|line| line.3 == "•").unwrap(), all.iter().find(|line| line.3.starts_with("első tétel")).unwrap());
    assert!(all[mark].0 < item.0 && all[mark].0 >= column.x && all[mark].1 == item.1 && item.0 == column.x + 66);
    assert_eq!(all.iter().find(|line| line.3.starts_with("A tenger nem")).unwrap().0, column.x + 66);
    // A break in a paragraph starts a line; the long address is broken into several.
    let (one, two) = (all.iter().find(|line| line.3 == "Sor egy").unwrap(), all.iter().find(|line| line.3 == "sor kettő").unwrap());
    assert!(two.1 > one.1 && two.0 == one.0);
    assert!(all.iter().filter(|line| line.3.contains("/")).count() >= 3);
}

/// A line as it is drawn: where it begins and ends, and what it says.
struct Line {
    left: i32,
    right: i32,
    text: String,
}

/// The lines of an XHTML body in a language, page by page, upright, at that text size.
fn set(body: &str, lang: Option<hypher::Lang>, size: i32) -> Vec<Vec<Line>> {
    let chapter = epub::chapter(&format!("<html><body>{body}</body></html>"), "a.xhtml", lang, &mut |_| None);
    let lines = |sheet: &Sheet| {
        let mut lines: Vec<(i32, Line)> = Vec::new();
        for part in &sheet.parts {
            let Part::Text { x, y, kind, text, gap, .. } = part else { continue };
            let right = text.split(' ').map(|word| kind.width(word) as f32).sum::<f32>() + text.matches(' ').count() as f32 * gap;
            let right = x + right.round() as i32;
            match lines.last_mut().filter(|line| line.0 == *y) {
                Some((_, line)) => {
                    assert!(*x >= line.right - 1, "{text} is drawn over {}", line.text);
                    (line.right, line.text) = (right, format!("{}{text}", line.text));
                }
                None => lines.push((*y, Line { left: *x, right, text: text.clone() })),
            }
        }
        lines.into_iter().map(|line| line.1).collect()
    };
    layout::chapter(&chapter.blocks, 0, UPRIGHT.0, UPRIGHT.1, &sized(size)).iter().map(lines).collect()
}

const LONG: &str = "Az öreg toronyőr naplójában megmagyarázhatatlan részletességgel sorakoztak az elhanyagolt kikötőnegyed eseményei, a megszámlálhatatlan hajóérkezéstől a legjelentéktelenebb szélváltozásig, és vég.";

#[test]
fn lines_are_flush_and_words_divided_by_the_rules_of_their_language() {
    use hypher::Lang::{English, Hungarian};
    for size in LOOKS {
        let column = layout::column(UPRIGHT.0, UPRIGHT.1, &sized(size));
        let edge = column.x + column.w;
        let flush = |line: &Line| (line.right - edge).abs() <= 1;
        let mut shorts = Vec::new();
        for (lang, divided) in [(Some(Hungarian), true), (None, false)] {
            let body = format!("<p>{LONG} {LONG}</p><ul><li>{LONG}</li></ul><blockquote>{LONG}</blockquote>");
            let lines: Vec<Line> = set(&body, lang, size).into_iter().flatten().collect();
            let ends: Vec<usize> = (0..lines.len()).filter(|&n| lines[n].text.ends_with("vég.")).collect();
            let last = [ends[ends.len() - 3], ends[ends.len() - 2], ends[ends.len() - 1]];
            // Every line but a paragraph's last reaches the edge, or stays well short of it because
            // stretching would tear it apart, which is rare where words are divided.
            let short: Vec<&Line> = lines.iter().enumerate().filter(|(n, line)| !flush(line) && !last.contains(n)).map(|(_, line)| line).collect();
            assert!(lines.iter().all(|line| line.right <= edge + 1) && short.iter().all(|line| line.right < edge - 60));
            shorts.push(short.len());
            assert!(last.iter().filter(|&&n| flush(&lines[n])).count() < 2);
            let hyphens = lines.iter().filter(|line| line.text.ends_with('-')).count();
            assert!(if divided { hyphens > 2 } else { hyphens == 0 }, "{hyphens} divided words");
            // Without the hyphens and marks it is the text.
            let said: String = lines.iter().map(|line| line.text.trim_end_matches('-').replace(' ', "")).collect();
            assert_eq!(said.replace('•', ""), LONG.replace(' ', "").repeat(4));
        }
        assert!(shorts[0] <= 2 && shorts[0] < shorts[1], "short lines with and without dividing: {shorts:?}");
        // A heading is neither stretched nor divided.
        let heading: Vec<Line> = set(&format!("<h2>{LONG}</h2>"), Some(Hungarian), size).into_iter().flatten().collect();
        assert!(heading.iter().all(|line| !line.text.ends_with('-') && line.left == column.x) && heading.iter().filter(|line| flush(line)).count() < 2);
    }
    // A last line that is nearly full is not stretched either, nor one before a line break: of
    // thirty lengths at most two end at the edge by themselves.
    let edge = UPRIGHT.0 - layout::column(UPRIGHT.0, UPRIGHT.1, &Style::default()).x;
    for (after, back) in [("", 1), ("<br/>x", 2)] {
        let at_edge = |n: &usize| set(&format!("<p>{}{after}</p>", "szél ".repeat(*n)), None, 21)[0].iter().rev().nth(back - 1).unwrap().right >= edge - 1;
        assert!((30..60).filter(at_edge).count() < 3, "last lines are stretched");
    }
    // An element's own language goes before the book's, and ends with it, whatever is inside it.
    let word = "representation ".repeat(60);
    let hyphens = |body: &str, lang| set(body, lang, 21).iter().flatten().filter(|line| line.text.ends_with('-')).count();
    assert_eq!(hyphens(&format!("<p>{word}</p>"), None), 0);
    assert!(hyphens(&format!("<p>{word}</p>"), Some(English)) > 2);
    assert!(hyphens(&format!("<div xml:lang=\"en-GB\"><div>x</div><p>{word}</p></div>"), None) > 2);
    assert_eq!(hyphens(&format!("<div lang=\"en\"><div>x</div></div><p>{word}</p><p lang=\"fr\">{word}</p>"), None), 0);
    assert_eq!(hyphens(&format!("<p lang=\"fr\">{word}</p>"), Some(English)), 0);
    // A contents list and a title do not show soft hyphens.
    let Block::Text { pieces, .. } = &epub::chapter("<h1>Tar&shy;ta&shy;lom</h1>", "a", None, &mut |_| None).blocks[0] else { panic!() };
    assert_eq!(epub::words(pieces), "Tartalom");
    // The book's language is what its package file says first.
    for (codes, lang) in [("<dc:language>hu-HU</dc:language><dc:language>en</dc:language>", Some(Hungarian)), ("<dc:language> ENG </dc:language>", Some(English)), ("<dc:language>tlh</dc:language>", None), ("", None)] {
        let package = format!(r#"<package><metadata>{codes}</metadata><manifest><item id="a" href="a.html" media-type="text/html"/></manifest><spine><itemref idref="a"/></spine></package>"#);
        let book = Book::read(zipped(&[("META-INF/container.xml", r#"<container><rootfile full-path="p.opf"/></container>"#), ("p.opf", &package), ("a.html", "<p>One</p>")]), "").unwrap();
        assert!(matches!(&book.chapters[0].blocks[0], Block::Text { pieces, .. } if pieces[0].lang == lang), "{codes}");
    }
}

#[test]
fn where_a_word_may_be_divided() {
    use hypher::Lang::{English, Hungarian};
    for (word, lang, wanted) in [
        ("tükörfúrógép", Some(Hungarian), &["tü-", "tükör-", "tükörfú-", "tükörfúró-"][..]),
        ("„Tükörfúró?”", Some(Hungarian), &["„Tü-", "„Tükör-", "„Tükörfú-"]),
        ("tükörfúrógép", None, &[]),
        ("hyphenation", Some(English), &["hy-", "hyphen-"]),
        // Its two halves would be spelled another way: asz-szony.
        ("asszony", Some(Hungarian), &[]),
        // The book's own soft hyphens, and only those; the last one has nothing after it.
        ("tükör&#173;fúrógép&shy;", Some(Hungarian), &["tükör-"]),
        ("tükör&shy;fúrógép", None, &["tükör-"]),
        // In the middle of the word another weight, or an id.
        ("tü<b>körfú</b>rógép", Some(Hungarian), &["tü-", "tükör-", "tükörfú-", "tükörfúró-"]),
        ("tükör<a id=\"x\"/>fúrógép", None, &[]),
        // At a dash, without another one; not before a short ending, not in a number or an address.
        ("quarter-deck", None, &["quarter-"]),
        ("answer,—“well”", None, &["answer,—"]),
        ("tudja-e", None, &[]),
        ("itt&nbsp;–&#8239;ott", None, &[]),
        ("1914-1918", Some(Hungarian), &[]),
        ("„vége”—”", None, &[]),
        ("pelda.example/tükörfúrógép", Some(Hungarian), &[]),
    ] {
        // Behind a filling that grows, so that the line ends at every place in the word once.
        let mut ends: Vec<String> = Vec::new();
        for n in 1..60 {
            let lines = set(&format!("<p>W{} {word} {}</p>", "i".repeat(n * 2), "a ".repeat(40)), lang, 21).remove(0);
            let whole: String = lines.iter().map(|line| line.text.as_str()).collect();
            assert!(!whole.contains('\u{ad}'));
            if let Some((_, end)) = lines[0].text.split_once(' ').filter(|(_, end)| end.ends_with(['-', '—'])) {
                ends.push(end.to_string());
            }
        }
        ends.dedup();
        ends.reverse();
        assert_eq!(ends, wanted, "{word}");
    }
    // Longer than a line: by its syllables, else by its letters; nothing is lost, no line is empty.
    for (word, lang, hyphens) in [("megszentségteleníthetetlenség".repeat(9), Some(Hungarian), true), ("x".repeat(400), None, false), ("0123456789".repeat(2000), Some(English), false)] {
        for body in [format!("<p>Egy {word} meg</p>"), format!("<h1>{word}</h1>")] {
            let lines: Vec<Line> = set(&body, lang, 28).into_iter().flatten().collect();
            assert!(lines.len() > 2 && lines.iter().all(|line| !line.text.trim().is_empty() && line.right <= UPRIGHT.0 - 118));
            assert_eq!(lines.iter().any(|line| line.text.ends_with('-')), hyphens);
            assert!(lines.iter().map(|line| line.text.trim_end_matches('-')).collect::<String>().contains(&word));
        }
    }
}

#[test]
fn a_word_divided_at_a_pages_end_keeps_its_place() {
    let chapter = epub::chapter(&format!("<html><body><p>{}</p></body></html>", format!("{LONG} ").repeat(60)), "a.xhtml", Some(hypher::Lang::Hungarian), &mut |_| None);
    let sets: Vec<Vec<Sheet>> = LOOKS.iter().map(|&size| layout::chapter(&chapter.blocks, 0, UPRIGHT.0, UPRIGHT.1, &sized(size))).collect();
    let mut divided = 0;
    for sheets in &sets {
        for (n, sheet) in sheets.iter().enumerate() {
            // The place kept for a page leads back to it, also by way of another size; and it is that
            // of the word the page begins with, or begins inside of.
            let Some(Part::Text { text, .. }) = sheet.parts.first() else { panic!() };
            let Block::Text { pieces, .. } = &chapter.blocks[0] else { panic!() };
            assert!(pieces[sheet.first].text.ends_with(text.split(' ').next().unwrap()), "{text} / {}", pieces[sheet.first].text);
            assert_eq!(layout::find(sheets, (0, sheet.first)), n);
            for other in &sets {
                let there = &other[layout::find(other, (0, sheet.first))];
                assert!(layout::find(sheets, (0, there.first)) <= n);
            }
            divided += (n > 0 && said(&sheets[n - 1]).ends_with('-')) as usize;
        }
    }
    assert!(divided > 3, "only {divided} pages begin in the middle of a word");
}

#[test]
fn a_place_survives_another_text_size() {
    let book = book(true);
    let sets: Vec<Vec<Sheet>> = LOOKS.iter().map(|&size| layout::book(&book.chapters, UPRIGHT.0, UPRIGHT.1, &sized(size))).chain([layout::book(&book.chapters, LYING.0, LYING.1, &sized(21))]).collect();
    assert!(sets[0].len() < sets[3].len());
    // The first word of every page of every setting is on the page found for it in every other.
    for from in &sets {
        for sheet in from {
            let Some(Part::Text { text, .. }) = sheet.parts.first() else { continue };
            let word = text.split(' ').next().unwrap();
            for to in &sets {
                let found = &to[layout::find(to, (sheet.chapter, sheet.first))];
                assert!(found.chapter == sheet.chapter && said(found).contains(&word.replace(' ', "")), "{word} of chapter {} is not on the page found", sheet.chapter);
            }
        }
    }
    // The same through the program: page 6, larger letters, the program closed and opened again.
    let mut tablet = Tablet::new("könyv.epub", &epub_file(true, true), UPRIGHT);
    (0..5).for_each(|_| tablet.tap(1300, 900));
    let (pages, at, words) = (tablet.reader.pages(), tablet.reader.at, tablet.words().chars().take(12).collect::<String>());
    assert_eq!(at, 5);
    tablet.look(sized(28));
    assert!(tablet.reader.screen == Screen::Page && tablet.reader.pages() > pages && tablet.reader.at > at);
    assert!(tablet.words().contains(&words), "{} / {}", tablet.words(), words);
    tablet.again(LYING);
    assert!(tablet.reader.kept.style == sized(28) && tablet.words().contains(&words));
    // Through all the sizes and back: the same page as before, not one further back each time.
    tablet.again(UPRIGHT);
    for size in [18, 24, 21] {
        tablet.look(sized(size));
    }
    assert!(tablet.reader.at == at && tablet.words().starts_with(&words));
}

/// The runs of text on pages: where they begin and end, their line, their type and the text.
fn runs(sheets: &[Sheet]) -> Vec<(i32, i32, i32, Type, String)> {
    let run = |part: &Part| match part {
        Part::Text { x, y, kind, text, gap, items } if !items.is_empty() => {
            let words = text.split(' ').map(|word| kind.width(word)).sum::<i32>();
            Some((*x, *x + words + (text.matches(' ').count() as f32 * gap) as i32, *y, *kind, text.clone()))
        }
        _ => None,
    };
    sheets.iter().flat_map(|sheet| &sheet.parts).filter_map(run).collect()
}

#[test]
fn pages_are_set_as_the_look_says() {
    let book = book(true);
    let (blocks, usual) = (&book.chapters[0].blocks, Style::default());
    let pages = |(w, h): (i32, i32), style: &Style| layout::chapter(blocks, 0, w, h, style);
    let every: String = pages(UPRIGHT, &usual).iter().map(said).collect();
    // The sizes are points on a panel of 300 dots an inch; the four that there once were are the same as then.
    assert_eq!(LOOKS.map(|size| sized(size).px()), [38, 44, 50, 58]);
    // Margins in millimetres are kept to, whatever the width of the lines that come of it.
    for (mm, px) in [(3, 35), (21, 248), (41, 484)] {
        let style = usual.with(Set::Sides, mm).with(Set::Ends, mm);
        for (w, h) in [UPRIGHT, LYING] {
            let column = layout::column(w, h, &style);
            assert_eq!((column.x, column.y, column.w, column.h), (px, px, w - 2 * px, h - 2 * px));
            assert!(runs(&pages((w, h), &style)).iter().all(|run| run.0 >= px && run.1 <= w - px + 1 && run.2 >= px && run.2 < h - px));
        }
    }
    // Two columns: nothing in the white between them, both used, everything once and in order,
    // about half as many pages again as nothing; also in the narrowest there can be.
    for (screen, style) in [(LYING, usual), (LYING, sized(48).with(Set::Sides, 41))] {
        let style = style.with(Set::Columns, 1);
        let (left, sheets) = (layout::column(screen.0, screen.1, &style), pages(screen, &style));
        let right = screen.0 - left.x - left.w;
        assert!(right - left.x - left.w >= 80, "white between the columns");
        let runs = runs(&sheets);
        let inside = |run: &&(i32, i32, i32, Type, String)| run.0 >= left.x && run.1 <= left.x + left.w + 1 || run.0 >= right && run.1 <= right + left.w + 1;
        assert_eq!(runs.iter().find(|run| !inside(run)), None, "{screen:?}");
        assert!(runs.iter().filter(|run| run.0 >= right).count() * 3 > runs.len());
        assert_eq!(sheets.iter().map(said).collect::<String>().replace('-', ""), every.replace('-', ""));
        // (In the narrowest an address is longer than a page.)
        assert!(sheets.windows(2).all(|pair| pair[0].first <= pair[1].first));
    }
    // Upright they are not for: the pages are the same as without.
    assert_eq!(pages(UPRIGHT, &usual.with(Set::Columns, 1)), pages(UPRIGHT, &usual));
    // Lines further apart, and paragraphs: a full page's lines, one below the other.
    let steps = |style: &Style| {
        let ys: Vec<i32> = runs(&pages(UPRIGHT, style)[1..2]).iter().map(|run| run.2).collect();
        ys.windows(2).map(|pair| pair[1] - pair[0]).filter(|step| *step > 0).collect::<Vec<_>>()
    };
    assert_eq!((steps(&usual).iter().min(), steps(&usual.with(Set::Lines, 200)).iter().min()), (Some(&63), Some(&88)));
    assert!(steps(&usual.with(Set::Apart, 100)).contains(&126) && !steps(&usual).contains(&126));
    // Ragged lines have the same white between all words; without hyphenation no word is divided.
    let gaps = |style: &Style| pages(UPRIGHT, style).iter().flat_map(|sheet| &sheet.parts).filter_map(|part| if let Part::Text { gap, kind, .. } = part { (kind.px == 44).then_some(*gap as i32) } else { None }).collect::<std::collections::BTreeSet<_>>().len();
    assert!(gaps(&usual) > 3 && gaps(&usual.with(Set::Flush, 0)) == 1);
    let long = epub::chapter(&format!("<p>{LONG} {LONG}</p>"), "a", Some(hypher::Lang::Hungarian), &mut |_| None).blocks;
    let divided = |style: &Style| runs(&layout::chapter(&long, 0, UPRIGHT.0, UPRIGHT.1, style)).iter().filter(|run| run.4.ends_with('-')).count();
    assert_eq!([usual, usual.with(Set::Flush, 0), usual.with(Set::Divide, 0)].map(|style| divided(&style) > 0), [true, true, false]);
    // Bold and italics, or neither; a heading stays one.
    let faces = |style: &Style| runs(&pages(UPRIGHT, style)).iter().filter(|run| run.3.px == 44 && run.3.face != Face::Regular).map(|run| (run.3.face, run.4.trim().to_string())).collect::<Vec<_>>();
    assert!(faces(&usual).contains(&(Face::Italic, "hosszan".into())) && faces(&usual).iter().any(|run| run.0 == Face::Bold));
    let plain = usual.with(Set::Faces, 0);
    assert!(faces(&plain).is_empty() && runs(&pages(UPRIGHT, &plain))[0].3.face == Face::Bold);
}

#[test]
fn the_look_is_set_on_its_panel_and_kept() {
    let mut tablet = Tablet::new("könyv.epub", &epub_file(true, true), UPRIGHT);
    tablet.tap(1300, 900);
    let (at, usual) = (tablet.reader.at, Style::default());
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::Look));
    // The panel stays while things are set, and the page above it follows.
    let mut style = usual;
    for (set, up, shown) in [(Set::Size, true, "11 pt"), (Set::Size, true, "11.5 pt"), (Set::Sides, false, "9 mm"), (Set::Ends, true, "13 mm"), (Set::Lines, false, "140 %"), (Set::Apart, true, "25 %")] {
        // The margins have their own panel, which is left for the other one.
        let screen = if matches!(set, Set::Sides | Set::Ends) { Screen::Margins } else { Screen::Look };
        if tablet.reader.screen != screen {
            tablet.press(Act::Open(screen));
        }
        let (before, next) = (tablet.screen.pixels().to_vec(), style.step(set, up).unwrap());
        assert_eq!(next.shown(set), shown);
        tablet.press(Act::Look(next));
        assert!(tablet.reader.kept.style == next && tablet.reader.screen == screen && tablet.screen.pixels()[..1404 * 700] != before[..1404 * 700], "{shown}");
        style = next;
    }
    for set in [Set::Columns, Set::Flush, Set::Divide, Set::Faces, Set::Smooth] {
        let next = style.with(set, !style.on(set) as i32);
        tablet.press(Act::Look(next));
        style = next;
    }
    assert_eq!(tablet.reader.kept.style, style);
    // A page of text is black and white alone until font smoothing is switched on.
    let greys = |tablet: &Tablet| tablet.screen.pixels().iter().filter(|pixel| ![BLACK, WHITE].contains(pixel)).count();
    tablet.tap(700, 400);
    assert!(tablet.reader.screen == Screen::Page && greys(&tablet) > 10_000);
    tablet.look(style.with(Set::Smooth, 0));
    assert!(!usual.on(Set::Smooth) && greys(&tablet) == 0 && tablet.ink() > 10_000);
    // It is there again the next time, and in a book that is opened for the first time.
    tablet.look(style);
    tablet.again(UPRIGHT);
    assert_eq!(tablet.reader.kept.style, style);
    fs::copy(tablet.root.join("könyv.epub"), tablet.root.join("other.epub")).unwrap();
    assert_eq!(Reader::new(&tablet.root.join("other.epub"), &tablet.root.join("state/reader")).kept, Kept { style, ..Kept::default() });
    // All set to default, on the page where reading was.
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::Look));
    tablet.press(Act::Look(usual));
    assert_eq!((tablet.reader.kept.style, tablet.reader.at), (usual, at));
    // A step past either end is none; a margin that suits the screen steps from what it is.
    assert!(sized(48).step(Set::Size, true).is_none() && sized(12).step(Set::Size, false).is_none());
    assert!(usual.with(Set::Sides, 1).step(Set::Sides, false).is_none() && usual.step(Set::Sides, true).unwrap().get(Set::Sides) == 13);
    // What another version or a hand wrote: the old sizes, numbers out of reach, words.
    let folder = tablet.root.join("state/reader");
    fs::write(folder.join("style.txt"), "half_points=9000\nsides=-4\nlines=wide\nflush=0\nunknown=1\nsmooth=1\n").unwrap();
    assert_eq!(store::load(&folder, Path::new("/new.epub")).style, sized(48).with(Set::Flush, 0));
    let old = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path()).find(|path| !path.ends_with("style.txt")).unwrap();
    fs::write(old, "place=1 5\nsize=3\n").unwrap();
    let kept = store::load(&folder, &fs::canonicalize(tablet.root.join("könyv.epub")).unwrap());
    assert_eq!((kept.place, kept.style), ((1, 5), sized(28).with(Set::Flush, 0)));
}

#[test]
fn the_margins_are_seen_while_they_are_set() {
    for (name, size) in [("epub-margins", UPRIGHT), ("lying-epub-margins", LYING)] {
        let mut tablet = Tablet::new("book.epub", &epub_file(true, true), size);
        tablet.tap(size.0 - 50, 900);
        for mm in [1, 21, 37] {
            tablet.look(Style::default().with(Set::Sides, mm).with(Set::Ends, mm));
            let bare = tablet.screen.pixels().to_vec();
            tablet.tap(size.0 / 2, size.1 / 2);
            tablet.press(Act::Open(Screen::Look));
            tablet.press(Act::Open(Screen::Margins));
            // Nothing of the page is covered but by the panel: its first and its last line show.
            let panel = tablet.reader.spots[0].0;
            let edges = |pixels: &[u32]| [pixels[..(size.0 * panel.y) as usize].to_vec(), pixels[(size.0 * (panel.y + panel.h)) as usize..].to_vec()];
            assert_eq!(edges(tablet.screen.pixels()), edges(&bare), "{name} {mm}");
            let inked = edges(&bare).map(|edge| edge.contains(&BLACK));
            assert!(inked[0] && inked[1], "{name} {mm}: {inked:?}");
            if mm == 21 {
                tablet.shot(name);
            }
            // Beside the panel it closes, its cross leads back to the other settings.
            tablet.press(Act::Open(Screen::Look));
            tablet.press(Act::Open(Screen::Margins));
            tablet.tap(size.0 / 2, 20);
            assert_eq!(tablet.reader.screen, Screen::Page);
        }
    }
}

#[test]
fn places_are_written_as_koreader_writes_them() {
    let text = "<?xml version='1.0'?><html><head><title>T</title></head>\n<body>\n <h1>One</h1>\n\
        <div>\n  <p>Two  three<!-- cut --> four <b>five</b>, six&#8211;seven</p>\n <p>\u{a0}</p> <p><i> </i>eight</p><hr/>\n\
        <img src='a.png'/><img src='none.png'/>nine<br/>ten</div></body></html>";
    let sizes = |name: &str| (name == "a.png").then_some((50, 50));
    let chapter = epub::chapter(text, "x", None, &mut { sizes });
    let trail = epub::trail(text, "x", &mut { sizes });
    let count = chapter.blocks.iter().map(Block::count).sum::<usize>();
    let ways: Vec<String> = (0..count).map(|item| trail.way(item).unwrap()).collect();
    let div = "body[1]/div[1]";
    assert_eq!(ways, [
        "body[1]/h1[1]/text()[1].0".to_string(),
        format!("{div}/p[1]/text()[1].0"),
        format!("{div}/p[1]/text()[1].4"), // two spaces are one
        format!("{div}/p[1]/text()[2].1"), // a comment parts a text
        format!("{div}/p[1]/b[1]/text()[1].0"),
        format!("{div}/p[1]/text()[3].0"), // the comma: another face
        format!("{div}/p[1]/text()[3].2"),
        format!("{div}/p[2]/text()[1].0"), // white between scenes
        format!("{div}/p[3]/text()[1].0"),
        format!("{div}/hr[1].0"),
        format!("{div}/img[1].0"),
        format!("{div}/text()[4].0"), // the blanks after each `p`, but not those before the first
        format!("{div}/text()[5].0"),
    ]);
    // And back; also from the middle of a word, from before the first, and in the short form.
    for (item, way) in ways.iter().enumerate() {
        assert_eq!(trail.item(way), Some(item), "{way}");
    }
    for (way, item) in [("/body/div/p/text().6", 2), ("body/div/p[1]/text()[3].9", 6), ("/body/div/p[3]", 8), ("/body/div/p[3]/i/text().0", 8), ("/body/div/p[77]/text()[2].5", 1), ("/body", 0), ("/body/div.0", 1)] {
        assert_eq!(trail.item(way), Some(item), "{way}");
    }
    assert_eq!((pointer::split("/body/DocFragment[12]/body/p.0"), pointer::split("/body/DocFragment/body"), pointer::split("12"), pointer::split("/body/DocFragment[x]/a")), (Some((12, "/body/p.0")), Some((1, "/body")), None, None));
    // Everything in a whole book, there and back.
    for old in [false, true] {
        let mut book = book(old);
        for chapter in 0..book.chapters.len() {
            for item in (0..book.chapters[chapter].blocks.iter().map(Block::count).sum()).step_by(13) {
                let pointer = book.pointer((chapter, item)).unwrap();
                assert_eq!(book.place(&pointer), Some((chapter, item)), "{pointer}");
            }
        }
        assert_eq!((book.place("/body/DocFragment[99]/body"), book.place("7")), (None, None));
    }
}

/// Compares places with KOReader's own engine, on real books. First, for each `NAME.epub` in the folder,
/// `NAME.words` is written, which `against-koreader.lua` reads where KOReader is; it writes `NAME.pages`,
/// which the second run compares:
///
///     READER_BOOKS=/some/folder cargo test against_koreader -- --ignored --nocapture
#[test]
#[ignore = "needs books, and KOReader"]
fn against_koreader() {
    for file in fs::read_dir(std::env::var("READER_BOOKS").expect("READER_BOOKS")).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.extension().is_some_and(|kind| kind == "epub")) {
        let mut book = Book::read(fs::read(&file).unwrap(), "").unwrap();
        let things: Vec<Vec<Option<Piece>>> = book.chapters.iter().map(|chapter| chapter.blocks.iter().flat_map(|block| match block { Block::Text { pieces, .. } => pieces.iter().cloned().map(Some).collect(), _ => vec![None] }).collect()).collect();
        let mut words = String::new();
        for (chapter, things) in things.iter().enumerate() {
            let Some(trail) = book.trail(chapter) else { continue };
            for (item, piece) in things.iter().enumerate() {
                let Some(piece) = piece.as_ref().filter(|piece| !piece.text.contains(['\u{ad}', '\u{a0}'])) else { continue };
                let way = format!("/body/DocFragment[{}]/{}", book.chapters[chapter].fragment, trail.way(item).unwrap());
                let (node, letters) = way.rsplit_once('.').unwrap();
                words += &format!("{way}\t{node}.{}\t{}\n", letters.parse::<usize>().unwrap() + piece.text.chars().count(), piece.text);
            }
        }
        fs::write(file.with_extension("words"), words).unwrap();
        let Ok(pages) = fs::read(file.with_extension("pages")) else { continue };
        // (A page's words were cut off somewhere, maybe in the middle of a letter.)
        let pages = String::from_utf8_lossy(&pages);
        let (mut wrong, mut all) = (0, 0);
        for (pointer, text) in pages.lines().filter_map(|line| line.split_once('\t')).filter(|line| !line.1.trim().is_empty()) {
            // What the engine has first on the page is what we have at that place: letter for letter,
            // whatever is between the words, but for the beginning of a word that the page before has.
            let place = book.place(pointer);
            let ours: String = place.map(|(chapter, item)| things[chapter][item..].iter().flatten().take(20).map(|piece| piece.text.as_str()).collect()).unwrap_or_default();
            let bare = |text: &str| text.chars().filter(|letter| letter.is_alphanumeric()).collect::<String>();
            let theirs: String = bare(text).chars().take(20).collect();
            all += 1;
            if !bare(&ours).find(&theirs).is_some_and(|at| at < 24) {
                wrong += 1;
                println!("{pointer} {place:?}: ours {ours:?}, KOReader {theirs:?}");
            }
        }
        println!("{}: {wrong} of {all} pages begin elsewhere", file.display());
    }
}

/// A stand-in for KOReader's sync server, which knows one account: `ann`, whose password is `secret`.
/// Returns its address, the one place it keeps (as JSON, "{}" at first), and all requests that came.
fn server() -> (String, Arc<Mutex<String>>, Arc<Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Read};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (place, came) = (Arc::new(Mutex::new("{}".to_string())), Arc::new(Mutex::new(Vec::new())));
    let (kept, log) = (place.clone(), came.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            let mut lines = BufReader::new(stream);
            let (mut head, mut length) = (String::new(), 0);
            while lines.read_line(&mut head).unwrap_or(0) > 2 {}
            let head = head.to_lowercase();
            if let Some(line) = head.lines().find_map(|line| line.strip_prefix("content-length:")) {
                length = line.trim().parse().unwrap();
            }
            let mut body = vec![0; length];
            lines.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            // md5("secret")
            let known = head.contains("x-auth-user: ann\r\n") && head.contains("x-auth-key: 5ebe2294ecd0e0f08eab7690d2a6ee69\r\n") && head.contains("accept: application/vnd.koreader.v1+json\r\n");
            let first = head.lines().next().unwrap_or_default().to_string();
            let answer = match known {
                false if head.contains("x-auth-user: down\r\n") => ("522 Timed out", String::new()),
                false => ("401 Unauthorized", r#"{"code":2001,"message":"Unauthorized"}"#.to_string()),
                true if first.starts_with("get /users/auth ") => ("200 OK", r#"{"authorized":"OK"}"#.to_string()),
                true if first.starts_with("get /syncs/progress/") => ("200 OK", kept.lock().unwrap().clone()),
                true if first.starts_with("put /syncs/progress ") => {
                    let mut said: serde_json::Value = serde_json::from_str(&body).unwrap();
                    said["timestamp"] = 1_800_000_000.into();
                    *kept.lock().unwrap() = said.to_string();
                    ("200 OK", r#"{"timestamp":1800000000}"#.to_string())
                }
                true => ("404 Not Found", String::new()),
            };
            log.lock().unwrap().push(format!("{} {body}", first.trim_end_matches(" http/1.1")));
            let _ = write!(lines.get_mut(), "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", answer.0, answer.1.len(), answer.1);
        }
    });
    (address, place, came)
}

#[test]
fn a_file_is_known_as_koreader_knows_it() {
    let folder = folder();
    let whole: Vec<u8> = (0..20_000u64).map(|n| ((n * n / 7 + n) % 251) as u8).collect();
    fs::write(folder.join("x"), &whole).unwrap();
    // KOReader's `util.partialMD5` of the same bytes (its own code was compared on the tablet).
    assert_eq!(sync::digest(&folder.join("x")).unwrap(), "629c421f5dedf7c56401b5ad00519270");
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn logging_in_keeps_a_key_and_not_the_password() {
    use std::os::unix::fs::PermissionsExt;
    let (folder, (address, ..)) = (folder(), server());
    assert_eq!(Account::login(&folder, &address, "ann", "wrong"), Err("The name or the password is wrong.".into()));
    assert_eq!(Account::login(&folder, &address, "down", "secret"), Err("The server is out of order. Try again later.".into()));
    assert_eq!(Account::login(&folder, &address, " ", "secret"), Err("Type the name and the password.".into()));
    assert!(Account::login(&folder, "http://127.0.0.1:1", "ann", "secret").unwrap_err().starts_with("No connection."));
    assert!(Account::load(&folder).is_none() && fs::read_dir(&folder).unwrap().count() == 0);
    Account::login(&folder, &format!("{address}/"), " ann ", "secret").unwrap();
    let file = folder.join("kosync.txt");
    let text = fs::read_to_string(&file).unwrap();
    assert!(!text.contains("secret") && text.contains("user=ann\n") && text.contains(&format!("server={address}\n")));
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    // The tablet stays the same device after another login; and nothing is left after a logout.
    let first = Account::load(&folder);
    Account::login(&folder, &address, "ann", "secret").unwrap();
    assert!(first.is_some() && Account::load(&folder) == first);
    Account::logout(&folder).unwrap();
    Account::logout(&folder).unwrap();
    assert!(Account::load(&folder).is_none());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn reading_goes_on_where_koreader_stopped() {
    static LEFT: Mutex<Vec<(Progress, String)>> = Mutex::new(Vec::new());
    let (address, place, came) = server();
    let mut tablet = Tablet::new("könyv.epub", &epub_file(true, true), UPRIGHT);
    let state = tablet.root.join("state");
    Account::login(&state, &address, "ann", "secret").unwrap();
    let digest = sync::digest(&tablet.root.join("könyv.epub")).unwrap();
    // Until the sync has nothing more to do now (its next step is half a minute away).
    let quiet = |tablet: &mut Tablet| {
        let since = Instant::now();
        while tablet.reader.wait().is_some_and(|wait| wait < Duration::from_millis(900)) {
            assert!(since.elapsed() < Duration::from_secs(20), "the sync does not end");
            std::thread::sleep(Duration::from_millis(5));
            tablet.reader.tick(&mut tablet.screen.canvas());
        }
    };
    let open = |tablet: &mut Tablet| {
        tablet.reader = Reader::new(&tablet.root.join("könyv.epub"), &tablet.root.join("state/reader"));
        tablet.reader.leave = |_, here, seen| LEFT.lock().unwrap().push((here.clone(), seen.to_string()));
        tablet.reader.screen = Screen::Page;
        tablet.reader.draw(&mut tablet.screen.canvas());
        quiet(tablet);
    };
    let tap = |tablet: &mut Tablet, x: i32| {
        tablet.reader.release(&mut tablet.screen.canvas(), (x, 900), (x, 900), Duration::from_millis(80));
        quiet(tablet);
    };
    let kept = || serde_json::from_str::<serde_json::Value>(&place.lock().unwrap()).unwrap();
    let phone = |progress: &str, percentage: f64, time: u64| *place.lock().unwrap() = serde_json::json!({ "document": "", "progress": progress, "percentage": percentage, "device": "Phone", "device_id": "77", "timestamp": time }).to_string();

    // Nobody was there: the server hears where this tablet is. The document is known by its contents.
    open(&mut tablet);
    assert!(came.lock().unwrap().iter().any(|line| *line == format!("get /syncs/progress/{digest} ")));
    assert!(kept()["document"] == digest.as_str() && kept()["device"] == "Supernote Nomad" && kept()["progress"].as_str().unwrap().starts_with("/body/DocFragment["));
    // A page that is turned is sent after a while, not at once; or when the document is closed.
    let before = came.lock().unwrap().len();
    tap(&mut tablet, 1300);
    assert!(came.lock().unwrap().len() == before && tablet.reader.due.is_some_and(|due| due > Instant::now() + Duration::from_secs(25)));
    tablet.reader.due = Some(Instant::now());
    quiet(&mut tablet);
    let here = tablet.reader.here();
    assert!(kept()["progress"] == here.progress.as_str() && kept()["percentage"] == here.percentage && here.percentage > 0.0 && here.percentage < 1.0);
    tap(&mut tablet, 1300);
    let here = tablet.reader.here();
    open(&mut tablet); // (closes the one before)
    assert_eq!(LEFT.lock().unwrap().drain(..).collect::<Vec<_>>(), [(here, String::new())]);

    // The phone was read on: a question, and nothing is written over what the phone sent.
    let far = tablet.reader.sheets.len() - 2;
    let there = tablet.reader.place_of(far);
    let Doc::Epub(book) = &mut tablet.reader.doc else { panic!() };
    let pointer = book.pointer(there).unwrap();
    phone(&pointer, 0.9, 5);
    let sent = place.lock().unwrap().clone();
    open(&mut tablet);
    assert!(tablet.reader.screen == Screen::There && tablet.reader.at == 2);
    tablet.shot("epub-there");
    // Only its buttons answer; no page is turned behind it.
    tap(&mut tablet, 1300);
    tablet.reader.strip(&mut tablet.screen.canvas(), Does::Next);
    assert!(tablet.reader.screen == Screen::There && tablet.reader.at == 2 && *place.lock().unwrap() == sent);
    // Closed without an answer: asked again the next time, and nothing sent.
    open(&mut tablet);
    assert!(tablet.reader.screen == Screen::There && LEFT.lock().unwrap().is_empty());
    // A touch that was meant for the page, as the question came up, does not answer it; a later one does.
    let go = tablet.reader.spots.iter().find(|spot| spot.1 == Act::There(true)).unwrap().0;
    let touch = |tablet: &mut Tablet| {
        tablet.reader.touched((go.x + 9, go.y + 9), (go.x + 9, go.y + 9));
        tablet.reader.screen
    };
    tablet.reader.there.as_mut().unwrap().2 = Instant::now();
    assert_eq!(touch(&mut tablet), Screen::There);
    tablet.reader.there.as_mut().unwrap().2 = Instant::now() - UNSEEN;
    assert_eq!(touch(&mut tablet), Screen::Page);
    assert!(tablet.reader.at == far && tablet.reader.kept.place == there && tablet.reader.due.is_none());
    open(&mut tablet);
    assert!(tablet.reader.screen == Screen::Page && tablet.reader.at == far && *place.lock().unwrap() == sent, "it was seen");

    // Staying: the server gets this tablet's place, and does not ask about the phone's again.
    phone("/body/DocFragment[1]/body", 0.01, 6);
    open(&mut tablet);
    tablet.reader.act(Act::There(false));
    tablet.reader.draw(&mut tablet.screen.canvas());
    assert!(tablet.reader.at == far && tablet.reader.screen == Screen::Page);
    tablet.reader.due = Some(Instant::now());
    quiet(&mut tablet);
    assert!(kept()["device"] == "Supernote Nomad" && kept()["progress"] == pointer.as_str());

    // After a sleep the first page turned asks at once, before anything is sent.
    phone(&tablet.reader.place_of(1).0.to_string(), 2.0 / tablet.reader.sheets.len() as f64, 7);
    tablet.reader.contact = Some(SystemTime::now() - STALE);
    tap(&mut tablet, 100);
    // What is no place in the book is taken by how far it is.
    assert_eq!((tablet.reader.screen, tablet.reader.there.as_ref().map(|there| tablet.reader.page_of(there.1)), &kept()["device"]), (Screen::There, Some(1), &serde_json::json!("Phone")));
    tablet.reader.act(Act::There(true));
    tablet.reader.draw(&mut tablet.screen.canvas());

    // No server: nothing happens, and what could not be sent is still to be sent.
    fs::write(state.join("kosync.txt"), "server=http://127.0.0.1:1\nuser=ann\nkey=x\ndevice=y\n").unwrap();
    open(&mut tablet);
    tap(&mut tablet, 1300);
    assert!(tablet.reader.screen == Screen::Page && tablet.reader.at == 2 && tablet.reader.contact.is_none());
}

#[test]
fn a_pdfs_place_is_its_page() {
    let (address, place, _) = server();
    let root = folder();
    fs::write(root.join("a.pdf"), pdf_file(4, (595, 842))).unwrap();
    Account::login(&root.join("state"), &address, "ann", "secret").unwrap();
    // KOReader sends a page's number as text; another program might send a number.
    for (n, page) in ["\"3\"", "2", "\"99\""].into_iter().enumerate() {
        *place.lock().unwrap() = format!(r#"{{"progress":{page},"percentage":0.5,"device":"Phone","device_id":"7","timestamp":{n}}}"#);
        let mut reader = Reader::new(&root.join("a.pdf"), &root.join("state/reader"));
        reader.leave = |_, _, _| {};
        let mut screen = Image::new(UPRIGHT.0, UPRIGHT.1);
        reader.draw(&mut screen.canvas());
        while reader.there.is_none() {
            std::thread::sleep(Duration::from_millis(5));
            reader.tick(&mut screen.canvas());
        }
        reader.act(Act::There(true));
        assert_eq!((reader.at, reader.here().progress), [(2, "3".to_string()), (1, "2".into()), (3, "4".into())][n]);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_books_next_page_is_drawn_before_it_is_asked_for() {
    let mut tablet = Tablet::new("könyv.epub", &epub_file(true, true), UPRIGHT);
    let ahead = |tablet: &Tablet| tablet.reader.ahead.as_ref().map(|(key, _)| key.0);
    // What comes from the page drawn ahead is what drawing it then would have shown.
    let fresh = |tablet: &mut Tablet| {
        let shown = tablet.screen.pixels().to_vec();
        (tablet.reader.bare, tablet.reader.ahead) = (None, None);
        tablet.draw();
        shown == tablet.screen.pixels()
    };
    assert!(tablet.reader.screen == Screen::Page && ahead(&tablet) == Some(1));
    for (x, at, next) in [(1300, 1, Some(2)), (1300, 2, Some(3)), (100, 1, Some(0)), (100, 0, Some(0)), (1300, 1, Some(2))] {
        tablet.tap(x, 900);
        assert_eq!(tablet.reader.at, at);
        if next != Some(at) {
            assert_eq!(ahead(&tablet), next);
        }
        assert!(fresh(&mut tablet), "page {at}");
    }
    // Nothing is drawn while a list or the panel is open, and never past the last page.
    tablet.reader.act(Act::Open(Screen::Look));
    assert!(tablet.reader.wait().is_none());
    tablet.look(sized(28));
    assert!(ahead(&tablet) == Some(tablet.reader.at + 1) && fresh(&mut tablet));
    let last = tablet.reader.sheets.len() - 1;
    tablet.reader.go(last);
    tablet.draw();
    assert!(tablet.reader.wait().is_none() && fresh(&mut tablet));
}

#[test]
fn a_pdfs_letters_get_soft_edges_when_asked() {
    let greys = |tablet: &Tablet| tablet.screen.pixels().iter().filter(|pixel| ![BLACK, WHITE].contains(pixel)).count();
    let mut tablet = Tablet::new("trial.pdf", &pdf_file(3, (595, 842)), UPRIGHT);
    let (hard, ink) = (greys(&tablet), tablet.ink());
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::Look));
    tablet.shot("pdf-look");
    // Its letters' edges are all that can be set.
    assert_eq!(tablet.reader.spots.iter().filter(|spot| matches!(spot.1, Act::Look(_))).count(), 1);
    tablet.press(Act::Look(Style::default().with(Set::Smooth, 1)));
    tablet.tap(700, 400);
    assert!(hard == 0 && greys(&tablet) > 5000 && ink > tablet.ink() / 2, "{hard} greys became {}", greys(&tablet));
    tablet.look(Style::default());
    // The picture on the second page has its tones, whatever the letters' edges are.
    tablet.tap(1300, 900);
    assert!(greys(&tablet) > 10_000);
}

#[test]
fn a_pdf_opens_with_its_pages_and_outline() {
    let mut tablet = Tablet::new("trial.pdf", &pdf_file(5, (595, 842)), UPRIGHT);
    let Doc::Pdf(pdf) = &tablet.reader.doc else { panic!("it did not open") };
    assert_eq!((tablet.reader.pages(), pdf.sizes[0]), (5, (595.0, 842.0)));
    assert_eq!(tablet.reader.title, "Próba – egy kis PDF");
    let contents: Vec<(&str, usize, usize)> = tablet.reader.contents.iter().map(|entry| (entry.title.as_str(), entry.depth, entry.place.0)).collect();
    assert_eq!(contents, [("Első rész", 0, 0), ("The picture", 1, 1), ("Last words", 0, 4)]);
    // The page is drawn whole, in the middle, at the screen's own resolution, its letters in
    // black and white;
    // the next one is ready before it is asked for.
    let page = &tablet.reader.pages[&0];
    assert!((1321..=1323).contains(&page.w) && (1871..=1872).contains(&page.h), "{} x {}", page.w, page.h);
    assert!(page.data.iter().all(|grey| [0, 255].contains(grey)) && page.data.contains(&0));
    assert!(tablet.reader.pages.contains_key(&1) && tablet.ink() > 20_000);
    tablet.shot("pdf");
    // The picture on the second page keeps its tones as a pattern: every grey is there.
    tablet.tap(1300, 900);
    let picture: Vec<u32> = (0..300).map(|n| tablet.screen.pixels()[(1872 - 60 * 1872 / 842 - 200) * 1404 + 300 + n]).collect();
    assert!([0x0055_5555, 0x00aa_aaaa].iter().all(|grey| picture.contains(grey)) && picture.windows(2).filter(|pair| pair[0] != pair[1]).count() > 40, "{picture:x?}");
    assert!(tablet.reader.pages.len() == 3 && tablet.reader.pages.contains_key(&2) && tablet.reader.pages.contains_key(&0));
    tablet.shot("pdf-picture");
}

#[test]
fn a_pdf_page_fits_the_screen_as_reads_best() {
    let a4 = (595.0, 842.0);
    // Upright: the whole page. Lying: as wide as the screen, in two steps.
    let (scale, steps) = pdf::fit(a4, UPRIGHT);
    assert!(steps == 1 && (scale - 1872.0 / 842.0).abs() < 0.001);
    let (scale, steps) = pdf::fit(a4, LYING);
    assert!(steps == 2 && (scale - 1872.0 / 595.0).abs() < 0.001);
    // A letter page upright fills the width; slides fit whole either way; a strip of paper
    // is shown whole and not in thirty steps.
    assert_eq!(pdf::fit((612.0, 792.0), UPRIGHT), (1404.0 / 612.0, 1));
    assert_eq!((pdf::fit((960.0, 540.0), UPRIGHT).1, pdf::fit((960.0, 540.0), LYING).1, pdf::fit((100.0, 5000.0), LYING).1), (1, 1, 1));
    assert!(pdf::fit((0.0, 0.0), UPRIGHT).0.is_finite());

    // Lying, a turn goes down the page before it goes to the next one, and back the same way.
    let mut tablet = Tablet::new("trial.pdf", &pdf_file(3, (595, 842)), LYING);
    let page = &tablet.reader.pages[&0];
    assert!(page.w >= 1871 && page.h > 2600);
    let top = tablet.screen.pixels().to_vec();
    tablet.shot("pdf-lying-top");
    tablet.tap(1800, 700);
    assert_eq!((tablet.reader.at, tablet.reader.step), (0, 1));
    assert!(tablet.screen.pixels() != top);
    tablet.shot("pdf-lying-bottom");
    tablet.tap(1800, 700);
    assert_eq!((tablet.reader.at, tablet.reader.step), (1, 0));
    tablet.tap(100, 700);
    assert_eq!((tablet.reader.at, tablet.reader.step), (0, 1));
    tablet.tap(100, 700);
    tablet.tap(100, 700);
    assert_eq!((tablet.reader.at, tablet.reader.step), (0, 0));
    assert!(tablet.screen.pixels() == top);
}

#[test]
fn a_real_keyboard_turns_pages_types_a_number_and_goes_back() {
    let mut tablet = Tablet::new("book.epub", &epub_file(true, false), UPRIGHT);
    let typed = |tablet: &mut Tablet, keys: &[Key]| keys.iter().for_each(|&key| tablet.reader.typed(&mut tablet.screen.canvas(), key));
    for (on, back) in [(Key::PageDown, Key::PageUp), (Key::Right, Key::Left), (Key::Down, Key::Up), (Key::Char(' '), Key::Up)] {
        typed(&mut tablet, &[on, on, back]);
        assert_eq!((tablet.reader.at, tablet.reader.screen), (1, Screen::Page), "{on:?}");
        typed(&mut tablet, &[back, back, Key::Char('x'), Key::Enter]);
        assert_eq!((tablet.reader.at, tablet.reader.screen), (0, Screen::Page), "{back:?}");
    }
    // The number: only digits, and Esc back to the bar, whose Esc leads to the page.
    tablet.reader.act(Act::Open(Screen::Goto));
    typed(&mut tablet, &[Key::Char('9'), Key::Char('x'), Key::Left, Key::Char('3'), Key::Delete, Key::PageDown]);
    assert_eq!((tablet.reader.field.text(), tablet.reader.at), ("3", 0));
    typed(&mut tablet, &[Key::Enter]);
    assert_eq!((tablet.reader.at, tablet.reader.screen), (2, Screen::Page));
    tablet.reader.act(Act::Open(Screen::Goto));
    for screen in [Screen::Bar, Screen::Page] {
        typed(&mut tablet, &[Key::Escape]);
        assert!(tablet.reader.screen == screen && tablet.reader.open);
    }
    tablet.reader.act(Act::Open(Screen::List { marks: false, from: 0 }));
    typed(&mut tablet, &[Key::PageDown, Key::PageUp, Key::Escape]);
    assert!(tablet.reader.screen == Screen::Page && tablet.reader.at == 2 && tablet.reader.running());
    typed(&mut tablet, &[Key::Escape]);
    assert!(!tablet.reader.running());
}

#[test]
fn touches_turn_pages_and_bring_the_bar() {
    assert_eq!((zone(1404, 0), zone(1404, 467), zone(1404, 468), zone(1404, 935), zone(1404, 936), zone(1404, 1403)), (Act::Turn(false), Act::Turn(false), Act::Open(Screen::Bar), Act::Open(Screen::Bar), Act::Turn(true), Act::Turn(true)));
    let mut tablet = Tablet::new("book.epub", &epub_file(true, false), UPRIGHT);
    let first = tablet.screen.pixels().to_vec();
    // The page alone: no bar, nothing at the foot.
    assert!(tablet.reader.spots.is_empty() && first[..1404 * 100].iter().all(|&pixel| pixel == WHITE));
    // Right third and a swipe to the left turn on; left third and a swipe to the right turn back.
    tablet.tap(1000, 1800);
    assert_eq!(tablet.reader.at, 1);
    tablet.swipe((1000, 900), (400, 950));
    assert_eq!(tablet.reader.at, 2);
    tablet.swipe((300, 900), (800, 900));
    tablet.tap(400, 100);
    assert_eq!(tablet.reader.at, 0);
    tablet.tap(100, 900);
    assert!(tablet.reader.at == 0 && tablet.screen.pixels() == first);
    // The side strips, as they are set: the pages, and the page is drawn; what a book cannot do does nothing.
    for (does, at) in [(Does::Next, 1), (Does::Undo, 1), (Does::Previous, 0), (Does::Previous, 0)] {
        tablet.reader.strip(&mut tablet.screen.canvas(), does);
        assert_eq!((tablet.reader.at, tablet.screen.pixels() == first), (at, at == 0), "{does:?}");
    }
    // The menu's swipe brings the bar and takes it away.
    tablet.reader.strip(&mut tablet.screen.canvas(), Does::Menu);
    assert!(tablet.reader.screen == Screen::Bar && tablet.screen.pixels() != first);
    tablet.reader.strip(&mut tablet.screen.canvas(), Does::Menu);
    assert!(tablet.reader.screen == Screen::Page && tablet.screen.pixels() == first);
    // A swipe up or down, and a finger that only comes down, do nothing.
    tablet.swipe((700, 1500), (700, 600));
    tablet.reader.touch(&mut tablet.screen.canvas(), (1300, 900));
    assert!(tablet.reader.at == 0 && tablet.reader.screen == Screen::Page);
    // The middle brings the bar and the foot; they work; a touch on the page takes them away.
    tablet.tap(700, 900);
    assert_eq!(tablet.reader.screen, Screen::Bar);
    assert!(tablet.screen.pixels() != first);
    tablet.press(Act::Turn(true));
    assert!(tablet.reader.at == 1 && tablet.reader.screen == Screen::Bar);
    tablet.swipe((1000, 900), (400, 900));
    tablet.tap(700, 60);
    assert!(tablet.reader.at == 2 && tablet.reader.screen == Screen::Bar, "a touch on the bar's title does nothing");
    tablet.tap(1300, 900);
    assert!(tablet.reader.at == 2 && tablet.reader.screen == Screen::Page);
    // The pen's tip is a finger. A pen that hovers changes nothing.
    let mut canvas = tablet.screen.canvas();
    tablet.reader.pen(&mut canvas, Pen::Move { x: 1300.0, y: 900.0 });
    tablet.reader.pen(&mut canvas, Pen::Up);
    assert!(canvas.damage().is_none() && tablet.reader.at == 2);
    tablet.reader.pen(&mut canvas, Pen::Down { x: 1300.0, y: 900.0, eraser: false });
    assert!(canvas.damage().is_none());
    tablet.reader.pen(&mut canvas, Pen::Move { x: 1302.0, y: 903.0 });
    tablet.reader.pen(&mut canvas, Pen::Up);
    assert!(canvas.damage().is_some() && tablet.reader.at == 3);
    // The last page is the last; the caret closes.
    (0..200).for_each(|_| tablet.tap(1300, 900));
    assert_eq!(tablet.reader.at, tablet.reader.pages() - 1);
    tablet.tap(700, 900);
    tablet.press(Act::Close);
    assert!(!tablet.reader.running());
}

#[test]
fn the_place_and_the_bookmarks_are_remembered() {
    for (name, file) in [("book.epub", epub_file(false, true)), ("trial.pdf", pdf_file(9, (595, 842)))] {
        let mut tablet = Tablet::new(name, &file, UPRIGHT);
        assert_eq!(tablet.reader.at, 0);
        // Page 4 gets a bookmark, page 7 gets one and loses it, reading stops at page 8.
        for (page, marked) in [(3, true), (6, false)] {
            while tablet.reader.at < page {
                tablet.tap(1300, 900);
            }
            tablet.tap(700, 900);
            assert!(!tablet.reader.marked());
            tablet.press(Act::Mark);
            assert!(tablet.reader.marked());
            if !marked {
                tablet.press(Act::Mark);
                assert!(!tablet.reader.marked());
            }
            tablet.tap(700, 900);
        }
        tablet.tap(1300, 900);
        let (at, picture) = (tablet.reader.at, tablet.screen.pixels().to_vec());
        assert_eq!(at, 7);
        // Kept without closing: a tablet that is switched off loses nothing.
        let kept: Vec<PathBuf> = fs::read_dir(tablet.root.join("state/reader")).unwrap().map(|entry| entry.unwrap().path()).collect();
        assert!(kept.len() == 1 && fs::read_to_string(&kept[0]).unwrap().contains(&format!("{name}\nplace=")));
        tablet.again(UPRIGHT);
        assert!(tablet.reader.at == at && tablet.screen.pixels() == picture && tablet.reader.kept.marks.len() == 1);
        // The bookmark is in the list, and leads to its page.
        tablet.tap(700, 900);
        tablet.press(Act::Open(Screen::List { marks: false, from: 0 }));
        tablet.press(Act::Open(Screen::List { marks: true, from: 0 }));
        assert_eq!(tablet.reader.rows(true).iter().map(|row| row.1).collect::<Vec<_>>(), [3]);
        tablet.press(Act::Go(3));
        assert!(tablet.reader.at == 3 && tablet.reader.screen == Screen::Page && tablet.reader.marked());
        // Another document of the same name elsewhere has a place of its own.
        let other = Tablet::new(name, &file, UPRIGHT);
        assert!(other.reader.at == 0 && other.reader.kept.marks.is_empty());
    }
    // What is kept, as written.
    let folder = std::env::temp_dir().join(format!("reader-test-{}-store", std::process::id()));
    let kept = Kept { place: (4, 1234), style: sized(28), marks: vec![(0, 7), (9, 0)], seen: String::new() };
    store::save(&folder, Path::new("/files/Document/a b.epub"), &kept).unwrap();
    assert_eq!(store::load(&folder, Path::new("/files/Document/a b.epub")), kept);
    assert_eq!(store::load(&folder, Path::new("/files/Document/other.epub")), Kept::default());
    let files: Vec<PathBuf> = fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().path()).collect();
    assert!(files.len() == 1 && files[0].extension().is_some_and(|kind| kind == "txt") && files[0].file_stem().is_some_and(|name| name.len() == 16));
    assert_eq!(fs::read_to_string(&files[0]).unwrap(), "path=/files/Document/a b.epub\nplace=4 1234\nhalf_points=28\nsides=0\nends=0\nlines=145\napart=0\ncolumns=0\nflush=1\ndivide=1\nfaces=1\nsmoothing=0\nmark=0 7\nmark=9 0\n");
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn contents_and_a_typed_page_lead_there() {
    let mut tablet = Tablet::new("book.epub", &epub_file(true, true), UPRIGHT);
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::List { marks: false, from: 0 }));
    let rows = tablet.reader.rows(false);
    assert_eq!(rows.iter().map(|row| (row.0.as_str(), row.2)).collect::<Vec<_>>()[..3], [("Első fejezet", true), ("    A lista", false), ("Második – a vihar", false)]);
    assert!(rows[1].1 > 3 && rows[2].1 > rows[1].1 && rows[3].1 > rows[2].1);
    // The row leads to the page its heading is on, and the list then shows where reading is.
    tablet.press(Act::Go(rows[1].1));
    assert!(tablet.reader.screen == Screen::Page && tablet.words().contains("Alista"));
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::List { marks: false, from: 0 }));
    assert_eq!(tablet.reader.rows(false).iter().map(|row| row.2).collect::<Vec<_>>(), [false, true, false, false]);
    // Back from the list without choosing: the page as it was.
    tablet.press(Act::Page);
    assert!(tablet.reader.screen == Screen::Page && tablet.reader.at == rows[1].1);

    // The number at the foot opens the keyboard: digits only, a number out of reach is not taken.
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::Goto));
    assert_eq!(tablet.reader.screen, Screen::Goto);
    tablet.type_in("999\n");
    assert!(tablet.reader.screen == Screen::Goto && tablet.reader.field.text() == "999");
    (0..3).for_each(|_| tablet.tap(1404 * 7 / 8, 1872 - KEYS * 3 / 4));
    tablet.tap(1404 / 8, 1872 - KEYS / 8);
    assert_eq!(tablet.reader.field.text(), "", "backspace empties it, beside the 0 there is no key");
    tablet.type_in("5\n");
    assert!(tablet.reader.screen == Screen::Page && tablet.reader.at == 4);
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::Goto));
    tablet.type_in("3");
    tablet.press(Act::Typed);
    assert!(tablet.reader.screen == Screen::Page && tablet.reader.at == 2);

    // A long list comes in pages, turned by the pager or a swipe.
    let mut tablet = Tablet::new("trial.pdf", &pdf_file(3, (595, 842)), UPRIGHT);
    tablet.reader.contents = (0..40).map(|n| Entry { title: format!("Part {n}"), depth: 0, place: (n * 3 / 40, 0) }).collect();
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::List { marks: false, from: 0 }));
    // It opens on the page of the list that holds the part being read (the 14th).
    let shown = tablet.reader.rows_shown();
    assert_eq!((shown, tablet.reader.screen), (11, Screen::List { marks: false, from: shown }));
    tablet.press(Act::Open(Screen::List { marks: false, from: 2 * shown }));
    tablet.swipe((1000, 900), (300, 900));
    tablet.swipe((1000, 900), (300, 900));
    assert_eq!(tablet.reader.screen, Screen::List { marks: false, from: 3 * shown });
    tablet.swipe((300, 900), (1000, 900));
    assert_eq!(tablet.reader.screen, Screen::List { marks: false, from: 2 * shown });
}

/// Numbers that look random and are the same on every run.
fn noise(seed: &mut u64) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 11) as usize
}

#[test]
fn damaged_files_are_refused_not_crashed_on() {
    let since = Instant::now();
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    // Cut short anywhere, or with bytes changed anywhere: an error or a document, never a
    // crash, and drawing what opened does not crash either.
    for (pdf, whole) in [(true, pdf_file(3, (595, 842))), (false, epub_file(true, true)), (false, epub_file(false, false))] {
        let mut tries: Vec<Vec<u8>> = (0..40).map(|n| whole[..whole.len() * n / 40].to_vec()).collect();
        for n in 0..80 {
            let mut bad = whole.clone();
            for _ in 0..1 + n % 12 {
                let at = noise(&mut seed) % bad.len();
                bad[at] = noise(&mut seed) as u8;
            }
            tries.push(bad);
        }
        let mut refused = 0;
        for bad in tries {
            if pdf {
                refused += pdf::first(bad.clone(), 120, 160).is_err() as usize;
                refused += pdf::open(bad, "x").is_err() as usize;
            } else {
                match Book::read(bad, "x") {
                    Ok(mut book) => {
                        let sheets = layout::book(&book.chapters, 600, 800, &sized(21));
                        let mut pixels = vec![WHITE; 600 * 800];
                        sheets.iter().take(3).for_each(|sheet| layout::draw(&mut pixels, 600, sheet, true, &mut |name| book.file(name)));
                    }
                    Err(_) => refused += 1,
                }
            }
        }
        println!("{refused} of 120 refused");
        assert!(refused > 0);
    }
    // Chapters with their tags broken: whatever can be read is set, nothing hangs.
    let whole = first_chapter();
    for n in 0..300 {
        let mut bad: Vec<char> = whole.chars().collect();
        bad.truncate(bad.len() - noise(&mut seed) % 2 * (noise(&mut seed) % bad.len()));
        for _ in 0..1 + n % 9 {
            let at = noise(&mut seed) % bad.len();
            bad[at] = ['<', '>', '&', '"', '/', ';', '=', ' ', '\u{0}', 'ő', '!', '-', '[', ']'][noise(&mut seed) % 14];
        }
        let chapter = epub::chapter(&bad.iter().collect::<String>(), "a/b.xhtml", Some(hypher::Lang::Hungarian), &mut |_| Some((300, 200)));
        layout::chapter(&chapter.blocks, 0, 700, 500, &sized(LOOKS[n % 4]).with(Set::Columns, n as i32 % 2));
    }
    // Pictures: cut short or changed, they are left out.
    let whole = png_file(64, 48);
    assert!(picture::decode(&whole).is_some_and(|picture| (picture.w, picture.h, picture.data.len()) == (64, 48, 64 * 48)));
    for n in 0..200 {
        let mut bad = whole[..whole.len() - noise(&mut seed) % 2 * (noise(&mut seed) % whole.len())].to_vec();
        let at = noise(&mut seed) % bad.len().max(1);
        if let Some(byte) = bad.get_mut(at) {
            *byte = n as u8;
        }
        if let Some(picture) = picture::decode(&bad) {
            assert_eq!(picture.data.len(), picture.w * picture.h);
        }
        assert!(picture::decode(&[b"\xff\xd8\xff\xe0".as_slice(), &bad].concat()).is_none());
    }
    // Not a document at all, an empty file, a file that is not there, a PDF without pages.
    for (name, file) in [("a.pdf", b"Not a PDF.".to_vec()), ("b.epub", b"PK\x03\x04 not an archive".to_vec()), ("c.epub", Vec::new()), ("d.pdf", Vec::new()), ("e", b"?".to_vec())] {
        let mut tablet = Tablet::new(name, &file, UPRIGHT);
        assert!(matches!(tablet.reader.doc, Doc::None) && tablet.reader.pages() == 0);
        // Nothing to turn, nothing remembered; the caret closes.
        tablet.tap(1300, 900);
        tablet.swipe((1000, 900), (300, 900));
        tablet.tap(700, 900);
        assert!(tablet.reader.running() && !tablet.root.join("state").exists());
        tablet.press(Act::Close);
        assert!(!tablet.reader.running() && !tablet.root.join("state").exists());
    }
    let mut gone = Tablet::new("here.pdf", b"", UPRIGHT);
    fs::remove_file(gone.root.join("here.pdf")).unwrap();
    gone.again(LYING);
    assert!(matches!(gone.reader.doc, Doc::None));
    assert!(since.elapsed() < Duration::from_secs(120), "damaged files take too long: {:?}", since.elapsed());
}

/// A PPM file's width and height, and its bytes after the head.
fn ppm(file: &[u8]) -> (usize, usize, &[u8]) {
    let head = std::str::from_utf8(&file[..file.iter().enumerate().filter(|(_, &byte)| byte == b'\n').nth(2).unwrap().0]).unwrap();
    let words: Vec<&str> = head.split_whitespace().collect();
    assert!(words[0] == "P6" && words[3] == "255");
    let (w, h) = (words[1].parse().unwrap(), words[2].parse().unwrap());
    (w, h, &file[head.len() + 1..])
}

#[test]
fn thumbnails_of_both_kinds() {
    let folder = std::env::temp_dir().join(format!("reader-test-{}-thumb", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let check = |name: &str, file: Vec<u8>, room: (usize, usize), wanted: (usize, usize)| {
        fs::write(folder.join(name), file).unwrap();
        let file = thumb(&folder.join(name), room.0, room.1).unwrap().ppm();
        let (w, h, pixels) = ppm(&file);
        assert!(w.abs_diff(wanted.0) <= 1 && h.abs_diff(wanted.1) <= 1 && w <= room.0 && h <= room.1, "{name}: {w} x {h}");
        // Greys only, the four of them, and something to see.
        assert!(pixels.len() == w * h * 3 && pixels.chunks(3).all(|pixel| pixel[0] == pixel[1] && pixel[1] == pixel[2] && pixel[0] % 85 == 0));
        assert!(pixels.contains(&255) && pixels.iter().filter(|&&byte| byte < 255).count() > w * h / 50, "{name} is empty");
        if let Some(shots) = std::env::var_os("READER_SHOTS") {
            fs::write(Path::new(&shots).join(format!("thumb-{name}.ppm")), file).unwrap();
        }
    };
    // A PDF's first page, as large as fits in the box, in its own proportions.
    check("a4.pdf", pdf_file(2, (595, 842)), (300, 400), (282, 400));
    check("wide.pdf", pdf_file(1, (960, 540)), (300, 400), (300, 168));
    // An EPUB's cover; never larger than it is. Without a cover, the first page of text.
    check("cover.epub", epub_file(true, true), (300, 400), (300, 400));
    check("old.epub", epub_file(false, true), (240, 400), (240, 320));
    check("large.epub", epub_file(true, true), (2000, 2000), (600, 800));
    check("text.epub", epub_file(true, false), (300, 400), (300, 400));
    // What cannot be read gives an error and no picture.
    fs::write(folder.join("bad.pdf"), b"%PDF-1.4 nothing").unwrap();
    fs::write(folder.join("bad.epub"), b"nothing").unwrap();
    assert!(thumb(&folder.join("bad.pdf"), 300, 400).is_err() && thumb(&folder.join("bad.epub"), 300, 400).is_err());
    assert!(thumb(&folder.join("gone.pdf"), 300, 400).is_err() && thumb(&folder.join("a4.pdf"), 0, 400).is_err() && thumb(&folder.join("a4.pdf"), 300, 100_000).is_err());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn pictures_are_made_smaller_and_reduced_to_four_greys() {
    assert_eq!((picture::within(300, 200, (1148, 1600), 2), picture::within(3000, 2000, (1148, 1600), 2), picture::within(100, 4000, (1148, 1600), 2), picture::within(600, 800, (300, 400), 1)), ((600, 400), (1148, 765), (40, 1600), (300, 400)));
    let slope = Grey { w: 256, h: 64, data: (0..256 * 64).map(|at| (at % 256) as u8).collect() };
    let small = slope.scaled(64, 16);
    assert!((small.w, small.h, small.data.len()) == (64, 16, 64 * 16) && small.data[0] < 4 && small.data[63] > 250 && small.data.windows(2).take(63).all(|pair| pair[0] < pair[1]));
    // A pattern keeps the tone: the mean of a patch stays near what it was.
    let mut tones = slope.clone();
    tones.four(false);
    assert!(tones.data.iter().all(|grey| grey % 85 == 0));
    for x in [20, 70, 128, 200, 236] {
        let mean = |picture: &Grey| (0..64).flat_map(|y| (x - 8..x + 8).map(move |x| (x, y))).map(|(x, y)| picture.data[y * 256 + x] as i32).sum::<i32>() / (64 * 16);
        assert!((mean(&tones) - mean(&slope)).abs() < 12, "at {x}: {} for {}", mean(&tones), mean(&slope));
    }
    // A letter's edge (grey between black and white) takes the nearest grey, the same in
    // every row, whatever the pattern would do there.
    let mut edge = Grey { w: 4, h: 8, data: [0, 100, 255, 255].repeat(8) };
    edge.four(true);
    assert_eq!(edge.data, [0, 85, 255, 255].repeat(8));
    // Laid onto a screen where it belongs, cut off at the edges.
    let mut pixels = vec![WHITE; 6 * 4];
    Grey { w: 3, h: 3, data: vec![0; 9] }.onto(&mut pixels, 6, 4, 2, 1);
    assert_eq!(pixels.iter().map(|&pixel| (pixel == 0) as u8).collect::<Vec<_>>(), [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1]);
    assert_eq!(Grey::of(&pixels, 6).ppm()[..11], *b"P6\n6 4\n255\n");
}

#[test]
fn screens() {
    // The made-up documents themselves, to try on the tablet.
    if let Some(folder) = std::env::var_os("READER_SHOTS") {
        fs::write(Path::new(&folder).join("trial.pdf"), pdf_file(5, (595, 842))).unwrap();
        fs::write(Path::new(&folder).join("trial.epub"), epub_file(true, true)).unwrap();
    }
    // A PDF page, with the bar and the foot.
    let mut tablet = Tablet::new("trial.pdf", &pdf_file(5, (595, 842)), UPRIGHT);
    tablet.tap(700, 900);
    tablet.press(Act::Mark);
    tablet.shot("pdf-bar");
    // Its contents; the bookmarks.
    tablet.press(Act::Open(Screen::List { marks: false, from: 0 }));
    tablet.shot("pdf-contents");
    tablet.press(Act::Open(Screen::List { marks: true, from: 0 }));
    tablet.shot("pdf-bookmarks");

    // An EPUB: the chapter's first page at two sizes, a page of plain text, the lists and the picture.
    let mut tablet = Tablet::new("A szél és a kő.epub", &epub_file(true, true), UPRIGHT);
    tablet.shot("epub-opening");
    tablet.tap(1300, 900);
    tablet.shot("epub-page");
    let list = tablet.reader.rows(false)[1].1;
    tablet.reader.act(Act::Go(list));
    tablet.draw();
    tablet.shot("epub-lists");
    tablet.tap(1300, 900);
    tablet.shot("epub-picture");
    tablet.reader.act(Act::Go(0));
    tablet.tap(700, 900);
    tablet.shot("epub-bar");
    tablet.press(Act::Open(Screen::Look));
    tablet.shot("epub-look");
    tablet.look(sized(28));
    tablet.shot("epub-opening-largest");
    tablet.tap(1300, 900);
    tablet.shot("epub-page-largest");
    tablet.tap(700, 900);
    tablet.look(sized(18));
    tablet.tap(1300, 900);
    tablet.shot("epub-page-small");
    // Contents, with a title too long for its row; no bookmarks yet; typing a page.
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::List { marks: false, from: 0 }));
    tablet.shot("contents");
    tablet.press(Act::Open(Screen::List { marks: true, from: 0 }));
    tablet.shot("bookmarks-none");
    tablet.press(Act::Page);
    tablet.tap(700, 900);
    tablet.press(Act::Open(Screen::Goto));
    tablet.type_in("12");
    tablet.shot("goto");
    // A document without a contents list.
    tablet.reader.contents.clear();
    tablet.press(Act::Open(Screen::Bar));
    tablet.press(Act::Open(Screen::List { marks: false, from: 0 }));
    tablet.shot("contents-none");

    // Lying: an EPUB page, the bar, the contents in pages, the keyboard.
    let mut tablet = Tablet::new("book.epub", &epub_file(false, true), LYING);
    tablet.tap(1800, 700);
    tablet.shot("lying-epub-page");
    tablet.tap(900, 700);
    tablet.press(Act::Mark);
    tablet.press(Act::Open(Screen::Look));
    tablet.shot("lying-epub-look");
    tablet.press(Act::Open(Screen::Bar));
    tablet.reader.contents = (0..30).map(|n| Entry { title: format!("Chapter {}", n + 1), depth: (n % 3 != 0) as usize, place: (n / 10, n % 10 * 30) }).collect();
    tablet.press(Act::Open(Screen::List { marks: false, from: 0 }));
    tablet.shot("lying-contents");
    tablet.press(Act::Open(Screen::List { marks: true, from: 0 }));
    tablet.shot("lying-bookmarks");
    tablet.press(Act::Page);
    tablet.tap(900, 700);
    tablet.press(Act::Open(Screen::Goto));
    tablet.shot("lying-goto");
    let mut tablet = Tablet::new("trial.pdf", &pdf_file(5, (595, 842)), LYING);
    tablet.tap(900, 700);
    tablet.shot("lying-pdf-bar");

    // What cannot be read, upright and lying; a PDF before its first page is drawn.
    for (name, size) in [("broken", UPRIGHT), ("lying-broken", LYING)] {
        let mut tablet = Tablet::new("A report that was cut off in the middle of the download.pdf", b"%PDF-1.7 and then nothing", size);
        assert!(tablet.ink() > 2000);
        tablet.shot(name);
    }
    let mut tablet = Tablet::new("trial.pdf", &pdf_file(1, (595, 842)), UPRIGHT);
    tablet.reader.fit(UPRIGHT);
    let mut pixels = vec![WHITE; (UPRIGHT.0 * UPRIGHT.1) as usize];
    tablet.reader.paint(&mut pixels);
    tablet.screen.canvas().update(&pixels);
    assert!(tablet.ink() > 500 && tablet.ink() < 20_000);
    tablet.shot("pdf-opening");
}

/// A real document, for a look and for times; `READER_PAGES=3,40` chooses the pages shown.
/// `READER_REAL=file READER_SHOTS=folder cargo test --release a_real_document -- --ignored --nocapture`
#[test]
#[ignore]
fn a_real_document() {
    let Some(file) = std::env::var_os("READER_REAL").map(PathBuf::from) else { return };
    let (since, name) = (Instant::now(), format!("real.{}", file.extension().unwrap_or_default().to_string_lossy()));
    let mut tablet = Tablet::new(&name, &fs::read(&file).unwrap(), if std::env::var_os("READER_LYING").is_some() { LYING } else { UPRIGHT });
    println!("{} pages, {} lines of contents, {} pictures; the first page stands {:?} after starting", tablet.reader.pages(), tablet.reader.contents.len(), tablet.reader.sheets.iter().flat_map(|sheet| &sheet.parts).filter(|part| matches!(part, Part::Picture { .. })).count(), since.elapsed());
    tablet.shot("real-1");
    let mut times = Vec::new();
    for _ in 1..tablet.reader.pages().min(40) {
        let since = Instant::now();
        tablet.tap(tablet.screen.size().0 - 100, 700);
        times.push(since.elapsed().as_millis());
    }
    times.sort();
    println!("a turn and the drawing of the page after next: median {} ms, slowest {} ms", times.get(times.len() / 2).unwrap_or(&0), times.last().unwrap_or(&0));
    for page in std::env::var("READER_PAGES").unwrap_or_default().split(',').filter_map(|page| page.parse::<usize>().ok()) {
        tablet.reader.act(Act::Go(page - 1));
        tablet.draw();
        tablet.shot(&format!("real-{page}"));
    }
    tablet.reader.act(Act::Open(Screen::List { marks: false, from: 0 }));
    tablet.draw();
    tablet.shot("real-contents");
    // What the first pages say, to compare with another program's `pdftotext`.
    if let (Doc::Pdf(pdf), Some(out)) = (&tablet.reader.doc, std::env::var_os("READER_WORDS")) {
        let since = Instant::now();
        let pages: Vec<_> = (0..pdf.sizes.len().min(40)).map(|page| pdf::said(&pdf.words(page))).collect();
        println!("the words of a page: {:?}", since.elapsed() / pages.len() as u32);
        fs::write(out, pages.join("\n")).unwrap();
    }
}

#[test]
fn a_locked_document_is_not_read() {
    let mut tablet = Tablet::new("Letter.pdf", &pdf_file(3, (595, 842)), UPRIGHT);
    assert_eq!(tablet.reader.pages(), 3);
    let read = tablet.screen.pixels().to_vec();
    // The Supernote software's lock on it, as `ui::lock` is told of it.
    fs::write(tablet.root.join(ui::lock::LIST), "Letter.pdf\n").unwrap();
    for size in [UPRIGHT, LYING] {
        tablet.again(size);
        assert!(matches!(tablet.reader.doc, Doc::None) && tablet.reader.locked && tablet.reader.pages() == 0 && tablet.reader.title == "Letter");
        tablet.shot("locked");
    }
    tablet.again(UPRIGHT);
    assert!(tablet.screen.pixels() != read.as_slice());
    // No small picture of it either; and the caret closes.
    assert!(thumb(&tablet.root.join("Letter.pdf"), 300, 400).is_err());
    tablet.press(Act::Close);
    assert!(!tablet.reader.running());
    // Without the lock it is the document again.
    fs::remove_file(tablet.root.join(ui::lock::LIST)).unwrap();
    tablet.again(UPRIGHT);
    assert!(tablet.reader.pages() == 3 && !tablet.reader.locked && thumb(&tablet.root.join("Letter.pdf"), 300, 400).is_ok());
}

thread_local! {
    static KEPT: std::cell::RefCell<Vec<Excerpt>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Tablet {
    /// To the marking of words, by the bar.
    fn mark(&mut self) {
        self.reader.keep = |excerpt| {
            KEPT.with_borrow_mut(|kept| kept.push(excerpt.clone()));
            "Added to digests."
        };
        let (w, h) = self.screen.size();
        self.tap(w / 2, h / 2);
        self.press(Act::Open(Screen::Digest(None)));
    }

    /// Drags from the middle of one word on the screen to the middle of another.
    fn drag(&mut self, first: usize, last: usize) {
        let middle = |n: usize| {
            let place = self.reader.words[n].0;
            (place.x + place.w / 2, place.y + place.h / 2)
        };
        let (from, to) = (middle(first), middle(last));
        self.swipe(from, to);
        assert_eq!(self.reader.screen, Screen::Digest(Some(Chosen::Words(first.min(last), first.max(last)))), "from {from:?} to {to:?}");
    }

    fn kept(&mut self) -> Excerpt {
        self.press(Act::Keep);
        assert_eq!((self.reader.screen, self.reader.said), (Screen::Page, "Added to digests."));
        KEPT.take().pop().unwrap()
    }

    /// The program started from the planner, at the place it kept.
    fn visit(&mut self, place: &str, size: (i32, i32)) {
        let (part, item) = place.split_once(' ').unwrap();
        self.reader = Reader::new(&self.root.join(&self.name), &self.root.join("state/reader"));
        (self.reader.visit, self.reader.screen) = (Some((part.parse().unwrap(), item.parse().unwrap())), Screen::Page);
        self.screen = Image::new(size.0, size.1);
        self.draw();
    }
}

fn text(excerpt: &Excerpt) -> &str {
    if let What::Text(text) = &excerpt.what { text } else { panic!("{:?}", excerpt.what) }
}

/// The words of a PDF page are where they are drawn, on a page that fits and on one that is
/// read in steps; what is marked says what stands there, and is found again.
#[test]
fn words_marked_in_a_pdf() {
    for (page, size, steps) in [((595, 842), (1404, 1872), 0), ((612, 792), (1872, 1404), 1)] {
        let mut tablet = Tablet::new("trial.pdf", &pdf_file(4, page), size);
        for _ in 0..if steps > 0 { 3 } else { 1 } {
            tablet.swipe((900, 700), (400, 700)); // on
        }
        assert_eq!((tablet.reader.at, tablet.reader.step), (1, steps), "{size:?}");
        let bare = tablet.screen.pixels().to_vec();
        tablet.mark();
        // There is ink in every word's box, and white after it.
        let words = tablet.reader.words.clone();
        let ink = |place: Rect| (place.y..place.y + place.h).flat_map(|y| (place.x..place.x + place.w).map(move |x| (x, y))).filter(|&(x, y)| (0..size.0).contains(&x) && (0..size.1).contains(&y) && bare[(y * size.0 + x) as usize] == BLACK).count() as i32;
        let inside: Vec<_> = words.iter().filter(|(place, _)| place.y + place.h < size.1 - 4).collect();
        assert!(inside.len() > 100);
        for (place, n) in inside {
            assert!(ink(*place) * 12 > place.w * place.h, "{:?} at {place:?}", tablet.reader.lines[*n]);
            assert!(ink(Rect::new(place.x + place.w + 3, place.y, 3, place.h)) == 0, "after {:?}", tablet.reader.lines[*n]);
        }
        // "nine grey stones ... Line 5", over the end of a line, from the end to the beginning.
        let line = words.iter().position(|(_, n)| tablet.reader.lines[*n].text == "nine").unwrap();
        tablet.drag(line + 14, line);
        tablet.shot(if steps > 0 { "digest-pdf-lying" } else { "digest-pdf" });
        let kept = tablet.kept();
        assert!(text(&kept).starts_with("nine grey stones and the sound of rain on a tin roof. Line ") && text(&kept).ends_with(" of"), "{}", text(&kept));
        assert_eq!((kept.digest, kept.source.as_str(), kept.file.file_name().unwrap().to_str().unwrap()), (true, "Próba – egy kis PDF, page 2", "trial.pdf"));
        tablet.shot(if steps > 0 { "digest-kept-lying" } else { "digest-kept" });
        // From the planner: the same page and the same part of it, and reading stays where it was.
        tablet.press_away();
        tablet.reader.go(3);
        tablet.visit(&kept.place, size);
        assert_eq!((tablet.reader.at, tablet.reader.step, tablet.reader.kept.place), (1, steps, (3, 0)));
        assert!(tablet.screen.pixels() == bare);
        tablet.again(size);
        assert_eq!(tablet.reader.at, 3);
        // A part without words: a picture of it, as it is on the page.
        tablet.visit(&kept.place, size);
        let picture = if steps > 0 { ((300, 760), (700, 1060)) } else { ((230, 1300), (560, 1640)) };
        tablet.mark();
        tablet.swipe(picture.0, picture.1);
        assert!(matches!(tablet.reader.screen, Screen::Digest(Some(Chosen::Area(_)))), "{:?}", tablet.reader.screen);
        tablet.shot(if steps > 0 { "digest-area-lying" } else { "digest-area" });
        let What::Picture(w, h, greys) = tablet.kept().what else { panic!() };
        assert!((w, h) == ((picture.1 .0 - picture.0 .0) as usize, (picture.1 .1 - picture.0 .1) as usize) && greys.len() == w * h);
        assert!(greys.iter().enumerate().all(|(n, &grey)| grey as u32 == bare[((picture.0 .1 as usize + n / w) * size.0 as usize) + picture.0 .0 as usize + n % w] & 255));
        assert!(greys.iter().filter(|&&grey| grey < 255).count() > w * h / 4);
    }
}

#[test]
fn a_word_divided_in_a_pdf_is_whole_again() {
    let word = |text: &str, line| pdf::Word { at: (0.0, 0.0), size: (1.0, 1.0), text: text.into(), line };
    assert_eq!(pdf::said(&[word("the", true), word("won-", false), word("derful", true), word("Jean-", false), word("Luc", true), word("so\u{ad}", false), word("ft", true), word("a-", false), word("b", false)]), "the wonderful Jean- Luc soft a- b");
    assert_eq!(pdf::said(&[]), "");
    assert_eq!(pdf::said(&[word("oﬃce", true), word("ﬁles", false)]), "office files");
    // A space that the document takes back again divides no word; white without one does.
    let line = b"(Line 1 of page 1: a lamp, a kettle, nine grey stones and the sound of rain on a tin roof.) Tj T*";
    let mut file = pdf_file(1, (595, 842));
    let at = file.windows(line.len()).position(|part| part == line).unwrap();
    file[at..at + line.len()].copy_from_slice(format!("{:<1$}", "[(for ) 253 (mat) -300 (is)] TJ T*", line.len()).as_bytes());
    let tablet = Tablet::new("trial.pdf", &file, UPRIGHT);
    let Doc::Pdf(pdf) = &tablet.reader.doc else { panic!() };
    assert_eq!(pdf.words(0)[6..9].iter().map(|word| (word.text.as_str(), word.line)).collect::<Vec<_>>(), [("format", true), ("is", false), ("Line", true)]);
}

/// In a book the same, at every size of the text: divided words are whole, and what is marked
/// is found again on another page of another screen.
#[test]
fn words_marked_in_a_book() {
    let mut tablet = Tablet::new("book.epub", &epub_file(true, false), (1404, 1872));
    for (screen, size) in [((1404, 1872), 21), ((1872, 1404), 28), ((1404, 1872), 28)] {
        tablet.again(screen);
        tablet.reader.act(Act::Look(sized(size)));
        tablet.reader.act(Act::Go(1));
        tablet.draw();
        tablet.mark();
        let count = tablet.reader.words.len();
        assert!(count > 20);
        assert!(tablet.reader.words.iter().all(|(place, _)| place.y + place.h < screen.1 - FOOT), "words under the buttons: {:?}", tablet.reader.words.last());
        tablet.drag(count - 3, 2);
        tablet.shot(&format!("digest-book-{}-{size}", screen.0));
        let sheet = &tablet.reader.sheets[tablet.reader.at];
        // Every word that is drawn, but for the list's bullets and with the divided ones whole.
        let words = layout::words(sheet);
        assert_eq!(words.len(), count);
        let blocks = if let Doc::Epub(book) = &tablet.reader.doc { &book.chapters[sheet.chapter].blocks } else { panic!() };
        let whole = layout::said(blocks, 0, usize::MAX);
        let kept = tablet.kept();
        let said = text(&kept).to_string();
        assert!(whole.contains(&said) && said.len() > 100 && !said.contains('\u{ad}'), "{said}");
        tablet.press_away();
        tablet.reader.act(Act::Go(0));
        tablet.visit(&kept.place, (1872, 1404));
        // Its first word is on the page that opens.
        let first = kept.place.split_once(' ').unwrap().1.parse::<usize>().unwrap();
        assert!(layout::words(&tablet.reader.sheets[tablet.reader.at]).iter().any(|&(_, item)| item == first));
    }
    // A word in two weights is one word, wherever in it one touches.
    let piece = |text: &str, bold, glue| Piece { text: text.into(), lang: None, face: if bold { Face::Bold } else { Face::Regular }, glue, line: false };
    let blocks = [Block::Text { pieces: vec![piece("One", false, false), piece("half", true, false), piece("hearted", false, true), piece("try.", false, false)], head: 0, indent: 0, mark: "•".into() }, Block::Gap, Block::Text { pieces: vec![piece("Next", false, false)], head: 0, indent: 0, mark: String::new() }];
    assert_eq!((layout::said(&blocks, 2, 2), layout::said(&blocks, 1, 1), layout::said(&blocks, 3, 5)), ("halfhearted".into(), "halfhearted".into(), "try.\nNext".into()));
    let sheet = layout::chapter(&blocks, 0, 1404, 1872, &sized(21)).remove(0);
    assert_eq!(layout::words(&sheet).iter().map(|word| word.1).collect::<Vec<_>>(), [0, 1, 2, 3, 5]);
}

/// The first screen of a tall page has text down to its lower edge: there the buttons stand at
/// the upper one, and what is marked is on that screen.
#[test]
fn the_buttons_leave_the_words_free() {
    let mut tablet = Tablet::new("trial.pdf", &pdf_file(2, (612, 792)), LYING);
    tablet.mark();
    let panel = tablet.reader.panel();
    assert_eq!(panel.y, 0);
    assert!(tablet.reader.words.iter().all(|(place, _)| !panel.contains((place.x, place.y))));
    let last = tablet.reader.words.len() - 1;
    tablet.drag(last - 3, last);
    tablet.shot("digest-top-lying");
    let kept = tablet.kept();
    assert_eq!(text(&kept).split(' ').count(), 4);
    tablet.visit(&kept.place, LYING);
    assert_eq!((tablet.reader.at, tablet.reader.step), (0, 1), "the last line comes with what follows it");
}

/// Nothing is marked by a tap on white, by "Cancel", or when the screen is turned meanwhile.
#[test]
fn marking_left_alone() {
    let mut tablet = Tablet::new("trial.pdf", &pdf_file(2, (595, 842)), (1404, 1872));
    tablet.mark();
    tablet.tap(700, 1690);
    assert_eq!(tablet.reader.screen, Screen::Digest(None));
    assert!(tablet.reader.spots.iter().all(|(_, act)| *act != Act::Keep));
    tablet.drag(3, 3);
    tablet.press(Act::Page);
    assert_eq!(tablet.reader.screen, Screen::Page);
    tablet.mark();
    tablet.screen = Image::new(1872, 1404);
    tablet.draw();
    assert_eq!(tablet.reader.screen, Screen::Page);
    // A damaged page has no words, and no harm is done.
    let mut file = pdf_file(2, (595, 842));
    let at = file.windows(6).rposition(|part| part == b"stream").unwrap() - 900;
    file[at..at + 60].fill(b'(');
    let mut tablet = Tablet::new("trial.pdf", &file, (1404, 1872));
    tablet.mark();
    tablet.swipe((300, 300), (900, 900));
    assert!(KEPT.take().is_empty());
    // A place that is no longer there: the nearest one, never a crash.
    for (name, file) in [("trial.pdf", pdf_file(2, (595, 842))), ("book.epub", epub_file(true, false)), ("broken.pdf", b"nothing".to_vec())] {
        let mut tablet = Tablet::new(name, &file, (1404, 1872));
        tablet.visit("9999 9999999", LYING);
        if name != "broken.pdf" {
            tablet.mark();
        }
    }
}

impl Tablet {
    /// The notice goes with the next touch, which does nothing else than turn the page back.
    fn press_away(&mut self) {
        self.reader.said = "";
    }
}
