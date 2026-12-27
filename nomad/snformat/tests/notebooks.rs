// SPDX-License-Identifier: Apache-2.0
//! Notebooks there and back: first ones made here, then real ones. The real ones are
//! private, so they are not here: point SUPERNOTE_FIXTURES at folders of `.note` and `.mark`
//! files (several with `:` between) and the tests from `there_and_back` on run over all of
//! them; without it they pass without doing anything. `cargo test -- --nocapture` prints
//! what they counted.

use snformat::stroke::{self, colour, pen};
use snformat::{get, rle, set, Item, Layer, LayerInfo, Notebook, Stroke};

/// A Nomad's notebook of our own making with one of everything: ink in black, grey and a
/// smoothed edge, strokes, a star, a second and a hidden third layer, a title, a keyword, a link.
fn made() -> Notebook {
    let mut notebook = Notebook::new("N6");
    let (width, height) = notebook.size();
    let bitmap = |ink: &[(std::ops::Range<usize>, std::ops::Range<usize>, u8)]| {
        let mut pixels = vec![rle::CLEAR; width * height];
        for (xs, ys, colour) in ink {
            ys.clone().for_each(|y| pixels[y * width + xs.start..y * width + xs.end].fill(*colour));
        }
        Some(rle::encode(&pixels))
    };
    let mut page = notebook.blank();
    page.layers[0].bitmap = bitmap(&[(100..300, 100..110, rle::BLACK), (100..300, 200..210, rle::DARK), (5..6, 300..301, 0x7f)]);
    page.set_strokes(&[Stroke::ink((1404, 1872), pen::NEEDLE, colour::BLACK, 1000, &[(100.0, 105.0, 2000), (300.0, 105.0, 2100)])]);
    assert!(page.add_star((1404, 1872), [(700.0, 100.0), (730.0, 190.0), (650.0, 135.0), (750.0, 135.0), (670.0, 190.0)]));
    notebook.pages.push(page);

    // White ink on layer 1 over black on the main layer, and black on layer 2, which is hidden.
    let mut page = notebook.blank();
    page.layers[0].bitmap = bitmap(&[(10..20, 10..20, rle::BLACK)]);
    for (at, name, ink) in [(1, "LAYER1", (15..25, 15..25, rle::WHITE)), (2, "LAYER2", (500..510, 500..510, rle::BLACK))] {
        page.layers.insert(at, Layer { name: name.into(), fields: Layer::fields(name), bitmap: bitmap(&[ink]) });
    }
    let mut info = page.layer_info();
    for layer in info.iter_mut().filter(|layer| layer.id == 1 || layer.id == 2) {
        (layer.deleted, layer.visible) = (false, layer.id == 1);
    }
    set(&mut page.fields, "LAYERINFO", LayerInfo::text(&info));
    set(&mut page.fields, "LAYERSEQ", "LAYER2,LAYER1,MAINLAYER,BGLAYER");
    notebook.pages.push(page);

    let small = |rect: [u32; 4]| rle::encode(&vec![rle::BLACK; (rect[2] * rect[3]) as usize]);
    notebook.items.push(Item::title(1, [100, 90, 200, 30], 1000254, small([100, 90, 200, 30])));
    notebook.items.push(Item::keyword(2, [10, 10, 15, 15], "square"));
    let link = Item::link(2, [500, 500, 10, 10], 4, "https://example.org/", "none", "none", small([500, 500, 10, 10]));
    notebook.items.push(link);
    notebook
}

/// The footer's fields, read here by hand.
fn footer(bytes: &[u8]) -> Vec<(String, usize)> {
    let at = u32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap()) as usize;
    let text = String::from_utf8_lossy(&bytes[at + 4..bytes.len() - 8]).into_owned();
    let field = |field: &str| field.trim_end_matches('>').split_once(':').map(|(key, value)| (key.to_string(), value.parse().unwrap()));
    text.split('<').skip(1).filter_map(field).collect()
}

