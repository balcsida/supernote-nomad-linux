// SPDX-License-Identifier: Apache-2.0
//! Pages as files other programs read: PNG pictures and a PDF with a picture on each page.
//! A page comes in as its greys, a byte for each pixel, row after row.

use miniz_oxide::deflate::compress_to_vec_zlib;

/// The check PNG wants after each of its parts: with the processor's own instruction for this
/// very check where it has one (the tablet's does: 0.07 ms for a page where bit by bit takes
/// 3.8 ms), else bit by bit.
fn crc(bytes: &[u8]) -> u32 {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("crc") {
        // SAFETY: The processor has just said that it has the instructions.
        return unsafe { crc_arm(bytes) };
    }
    crc_bit_by_bit(bytes)
}

fn crc_bit_by_bit(bytes: &[u8]) -> u32 {
    let step = |crc: u32, byte: &u8| (0..8).fold(crc ^ *byte as u32, |crc, _| (crc >> 1) ^ (0xedb8_8320 * (crc & 1)));
    !bytes.iter().fold(!0, step)
}

/// `crc` eight bytes to an instruction, read low byte first as the check takes them; what is
/// left after the last eight goes byte by byte.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "crc")]
fn crc_arm(bytes: &[u8]) -> u32 {
    use core::arch::aarch64::{__crc32b, __crc32d};
    let (whole, rest) = bytes.as_chunks::<8>();
    let crc = whole.iter().fold(!0, |crc, eight| __crc32d(crc, u64::from_le_bytes(*eight)));
    !rest.iter().fold(crc, |crc, &byte| __crc32b(crc, byte))
}

pub fn png(grey: &[u8], width: usize) -> Vec<u8> {
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut part = |kind: &[u8; 4], data: &[u8]| {
        let body = [&kind[..], data].concat();
        file.extend((data.len() as u32).to_be_bytes());
        file.extend(&body);
        file.extend(crc(&body).to_be_bytes());
    };
    let size = [width as u32, (grey.len() / width) as u32].map(u32::to_be_bytes).concat();
    // Eight bits of grey, and the three ways of packing that have only one choice.
    part(b"IHDR", &[&size[..], &[8, 0, 0, 0, 0]].concat());
    // Each row says first how it is filtered: not.
    let rows: Vec<u8> = grey.chunks(width).flat_map(|row| [&[0], row].concat()).collect();
    // Packed lightly: 13 ms for a page on the tablet where the usual effort takes 92, for a
    // file twice the size. `smaller` is for who minds the size.
    part(b"IDAT", &compress_to_vec_zlib(&rows, 1));
    part(b"IEND", &[]);
    file
}

/// Packs the PNG picture in `file` again as small as oxipng gets it, the same picture to the
/// pixel, and puts that in its place if it is smaller.
pub fn smaller(file: &std::path::Path) -> std::io::Result<()> {
    let packed = oxipng::optimize_from_memory(&std::fs::read(file)?, &oxipng::Options::default()).map_err(std::io::Error::other)?;
    if packed.len() < std::fs::metadata(file)?.len() as usize {
        let part = file.with_extension("png.part");
        std::fs::write(&part, packed)?;
        std::fs::rename(part, file)?;
    }
    Ok(())
}

