// SPDX-License-Identifier: Apache-2.0
//! Pictures of what was marked on a page: from the plain picture that a program hands over to
//! a small PNG in the panel's four greys, and back onto the screen.

use ui::{Canvas, Rect};

pub struct Grey {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

/// The longest side that is taken.
const MOST: usize = 4096;

/// Packs a plain picture (a binary PGM or PPM, as `P5` or `P6`) as a PNG: two bits a pixel.
pub fn packed(plain: &[u8]) -> Result<Vec<u8>, String> {
    split(plain).and_then(|(png, rest)| if rest.is_empty() { Ok(png) } else { Err("a damaged picture".into()) })
}

/// The same, and what comes after the picture.
pub fn split(plain: &[u8]) -> Result<(Vec<u8>, &[u8]), String> {
    // The head: the kind, width, height, 255, each followed by one white.
    let mut head = plain.splitn(5, |byte| byte.is_ascii_whitespace());
    let number = |head: &mut dyn Iterator<Item = &[u8]>| head.next().and_then(|word| std::str::from_utf8(word).ok()?.parse::<usize>().ok()).unwrap_or(0);
    let each = match head.next() {
        Some(b"P5") => 1,
        Some(b"P6") => 3,
        _ => return Err("not a picture".into()),
    };
    let (w, h, most) = (number(&mut head), number(&mut head), number(&mut head));
    let data = head.next().unwrap_or_default();
    if !(1..=MOST).contains(&w) || !(1..=MOST).contains(&h) || most != 255 || data.len() < w * h * each {
        return Err("a damaged picture".into());
    }
    let (data, rest) = data.split_at(w * h * each);
    let four = |pixel: &[u8]| ((pixel[pixel.len() / 2] as u16 + 42) / 85) as u8;
    let rows: Vec<u8> = data.chunks_exact(w * each).flat_map(|row| row.chunks(4 * each).map(|some| some.chunks_exact(each).enumerate().fold(0, |byte, (n, pixel)| byte | four(pixel) << (6 - 2 * n))).collect::<Vec<u8>>()).collect();
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, w as u32, h as u32);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Two);
    encoder.write_header().and_then(|mut to| to.write_image_data(&rows)).map_err(|problem| problem.to_string())?;
    Ok((file, rest))
}

/// The greys of a PNG; nothing if it is damaged or was made larger than ours are.
pub fn unpacked(file: &[u8]) -> Option<Grey> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width as usize, reader.info().height as usize);
    if w > MOST || h > MOST {
        return None;
    }
    let mut data = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut data).ok()?;
    let each = frame.color_type.samples();
    // Of a picture in colours, which none of ours is, the green says how light it is.
    let data = data[..frame.buffer_size()].chunks_exact(each).map(|pixel| pixel[if each > 2 { 1 } else { 0 }]).collect();
    Some(Grey { w, h, data })
}

/// How large a PNG is, from its head alone.
pub fn size(file: &[u8]) -> Option<(usize, usize)> {
    let number = |at: usize| Some(u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize);
    Some((number(16)?, number(20)?)).filter(|&(w, h)| (1..=MOST).contains(&w) && (1..=MOST).contains(&h))
}

/// The size at which a picture fits into `room` whole; never larger than it is.
pub fn fit(size: (usize, usize), room: (i32, i32)) -> (i32, i32) {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let by = (room.0 as f32 / w).min(room.1 as f32 / h).min(1.0);
    (((w * by) as i32).max(1), ((h * by) as i32).max(1))
}

impl Grey {
    /// Draws it into the top left of `rect`, made smaller if it has to be, in the four greys.
    pub fn draw(&self, canvas: &mut Canvas, rect: Rect) {
        let (wide, high) = fit((self.w, self.h), (rect.w, rect.h));
        for y in 0..high {
            let (top, bottom) = (y as usize * self.h / high as usize, ((y as usize + 1) * self.h / high as usize).max(y as usize * self.h / high as usize + 1));
            for x in 0..wide {
                let (left, right) = (x as usize * self.w / wide as usize, ((x as usize + 1) * self.w / wide as usize).max(x as usize * self.w / wide as usize + 1));
                let sum: usize = (top..bottom).map(|row| self.data[row * self.w + left..row * self.w + right].iter().map(|&grey| grey as usize).sum::<usize>()).sum();
                // Thin lines that were made thinner are kept dark.
                let mean = sum / ((right - left) * (bottom - top));
                let four = [0, 0x55, 0xaa, 0xff][if mean > 235 { 3 } else { mean * 3 / 236 }];
                if four != 0xff {
                    canvas.dot(rect.x + x, rect.y + y, four * 0x01_0101);
                }
            }
        }
    }
}