/// (c) What we write, read the way supernote-tool reads a notebook: `walk` below is its
/// parser.py in small, and has nothing of this crate in it.
#[test]
fn ours_read_their_way() {
    let notebook = made();
    let bytes = notebook.write();
    // The signature, the header at 24, and at the end "tail" and where the footer is.
    assert!(bytes.starts_with(b"noteSN_FILE_VER_20260016") && bytes[bytes.len() - 8..].starts_with(b"tail"));
    let (found, unused) = walk_and_measure(&bytes);
    assert_eq!(unused, 0);
    let labels: Vec<&str> = found.iter().map(|(label, _)| &label[..]).collect();
    let page = |index: usize, layers: &[&str], blocks: &[&str]| {
        let mut labels = vec![format!("page {index}")];
        labels.extend(layers.iter().flat_map(|layer| [format!("page {index} {layer}"), format!("page {index} {layer} bitmap")]));
        labels.extend(blocks.iter().map(|block| format!("page {index} {block}")));
        labels
    };
    let mut expected: Vec<String> = ["signature", "header", "TITLE_000100900100", "TITLE_000100900100 data", "KEYWORD_00020010", "KEYWORD_00020010 data"].map(String::from).to_vec();
    expected.extend(["LINKO_00020500050000100010", "LINKO_00020500050000100010 data", "STYLE_style_white"].map(String::from));
    expected.extend(page(0, &["MAINLAYER", "BGLAYER"], &["TOTALPATH"]));
    expected.extend(page(1, &["MAINLAYER", "LAYER1", "LAYER2", "BGLAYER"], &[]));
    assert_eq!(labels, expected);
    // And what it finds is what we put in.
    let part = |label: &str| &found.iter().find(|(l, _)| l == label).unwrap_or_else(|| panic!("{label}")).1;
    assert_eq!(part("page 0 MAINLAYER bitmap"), notebook.pages[0].layers[0].bitmap.as_ref().unwrap());
    assert_eq!(part("page 1 LAYER2 bitmap"), notebook.pages[1].layers[2].bitmap.as_ref().unwrap());
    assert_eq!(part("page 0 TOTALPATH"), &stroke::encode(&notebook.pages[0].strokes().unwrap()));
    assert_eq!(part("KEYWORD_00020010 data"), b"square");
    assert_eq!(part("TITLE_000100900100 data"), notebook.items[0].data.as_ref().unwrap());
    assert_eq!(rle::decode(part("page 1 BGLAYER bitmap"), 1404 * 1872, false).unwrap(), vec![rle::CLEAR; 1404 * 1872]);
    let header = String::from_utf8(part("header").clone()).unwrap();
    assert!(header.starts_with("<MODULE_LABEL:none><FILE_TYPE:NOTE><APPLY_EQUIPMENT:N6><FINALOPERATION_PAGE:1>") && header.ends_with("<ANTIALIASING_CONVERT:2>"));
    let star = String::from_utf8(part("page 0").clone()).unwrap();
    assert!(star.starts_with("<PAGESTYLE:style_white><PAGESTYLEMD5:0><LAYERINFO:[{\"layerId\"#3,") && star.contains("<TOTALPATH>") && star.contains("<ORIENTATION:1000>"));
    assert!(star.ends_with("<FIVESTAR:845,5949,1606,5696,1141,6372,1141,5527,1606,6203,1>"), "{star}");
    // The footer in a tablet's order, and the white paper in the file once for both pages.
    let footer = footer(&bytes);
    let keys: Vec<&str> = footer.iter().map(|(key, _)| &key[..]).collect();
    let order = ["PAGE1", "PAGE2", "TITLE_000100900100", "KEYWORD_00020010", "LINKO_00020500050000100010", "COVER_0", "DIRTY", "FILE_FEATURE", "STYLE_style_white"];
    assert_eq!(keys, order);
    assert_eq!((footer[5].1, footer[6].1, footer[7].1), (0, 0, 24));
    let text = String::from_utf8_lossy(&bytes);
    let papers: Vec<usize> = text.match_indices("<LAYERNAME:BGLAYER><LAYERPATH:0><LAYERBITMAP:").map(|(at, found)| text[at + found.len()..].split('>').next().unwrap().parse().unwrap()).collect();
    assert_eq!(papers, [footer[8].1; 2]);

    // Read by us again it is the notebook it was, and written again the same file.
    let read = Notebook::read(&bytes).unwrap();
    assert!(read == notebook && read.write() == bytes);
    assert_eq!((read.titles().count(), read.keywords().count(), read.links().count()), (1, 1, 1));
    assert_eq!(read.keywords().next().unwrap().word().as_deref(), Some("square"));
    assert_eq!(read.links().next().unwrap().target().as_deref(), Some("https://example.org/"));
    assert_eq!((read.items[0].page(), read.items[0].rect()), (Some(1), Some([100, 90, 200, 30])));
    let strokes = read.pages[0].strokes().unwrap();
    assert_eq!((strokes.len(), strokes[0].pen, &strokes[1].kind[..], strokes[1].number), (2, pen::NEEDLE, "fiveStarsSignal", 2));
    assert_eq!(read.pages[0].stars(), [[845, 5949, 1606, 5696, 1141, 6372, 1141, 5527, 1606, 6203, 1]]);
}

#[test]
fn pictures_of_ours() {
    let mut notebook = made();
    let width = 1404;
    // Black, the grey of the pen, a smoothed edge as its own grey, and white paper.
    let picture = notebook.picture(0).unwrap();
    assert_eq!((picture.len(), picture[105 * width + 200], picture[205 * width + 200], picture[300 * width + 5], picture[0]), (1404 * 1872, 0, 157, 0x7f, 255));
    assert_eq!(picture.iter().filter(|&&grey| grey != 255).count(), 200 * 10 * 2 + 1);
    // Layer 1 lies over the main layer; layer 2 is hidden.
    let picture = notebook.picture(1).unwrap();
    assert_eq!((picture[12 * width + 12], picture[17 * width + 17], picture[22 * width + 22], picture[505 * width + 505]), (0, 254, 254, 255));
    // The other way round, and layer 2 shown.
    let mut info = notebook.pages[1].layer_info();
    info.iter_mut().for_each(|layer| layer.visible = true);
    set(&mut notebook.pages[1].fields, "LAYERINFO", LayerInfo::text(&info));
    set(&mut notebook.pages[1].fields, "LAYERSEQ", "MAINLAYER,LAYER1,LAYER2,BGLAYER");
    let picture = notebook.picture(1).unwrap();
    assert_eq!((picture[17 * width + 17], picture[22 * width + 22], picture[505 * width + 505]), (0, 254, 0));
    assert!(notebook.picture(2).is_none());
    // A bitmap that is not the page's size: no picture.
    notebook.pages[1].layers[1].bitmap = Some(vec![rle::BLACK, 5]);
    assert!(notebook.picture(1).is_none());

    // A page written with the tablet on its side is as wide as an upright one is high.
    let mut turned = notebook.blank();
    set(&mut turned.fields, "ORIENTATION", "1090");
    let mut pixels = vec![rle::CLEAR; 1872 * 1404];
    pixels[10 * 1872 + 1800] = rle::BLACK;
    turned.layers[0].bitmap = Some(rle::encode(&pixels));
    let line = Stroke::ink((1872, 1404), pen::INK, colour::BLACK, 300, &[(1800.0, 10.0, 1000)]);
    turned.set_strokes(&[line]);
    notebook.pages.push(turned);
    assert_eq!((notebook.page_size(2), notebook.page_size(0)), ((1872, 1404), (1404, 1872)));
    assert_eq!(notebook.picture(2).unwrap()[10 * 1872 + 1800], 0);
    let at = notebook.pages[2].strokes().unwrap()[0].pixels((1872, 1404))[0];
    assert!((at.0 - 1800.0).abs() < 0.13 && (at.1 - 10.0).abs() < 0.13, "{at:?}");

    // A Manta's notebook: a larger page, and its own white paper.
    let mut manta = Notebook::new("N5");
    manta.pages.push(manta.blank());
    assert_eq!((manta.size(), get(&manta.pages[0].fields, "PAGESTYLE"), &manta.styles[0].0[..]), ((1920, 2560), Some("style_white_a5x2"), "style_white_a5x2"));
    assert_eq!(manta.picture(0).unwrap(), vec![255; 1920 * 2560]);
    assert_eq!(Notebook::read(&manta.write()).unwrap(), manta);

    // A template of the user's own is a PNG: ink lies on it.
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 1404, 1872);
    encoder.set_color(png::ColorType::Grayscale);
    let mut paper = vec![255u8; 1404 * 1872];
    paper[..1404 * 50].fill(100);
    encoder.write_header().unwrap().write_image_data(&paper).unwrap();
    let mut notebook = made();
    set(&mut notebook.pages[0].fields, "PAGESTYLE", "user_mine");
    notebook.pages[0].layers[1].bitmap = Some(png);
    let picture = notebook.picture(0).unwrap();
    assert_eq!((picture[0], picture[49 * width + 1403], picture[50 * width], picture[105 * width + 200]), (100, 100, 255, 0));
    let read = Notebook::read(&notebook.write()).unwrap();
    assert!(read == notebook && read.picture(0).unwrap() == picture);
}