/// A PDF of `pages`, each a picture `width` pixels wide at 300 to the inch, the Nomad's screen.
// shortcut: pictures, not lines: nothing to select or search in it, and it does not get
// sharper when enlarged. Write the strokes as paths when someone needs that.
pub fn pdf(pages: &[Vec<u8>], width: usize) -> Vec<u8> {
    let mut file = b"%PDF-1.4\n".to_vec();
    let mut places = Vec::new();
    // Object 1 is the list of contents, 2 the list of pages, then three for each page.
    let mut object = |file: &mut Vec<u8>, head: String, stream: Option<&[u8]>| {
        places.push(file.len());
        file.extend(format!("{} 0 obj\n{head}\n", places.len()).bytes());
        if let Some(stream) = stream {
            file.extend(b"stream\n");
            file.extend(stream);
            file.extend(b"\nendstream\n");
        }
        file.extend(b"endobj\n");
    };
    object(&mut file, "<< /Type /Catalog /Pages 2 0 R >>".into(), None);
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + 3 * i)).collect();
    object(&mut file, format!("<< /Type /Pages /Kids [ {kids}] /Count {} >>", pages.len()), None);
    for (i, grey) in pages.iter().enumerate() {
        let (first, height) = (3 + 3 * i, grey.len() / width);
        // In points, 72 to the inch.
        let (w, h) = (width as f32 * 0.24, height as f32 * 0.24);
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.2} {h:.2}] /Resources << /XObject << /P {} 0 R >> >> /Contents {} 0 R >>",
            first + 2,
            first + 1
        );
        object(&mut file, page, None);
        let show = format!("q {w:.2} 0 0 {h:.2} 0 0 cm /P Do Q");
        object(&mut file, format!("<< /Length {} >>", show.len()), Some(show.as_bytes()));
        let packed = compress_to_vec_zlib(grey, 6);
        let picture = format!(
            "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>",
            packed.len()
        );
        object(&mut file, picture, Some(&packed));
    }
    let table = file.len();
    file.extend(format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1).bytes());
    places.iter().for_each(|place| file.extend(format!("{place:010} 00000 n \n").bytes()));
    file.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n", places.len() + 1).bytes());
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use miniz_oxide::inflate::decompress_to_vec_zlib;

    /// A picture with something in every row.
    fn picture() -> Vec<u8> {
        (0..40 * 30).map(|i| if i % 7 == 0 { 0 } else if i % 5 == 0 { 0x99 } else { 255 }).collect()
    }

    #[test]
    fn a_png_reads_back() {
        assert_eq!(crc(b"IEND"), 0xae42_6082);
        let (grey, file) = (picture(), png(&picture(), 40));
        assert_eq!(file[..8], *b"\x89PNG\r\n\x1a\n");
        // The parts, each with its length, name, data and check.
        let (mut at, mut parts) = (8, Vec::new());
        while at < file.len() {
            let length = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            let body = &file[at + 4..at + 8 + length];
            assert_eq!(crc(body).to_be_bytes(), file[at + 8 + length..at + 12 + length]);
            parts.push((&body[..4], &body[4..]));
            at += 12 + length;
        }
        assert_eq!(parts.iter().map(|part| part.0).collect::<Vec<_>>(), [b"IHDR", b"IDAT", b"IEND"]);
        assert_eq!(parts[0].1, [0, 0, 0, 40, 0, 0, 0, 30, 8, 0, 0, 0, 0]);
        let rows = decompress_to_vec_zlib(parts[1].1).unwrap();
        assert_eq!(rows.len(), 41 * 30);
        assert!(rows.chunks(41).zip(grey.chunks(40)).all(|(row, grey)| row[0] == 0 && row[1..] == *grey));
    }

    #[test]
    fn a_picture_made_smaller_is_the_same_picture() {
        // A page as the tablet has it: mostly white, some ink, a few greys.
        let (width, height) = (351, 468);
        let page: Vec<u8> = (0..width * height).map(|i| if i % 97 < 3 { 0 } else if i % 211 == 0 { 0x99 } else { 255 }).collect();
        let file = std::env::temp_dir().join(format!("notes-smaller-{}.png", std::process::id()));
        std::fs::write(&file, png(&page, width)).unwrap();
        let before = std::fs::metadata(&file).unwrap().len();
        smaller(&file).unwrap();
        let packed = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!((packed.len() as u64) < before && !file.with_extension("png.part").exists(), "{} of {before}", packed.len());
        // Read back by another program's reader, whatever depth and palette it was packed with.
        let mut decoder = ::png::Decoder::new(std::io::Cursor::new(&packed));
        decoder.set_transformations(::png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut data).unwrap();
        let greys: Vec<u8> = data[..frame.buffer_size()].chunks_exact(frame.color_type.samples()).map(|pixel| pixel[0]).collect();
        assert!((frame.width as usize, frame.height as usize) == (width, height) && greys == page);
        // What is no picture is left as it is, and said.
        std::fs::write(&file, b"no picture").unwrap();
        assert!(smaller(&file).is_err() && std::fs::read(&file).unwrap() == b"no picture");
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn the_check_is_the_same_whichever_way_it_is_worked_out() {
        // No bytes, one, and every length around the eight bytes of a step, of bytes that are
        // not all alike; from any byte on, so not always where a number of 64 bits may lie.
        // (On the PC both ways are the same code; the tablet's way runs in the tests under qemu.)
        let bytes: Vec<u8> = (0..700u32).map(|i| (i * i >> 3) as u8 ^ 0x5a).collect();
        for length in 0..bytes.len() {
            let part = &bytes[length % 9..][..length.min(691)];
            assert_eq!(crc(part), crc_bit_by_bit(part), "{length}");
        }
        // The check's own test value.
        assert_eq!((crc(b"123456789"), crc_bit_by_bit(b"123456789")), (0xcbf4_3926, 0xcbf4_3926));
    }

    #[test]
    fn a_pdf_has_its_pages_where_it_says() {
        let grey = picture();
        let file = pdf(&[grey.clone(), vec![255; 40 * 30]], 40);
        let text = String::from_utf8_lossy(&file);
        assert!(text.starts_with("%PDF-1.4\n") && text.ends_with("%%EOF\n"));
        assert!(text.contains("/Kids [ 3 0 R 6 0 R ] /Count 2") && text.contains("/MediaBox [0 0 9.60 7.20]"));
        // The table at the end says where each of the eight objects starts.
        let table: usize = text.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(file[table..].starts_with(b"xref\n0 9\n"));
        for (number, line) in String::from_utf8_lossy(&file[table..]).lines().skip(3).take(8).enumerate() {
            let place: usize = line[..10].parse().unwrap();
            assert!(file[place..].starts_with(format!("{} 0 obj\n", number + 1).as_bytes()), "{line}");
        }
        // The first page's picture.
        let head = text.find("5 0 obj").unwrap();
        let length: usize = text[head..].split("/Length ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        let start = head + text[head..].find("stream\n").unwrap() + 7;
        // (`text` has the same places as `file` up to here: all before the picture is ASCII.)
        assert_eq!(decompress_to_vec_zlib(&file[start..start + length]).unwrap(), grey);
        assert!(file[start + length..].starts_with(b"\nendstream\nendobj\n"));
    }
}