/// Whatever is in a file, reading it and asking it things ends, and without a panic.
#[test]
fn broken_files() {
    let bytes = made().write();
    let ask = |bytes: &[u8], picture: bool| {
        let Ok(notebook) = Notebook::read(bytes) else { return };
        notebook.write();
        for (index, page) in notebook.pages.iter().enumerate() {
            let _ = (page.strokes(), page.layer_info(), page.recognised(), page.stars(), page.text());
            if picture {
                notebook.picture(index);
            }
        }
        notebook.items.iter().for_each(|item| drop((item.page(), item.rect(), item.target(), item.word())));
    };
    for length in 0..bytes.len() {
        ask(&bytes[..length], length % 211 == 0);
    }
    for at in (0..bytes.len()).step_by(3) {
        for with in [0, 0xff, bytes[at] ^ 1, bytes[at].wrapping_add(1)] {
            let mut broken = bytes.clone();
            broken[at] = with;
            ask(&broken, at % 67 == 0);
        }
    }
    assert!(Notebook::read(b"").is_err() && Notebook::read(b"noteSN_FILE_VER_2026001").is_err() && Notebook::read(&[0; 64]).is_err());
}

fn samples() -> Vec<(String, Vec<u8>)> {
    let folders = std::env::var("SUPERNOTE_FIXTURES").unwrap_or_default();
    let mut found = Vec::new();
    for folder in folders.split(':').filter(|folder| !folder.is_empty()) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "note" || e == "mark") {
                found.push((path.display().to_string(), std::fs::read(&path).unwrap()));
            }
        }
    }
    found.sort();
    found
}

/// Everything a notebook holds, found the way supernote-tool's parser.py finds it (the last
/// four bytes, the footer, and from there by address), with nothing of this crate's reader:
/// each thing with a label and its bytes, addresses taken out of the texts.
fn walk(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    walk_and_measure(bytes).0
}

/// `walk`, and the bytes of the file that nothing it found lies in.
fn walk_and_measure(bytes: &[u8]) -> (Vec<(String, Vec<u8>)>, usize) {
    let number = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let used = std::cell::RefCell::new(vec![(0, 24), (bytes.len() - 8, bytes.len())]);
    let block = |address: usize| {
        (address != 0).then(|| {
            used.borrow_mut().push((address, address + 4 + number(address)));
            &bytes[address + 4..address + 4 + number(address)]
        })
    };
    let pairs = |address: usize| {
        let text = String::from_utf8_lossy(block(address).unwrap_or_default()).into_owned();
        let mut found = Vec::new();
        for piece in text.split('<').skip(1) {
            if let Some((key, value)) = piece.split_once(':').filter(|(key, _)| !key.is_empty() && !key.contains('>')) {
                found.extend(value.split_once('>').map(|(value, _)| (key.to_string(), value.to_string())));
            }
        }
        found
    };
    // The text of a block with the places taken out, which differ once a file is tidied.
    let plain = |pairs: &[(String, String)], places: &[&str]| {
        let text = pairs.iter().map(|(k, v)| if places.contains(&&k[..]) { format!("<{k}>") } else { format!("<{k}:{v}>") });
        text.collect::<String>().into_bytes()
    };
    let at = |pairs: &[(String, String)], key: &str| pairs.iter().find(|(k, _)| k == key).and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    let mut found = vec![("signature".to_string(), bytes[..24].to_vec())];
    let footer = pairs(number(bytes.len() - 4));
    found.push(("header".into(), plain(&pairs(at(&footer, "FILE_FEATURE")), &[])));
    let mut pages: Vec<(usize, usize)> = footer.iter().filter_map(|(k, v)| Some((k.strip_prefix("PAGE")?.parse().ok()?, v.parse().ok()?))).collect();
    pages.sort();
    for (key, value) in &footer {
        let address = value.parse().unwrap_or(0);
        let data = ["TITLEBITMAP", "KEYWORDSITE", "LINKBITMAP"];
        if key.starts_with("TITLE_") || key.starts_with("KEYWORD_") || key.starts_with("LINK") {
            let item = pairs(address);
            found.push((key.clone(), plain(&item, &data)));
            let content = data.iter().find_map(|key| block(at(&item, key)));
            found.push((format!("{key} data"), content.unwrap_or_default().to_vec()));
        } else if key.starts_with("STYLE_") || (key.starts_with("COVER_") && address != 0) {
            found.push((key.split('_').next().unwrap().to_string() + &key[5..], block(address).unwrap_or_default().to_vec()));
        }
    }
    for (index, &(_, address)) in pages.iter().enumerate() {
        let page = pairs(address);
        let layers = ["MAINLAYER", "LAYER1", "LAYER2", "LAYER3", "BGLAYER"];
        let blocks = ["TOTALPATH", "RECOGNTEXT", "RECOGNFILE", "EXTERNALLINKINFO", "IDTABLE", "DATA"];
        found.push((format!("page {index}"), plain(&page, &[&layers[..], &blocks[..]].concat())));
        for name in layers.iter().filter(|name| at(&page, name) != 0) {
            let layer = pairs(at(&page, name));
            found.push((format!("page {index} {name}"), plain(&layer, &["LAYERBITMAP"])));
            found.push((format!("page {index} {name} bitmap"), block(at(&layer, "LAYERBITMAP")).unwrap_or_default().to_vec()));
        }
        for name in blocks {
            found.extend(block(at(&page, name)).map(|content| (format!("page {index} {name}"), content.to_vec())));
        }
    }
    let mut used = used.take();
    used.sort();
    let (mut unused, mut reached) = (0, 0);
    for (start, end) in used {
        unused += start.saturating_sub(reached);
        reached = reached.max(end);
    }
    (found, unused)
}

#[test]
fn there_and_back() {
    let (mut files, mut pages, mut same_bytes, mut tidy_files) = (0, 0, 0, 0);
    let (mut saved, mut other_footer, mut left_behind) = (0, 0, 0);
    for (path, bytes) in samples() {
        let notebook = Notebook::read(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
        let written = notebook.write();
        // (a) The model of the written file is the model of the file.
        let again = Notebook::read(&written).unwrap();
        assert!(again == notebook, "{path}: read, written and read again differs");
        assert!(again.write() == written, "{path}: writing twice differs");
        // (c) What supernote-tool's way of reading finds in the written file is what it
        // finds in the file: the same things with the same bytes, in the same order.
        let (before, after) = (walk(&bytes), walk(&written));
        assert_eq!(before.len(), after.len(), "{path}");
        for ((label, content), (label_after, content_after)) in before.iter().zip(&after) {
            assert!(label == label_after && content == content_after, "{path}: {label} / {label_after} differs");
        }
        // (b) A file the tablet wrote in one piece comes out byte for byte. The exception:
        // files without "tail" before their last four bytes (an older tablet's, and one that
        // another program put together) have the footer's fields, and in one case a page's
        // blocks, in another order. We write today's order and "tail": the same blocks, as
        // (c) has shown above, in a file four bytes longer.
        files += 1;
        pages += notebook.pages.len();
        assert_eq!(walk_and_measure(&written).1, 0, "{path}: bytes in the written file that belong to nothing");
        if walk_and_measure(&bytes).1 == 0 {
            tidy_files += 1;
            if written == bytes {
                same_bytes += 1;
            } else {
                assert!(!bytes[..bytes.len() - 4].ends_with(b"tail"), "{path}: in one piece, yet written differently");
                assert_eq!(written.len(), bytes.len() + 4, "{path}");
                other_footer += 1;
            }
        }
        saved += bytes.len() - written.len().min(bytes.len());
        left_behind += walk_and_measure(&bytes).1;
        assert!(written.len() <= bytes.len() + 64, "{path}: grew from {} to {}", bytes.len(), written.len());
    }
    println!("there_and_back: {files} files, {pages} pages; of {tidy_files} files in one piece {same_bytes} came out byte for byte and {other_footer} (without \"tail\") in today's order; the others are {saved} bytes shorter, having had {left_behind} bytes that belonged to nothing");
    assert_eq!(same_bytes + other_footer, tidy_files);
}

#[test]
fn bitmaps() {
    let (mut layers, mut same, mut pictures, mut templates) = (0, 0, 0, 0);
    let mut codes = [0usize; 256];
    for (path, bytes) in samples() {
        let notebook = Notebook::read(&bytes).unwrap();
        for (index, page) in notebook.pages.iter().enumerate() {
            let (width, height) = notebook.page_size(index);
            let template = get(&page.fields, "PAGESTYLE").unwrap_or_default();
            for layer in &page.layers {
                let Some(bitmap) = layer.bitmap.as_ref().filter(|bitmap| !bitmap.is_empty()) else { continue };
                if layer.name == "BGLAYER" && template.starts_with("user_") {
                    let (wide, high, greys) = snformat::png_greys(bitmap).unwrap_or_else(|| panic!("{path}: template of page {index} is no PNG we read"));
                    assert_eq!((wide, high, greys.len()), (width, height, width * height), "{path}");
                    templates += 1;
                    continue;
                }
                let blank = layer.name == "BGLAYER" && template == "style_white" && bitmap.len() == 0x140e;
                let pixels = rle::decode(bitmap, width * height, blank).unwrap_or_else(|| panic!("{path}: {} of page {index}", layer.name));
                pixels.iter().for_each(|&code| codes[code as usize] += 1);
                // Our encoder gives the tablet's own bytes back.
                layers += 1;
                same += usize::from(rle::encode(&pixels) == *bitmap || blank);
                assert_eq!(rle::decode(&rle::encode(&pixels), pixels.len(), false).as_ref(), Some(&pixels), "{path}");
            }
            assert!(notebook.picture(index).is_some_and(|picture| picture.len() == notebook.size().0 * notebook.size().1), "{path}: picture of page {index}");
            pictures += 1;
        }
        // The small bitmaps of titles and links are as large as their rectangles.
        for item in notebook.items.iter().filter(|item| !item.key.starts_with("KEYWORD_")) {
            let [_, _, width, height] = item.rect().unwrap_or_else(|| panic!("{path}: {} has no rectangle", item.key));
            let bitmap = item.data.as_ref().unwrap();
            // (Tablets of 2022 stored a whole page for a title.)
            let page = notebook.size().0 * notebook.size().1;
            let sizes = [(width * height) as usize, page];
            let pixels = sizes.iter().find_map(|&size| rle::decode(bitmap, size, false)).unwrap_or_else(|| panic!("{path}: bitmap of {} is not {width} x {height}", item.key));
            layers += 1;
            same += usize::from(rle::encode(&pixels) == *bitmap);
        }
    }
    let used = codes.iter().filter(|&&count| count > 0).count();
    println!("bitmaps: {layers} bitmaps decoded, {same} of them encoded back to the same bytes; {pictures} pictures, {templates} PNG templates; {used} different colour bytes");
    assert_eq!(layers, same);
}

#[test]
fn strokes() {
    let (mut blocks, mut read, mut records, mut shown, mut pointless) = (0, 0, 0, 0, 0);
    let (mut off_page, mut points, mut on_ink, mut worst) = (0, 0, 0, 1f32);
    for (path, bytes) in samples() {
        let notebook = Notebook::read(&bytes).unwrap();
        for (index, page) in notebook.pages.iter().enumerate() {
            let Some(block) = page.block("TOTALPATH") else { continue };
            blocks += 1;
            let Some(strokes) = page.strokes() else {
                println!("  not taken apart: page {index} of {}", &path[path.len().saturating_sub(44)..]);
                continue;
            };
            read += 1;
            // Where the strokes say the pen went, the bitmaps of the page have ink: `pixels`
            // has the right place, on every tablet and whichever way the page was held.
            let (width, height) = notebook.page_size(index);
            let mut ink = vec![false; width * height];
            for layer in page.layers.iter().filter(|layer| layer.name != "BGLAYER") {
                let codes = layer.bitmap.as_ref().and_then(|bitmap| rle::decode(bitmap, ink.len(), false)).unwrap_or_default();
                ink.iter_mut().zip(codes).for_each(|(ink, code)| *ink |= code != rle::CLEAR);
            }
            let near = |&(x, y): &(f32, f32)| {
                let around = |at: f32, most: usize| (at as usize).saturating_sub(3)..(at as usize + 4).min(most);
                x >= 0.0 && y >= 0.0 && around(y, height).any(|y| around(x, width).any(|x| ink[y * width + x]))
            };
            let pen: Vec<(f32, f32)> = strokes.iter().filter(|s| s.shown() && s.class == stroke::INK).flat_map(|s| s.pixels(notebook.page_size(index))).collect();
            let there = pen.iter().filter(|point| near(point)).count();
            points += pen.len();
            on_ink += there;
            if pen.len() > 200 {
                worst = worst.min(there as f32 / pen.len() as f32);
            }
            // Taken apart and put together again it is the same block, and so is every record.
            assert!(stroke::encode(&strokes) == block, "{path}: strokes of page {index} written differently");
            let size = notebook.page_size(index);
            for stroke in &strokes {
                assert!(Stroke::decode(&stroke.encode()).as_ref() == Some(stroke), "{path}");
                records += 1;
                shown += usize::from(stroke.shown());
                pointless += usize::from(stroke.shown() && stroke.points.is_empty());
                assert!(stroke.pressures.len() == stroke.points.len() && stroke.tilts.len() == stroke.points.len() && stroke.drawn.len() == stroke.points.len(), "{path}");
                // Ink lies on the page (an eighth of it to spare: pens run over the edge).
                let spare = size.1 as f32 / 8.0;
                let on_page = |&(x, y): &(f32, f32)| x > -spare && y > -spare && x < size.0 as f32 + spare && y < size.1 as f32 + spare;
                off_page += usize::from(stroke.class == stroke::INK && stroke.range[0] > 1000 && !stroke.pixels(size).iter().all(on_page));
            }
        }
    }
    assert!(points == 0 || (on_ink * 1000 >= points * 999 && worst > 0.98), "{on_ink} of {points}, {worst}");
    println!("strokes: {on_ink} of {points} points of the ink that shows lie on ink in the bitmaps; the worst page has {worst:.3} of them there");
    println!("strokes: {read} of {blocks} blocks taken apart and written back byte for byte: {records} records, {shown} shown ({pointless} of them outlines without points), {off_page} with points off the page");
}

/// Every page of the samples takes a new stroke and gives one up with the records that stay
/// still the tablet's own bytes, and a layer that is handed out and back unchanged is the
/// same bitmap.
#[test]
fn changed_in_place() {
    let (mut pages, mut records, mut layers) = (0, 0, 0);
    for (path, bytes) in samples() {
        let notebook = Notebook::read(&bytes).unwrap();
        for (index, page) in notebook.pages.iter().enumerate() {
            let size = notebook.page_size(index);
            let before = page.block("TOTALPATH").map(<[u8]>::to_vec).unwrap_or(vec![0; 4]);
            let mut more = page.clone();
            let new = Stroke::ink(size, pen::INK, colour::BLACK, 300, &[(100.0, 100.0, 2000), (300.0, 100.0, 2000)]);
            assert!(more.change_strokes(&[], vec![new], index as u32 + 1), "{path}: page {index}");
            // The block is the one before, one more in its count, and the new record.
            let after = more.block("TOTALPATH").unwrap();
            assert!(after[4..].starts_with(&before[4..]) && after[..4] == (u32::from_le_bytes(before[..4].try_into().unwrap()) + 1).to_le_bytes(), "{path}: page {index}");
            let all = more.strokes().unwrap();
            assert_eq!(all.last().map(|stroke| stroke.number), all.iter().map(|stroke| stroke.number).max(), "{path}: page {index}");
            // Without its first stroke, the others are what they were.
            if all.len() > 1 && all[0].kind != "fiveStarsSignal" {
                let mut fewer = page.clone();
                assert!(fewer.change_strokes(&[0], Vec::new(), 1), "{path}: page {index}");
                assert!(fewer.strokes().unwrap() == all[1..all.len() - 1], "{path}: page {index}");
            }
            records += all.len() - 1;
            for layer in page.layers.iter().filter(|layer| layer.bitmap.is_some() && !(layer.name == "BGLAYER" && get(&page.fields, "PAGESTYLE").is_some_and(|style| style.starts_with("user_")))) {
                let mut same = page.clone();
                // (The white paper of old notebooks is the one bitmap that is not of this size.)
                if same.repaint(&layer.name, size, |_| {}) {
                    assert!(same == *page, "{path}: page {index} {}", layer.name);
                    layers += 1;
                }
            }
            pages += 1;
        }
    }
    println!("changed_in_place: {pages} pages took a stroke and gave one up, their {records} records staying byte for byte; {layers} layers handed out and back the same");
}

#[test]
fn fields_and_items() {
    let (mut infos, mut keys, mut words, mut recognised, mut stars, mut made_stars, mut plain_words) = (0, 0, 0, 0, 0, 0, 0);
    for (path, bytes) in samples() {
        let notebook = Notebook::read(&bytes).unwrap();
        for (index, page) in notebook.pages.iter().enumerate() {
            // LAYERINFO, read and written, is the text it was (where it is not in base64).
            let (text, info) = (get(&page.fields, "LAYERINFO").unwrap_or_default(), page.layer_info());
            if text.starts_with('[') {
                assert_eq!(LayerInfo::text(&info), text, "{path}");
                infos += 1;
            }
            // Where a tablet left its reading of the page, we can read it.
            recognised += usize::from(page.recognised().is_some_and(|pieces| !pieces.is_empty()));
            assert_eq!(page.block("RECOGNTEXT").is_some(), page.recognised().is_some(), "{path}");
            assert_eq!(page.text().is_empty(), page.recognised().is_none_or(|pieces| pieces.iter().all(|piece| piece.kind != "Text" || piece.text.is_empty())), "{path}");
            stars += page.stars().len();
            // A star is a stroke closed on its first point, and its first five points are
            // the page's FIVESTAR: what `Page::add_star` writes.
            for star in page.strokes().unwrap_or_default().iter().filter(|stroke| stroke.kind == "fiveStarsSignal" && stroke.status == 0) {
                let mut again = snformat::Page::default();
                let corners: Vec<(f32, f32)> = star.pixels(notebook.page_size(index))[..5].to_vec();
                assert!(again.add_star(notebook.page_size(index), corners.try_into().unwrap()));
                let made = &again.strokes().unwrap()[0];
                assert_eq!((made.points.len(), made.points.first(), made.pen, made.thickness, &made.kind), (star.points.len(), made.points.last(), star.pen, star.thickness, &star.kind), "{path}");
                let near = |a: &[u32; 2], b: &[u32; 2]| a[0].abs_diff(b[0]) <= 1 && a[1].abs_diff(b[1]) <= 1;
                assert!(made.points.iter().zip(&star.points).all(|(a, b)| near(a, b)), "{path}");
                assert_eq!(again.stars().len(), 1);
                assert!(page.stars().iter().any(|theirs| theirs.len() == 11 && theirs.iter().zip(&again.stars()[0]).all(|(a, b)| a.abs_diff(*b) <= 1)), "{path}");
                made_stars += 1;
            }
        }
        // The name of an item in the footer follows from its fields the way the constructors say.
        for item in &notebook.items {
            let page = item.page().unwrap_or_else(|| panic!("{path}: {}", item.key));
            // (From the rectangle as first drawn, where a tablet has tightened it since.)
            let first = item.fields.iter().find(|(key, _)| key.ends_with("RECTORI")).unwrap();
            let rect: [u32; 4] = first.1.split(',').map(|side| side.parse().unwrap()).collect::<Vec<_>>().try_into().unwrap();
            assert!(item.rect().is_some(), "{path}");
            let made = match &item.key[..1] {
                "T" => Item::title(page, rect, 1000254, Vec::new()),
                "K" => Item::keyword(page, rect, ""),
                _ => Item::link(page, rect, 0, "", "", "", Vec::new()),
            };
            // (An older tablet named a title by page and y alone.)
            assert!(made.key == item.key || (item.key.len() == 14 && made.key.starts_with(&item.key)), "{path}: {} would be named {}", item.key, made.key);
            let named: Vec<&str> = made.fields.iter().map(|(key, _)| &key[..]).collect();
            let theirs: Vec<&str> = item.fields.iter().map(|(key, _)| &key[..]).collect();
            assert!(named.starts_with(&theirs) || theirs.starts_with(&named) || item.key.starts_with('K'), "{path}: fields of {} are {theirs:?}", item.key);
            keys += 1;
            words += usize::from(item.word().is_some_and(|word| !word.is_empty()));
            // A keyword's length is the bytes of its word, and its field KEYWORD the word.
            if let (Some(length), Some(word)) = (get(&item.fields, "KEYWORDLEN"), item.word()) {
                assert_eq!((length.parse().ok(), get(&item.fields, "KEYWORD")), (item.data.as_ref().map(Vec::len), Some(&word[..])), "{path}");
                plain_words += usize::from(word.is_ascii());
            }
        }
    }
    println!("fields_and_items: {infos} LAYERINFO written back the same, {keys} items named as the constructors name them, {words} keywords with their word ({plain_words} of them plain ASCII), {recognised} pages with recognised text, {stars} stars, {made_stars} of them made again by add_star");
}

/// Our pictures against supernote-typescript's pictures of the same pages, in the folder
/// $SUPERNOTE_PICTURES (that project's tests/output): `NAME.note-N.png` and
/// `NAME.note.N.device.png` are both its drawing of the bitmaps of page N (from 0).
///
/// It paints the two grey inks 128 and 169 where supernote-tool, the tablets' own PDFs and
/// we have 157 and 201; and it leaves out the greys a tablet of today smooths the edges of
/// its ink with, which supernote-tool draws, and we with it. So: the same picture, but for
/// the shade of the grey inks and for pixels that are white paper there and a grey here.
/// (The bytes 0x63, 0x64, 0x67 and 0x68, the grey inks of older tablets, are those inks to it
/// in a newer notebook too; supernote-tool gives them shades of their own there.)
#[test]
fn pictures() {
    let Some(folder) = std::env::var_os("SUPERNOTE_PICTURES") else { return };
    let (mut compared, mut same, mut smoothed) = (0, 0, 0usize);
    for (path, bytes) in samples() {
        let notebook = Notebook::read(&bytes).unwrap();
        let name = path.rsplit('/').next().unwrap();
        for index in 0..notebook.pages.len() {
            for theirs in [format!("{name}.{index}.device.png"), format!("{name}-{index}.png")] {
                let Ok(png) = std::fs::read(std::path::Path::new(&folder).join(&theirs)) else { continue };
                let (width, height, greys) = snformat::png_greys(&png).unwrap();
                let ours = notebook.picture(index).unwrap();
                assert_eq!((width, height), notebook.page_size(index), "{theirs}");
                let same_ink = |ours: u8, theirs: u8| ours.abs_diff(theirs) <= 2 || [(157, 128), (201, 169), (0x30, 128), (0x50, 169), (0x67, 128), (0x68, 169)].contains(&(ours, theirs));
                let off: Vec<(u8, u8)> = ours.iter().zip(&greys).filter(|(a, b)| !same_ink(**a, **b)).map(|(a, b)| (*a, *b)).collect();
                let other = off.iter().filter(|&&(_, theirs)| theirs != 255).count();
                assert_eq!(other, 0, "{theirs}: {other} pixels differ that are not white paper there: {:?}", off.iter().find(|pixel| pixel.1 != 255));
                compared += 1;
                same += usize::from(off.is_empty());
                smoothed += off.len();
            }
        }
    }
    println!("pictures: {compared} compared, {same} the same, the others with {smoothed} pixels in all that are a grey here and white paper there");
}

/// What `Notebook::new` and `Notebook::blank` make is what the tablets of 2026 write into a
/// notebook: the same fields in the same order with the same values, the same white paper.
#[test]
fn a_new_notebook_is_like_theirs() {
    let (mut headers, mut pages, mut papers) = (0, 0, 0);
    let (mut covers, mut orders) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
    let (mut known, mut made) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
    let mut same_headers = std::collections::BTreeMap::<String, (usize, usize)>::new();
    let (mut all_pages, mut same_pages, mut known_page) = (0, 0, std::collections::BTreeSet::new());
    let keys = |fields: &[(String, String)]| fields.iter().map(|(key, _)| key.clone()).filter(|key| key != "FIVESTAR" && key != "LAYERSWITCH").collect::<Vec<_>>();
    for (path, bytes) in samples() {
        let theirs = Notebook::read(&bytes).unwrap();
        if theirs.version != 20260016 || theirs.kind != "note" {
            continue;
        }
        let ours = Notebook::new(get(&theirs.header, "APPLY_EQUIPMENT").unwrap());
        assert_eq!((ours.version, &ours.kind, ours.size()), (theirs.version, &theirs.kind, theirs.size()), "{path}");
        // The header: all of it but what tells notebooks apart and what the user set. The
        // tablets differ among themselves here (some headers are shorter, and two fields
        // have another value in some), so: nothing in ours that none of them has, and ours
        // is the very header of some of them.
        let apart = ["FILE_ID", "FINALOPERATION_PAGE", "FINALOPERATION_LAYER", "FILE_RECOGN_TYPE", "FILE_RECOGN_LANGUAGE"];
        let rest = |fields: &[(String, String)]| fields.iter().filter(|(key, _)| !apart.contains(&&key[..])).cloned().collect::<Vec<_>>();
        known.extend(theirs.header.iter().cloned());
        made.extend(rest(&ours.header));
        let same = rest(&ours.header) == rest(&theirs.header) && keys(&ours.header) == keys(&theirs.header);
        *same_headers.entry(get(&theirs.header, "APPLY_EQUIPMENT").unwrap().to_string()).or_insert((0, 0)) = {
            let (same_so_far, all) = same_headers.get(get(&theirs.header, "APPLY_EQUIPMENT").unwrap()).copied().unwrap_or((0, 0));
            (same_so_far + usize::from(same), all + 1)
        };
        assert_eq!(get(&ours.header, "FILE_ID").unwrap().len(), get(&theirs.header, "FILE_ID").unwrap().len(), "{path}");
        // (Some of them leave "COVER_0:0" out of the footer; the owner's Nomad writes it.)
        let cover = theirs.footer.iter().any(|(key, _)| key == "COVER_0");
        *covers.entry((get(&theirs.header, "APPLY_EQUIPMENT").unwrap().to_string(), cover)).or_insert(0) += 1;
        assert_eq!(ours.footer[usize::from(!cover)..], theirs.footer, "{path}");
        headers += 1;
        let blank = ours.blank();
        for (index, page) in theirs.pages.iter().enumerate() {
            // (Pages differ like headers do: an older page of the same notebook is two
            // fields shorter, and some tablets have them in another order.)
            all_pages += 1;
            known_page.extend(keys(&page.fields));
            if keys(&blank.fields) != keys(&page.fields) {
                continue;
            }
            same_pages += 1;
            assert_eq!(get(&blank.fields, "PAGEID").unwrap().len(), get(&page.fields, "PAGEID").unwrap().len(), "{path}");
            for layer in &page.layers {
                // (LAYERBITMAP and LAYERVECTORGRAPH come either way round, in one file even.)
                let (mut ours, mut theirs) = (keys(&snformat::Layer::fields(&layer.name)), keys(&layer.fields));
                *orders.entry(ours == theirs).or_insert(0) += 1;
                ours.sort();
                theirs.sort();
                assert_eq!(ours, theirs, "{path}: page {index}");
            }
            // A page with the two layers of a new one, upright, on white paper, with nothing
            // recognised: every field but its id is ours.
            let plain = page.layers.len() == 2 && get(&page.fields, "PAGESTYLE") == get(&blank.fields, "PAGESTYLE");
            let differing: Vec<&str> = blank.fields.iter().zip(&page.fields).filter(|(a, b)| a != b).map(|(a, _)| &a.0[..]).collect();
            if plain && differing.iter().all(|key| ["PAGEID", "RECOGNSTATUS", "RECOGNTYPE", "RECOGNFILESTATUS", "RECOGNLANGUAGE", "ORIENTATION"].contains(key)) {
                pages += 1;
                for (ours, theirs) in blank.layers.iter().zip(&page.layers) {
                    let sorted = |fields: &[(String, String)]| std::collections::BTreeMap::from_iter(fields.iter().cloned());
                    assert_eq!((&ours.name, sorted(&ours.fields)), (&theirs.name, sorted(&theirs.fields)), "{path}");
                }
                // Our white paper is their white paper, byte for byte.
                assert!(blank.layers[1].bitmap == page.layers[1].bitmap, "{path}: the white paper of page {index} is not ours");
                papers += 1;
            }
        }
    }
    println!("a_new_notebook_is_like_theirs: headers that are ours field for field, of all, by tablet: {same_headers:?}");
    let invented: Vec<_> = made.difference(&known).collect();
    assert!(known.is_empty() || invented.is_empty(), "header fields no tablet wrote: {invented:?}");
    assert!(same_headers.is_empty() || same_headers.values().any(|&(same, _)| same > 0), "{same_headers:?}");
    let ours = Notebook::new("N6").blank();
    assert!(all_pages == 0 || (same_pages > 0 && keys(&ours.fields).iter().all(|key| known_page.contains(key))));
    println!("a_new_notebook_is_like_theirs: {same_pages} of {all_pages} pages have the fields of a new page of ours, in our order");
    println!("a_new_notebook_is_like_theirs: files by tablet and whether the footer has COVER_0: {covers:?}");
    println!("a_new_notebook_is_like_theirs: layers with their fields in our order or not: {orders:?}");
    println!("a_new_notebook_is_like_theirs: {headers} headers and footers, {pages} plain pages field for field, {papers} white papers byte for byte");
}

/// Nothing in a notebook's file says that the Supernote software has locked it with a password:
/// that software keeps its locks in its own data (see `ui::lock`). Should a version of the
/// format ever say it in the file, it would be in fields this crate does not know, and those
/// go back as they came: in their places, to the letter, and the file byte for byte.
#[test]
fn fields_we_do_not_know_go_back_as_they_came() {
    let mut notebook = made();
    // Made-up names: in the header, the footer, a page and a layer; with an empty value and
    // one with a colon in it.
    notebook.header.insert(3, ("LOCK_VERIFY".into(), "0123456789abcdef0123456789ABCDEF".into()));
    notebook.header.push(("FILE_LOCK".into(), "1".into()));
    notebook.footer.push(("LOCK_STATE".into(), "2".into()));
    notebook.pages[0].fields.insert(1, ("PAGELOCK".into(), String::new()));
    notebook.pages[1].layers[0].fields.push(("LAYERLOCK".into(), "a:b".into()));
    let file = notebook.write();
    let read = Notebook::read(&file).unwrap();
    assert_eq!((&read.header[3], read.header.last().unwrap()), (&notebook.header[3], &("FILE_LOCK".to_string(), "1".to_string())));
    assert_eq!((get(&read.footer, "LOCK_STATE"), &read.pages[0].fields[1], get(&read.pages[1].layers[0].fields, "LAYERLOCK")), (Some("2"), &("PAGELOCK".to_string(), String::new()), Some("a:b")));
    assert!(read == notebook && read.write() == file);
    // Also when the notebook is changed in between, as when what was written here is put into it.
    let mut written = read.clone();
    let mut strokes = written.pages[0].strokes().unwrap();
    strokes.push(Stroke::ink((1404, 1872), pen::INK, colour::BLACK, 300, &[(50.0, 50.0, 2000), (90.0, 80.0, 2000)]));
    written.pages[0].set_strokes(&strokes);
    let again = Notebook::read(&written.write()).unwrap();
    assert!(again.header == notebook.header && again.footer == notebook.footer && again.pages[0].fields == notebook.pages[0].fields && again.pages[1] == notebook.pages[1]);
}
