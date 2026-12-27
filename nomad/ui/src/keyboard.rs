// SPDX-License-Identifier: Apache-2.0
//! A keyboard on the screen: five rows of large keys in whatever box it is given.
//!
//! Three sets of keys under a row of digits: letters, signs (every sign of a US keyboard, the
//! rarer ones with shift) and accented letters. Shift stays on until it is touched again: on
//! e-ink every change of the keys is a redraw of all of them.

use crate::{kit, Align, Canvas, Rect, BLACK, BODY, SMALL, WHITE};

/// What a touch on the keyboard means, or a key of a real one ([`crate::typed`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Enter,
    /// Shift or another set of keys: nothing was typed, but the keyboard has to be drawn again.
    /// Only the keyboard on the screen has it; the rest only a real one.
    Layout,
    Delete,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Set {
    #[default]
    Letters,
    Signs,
    Accents,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cap {
    Char(char),
    Shift,
    Backspace,
    Enter,
    To(Set),
    Gap,
}

const DIGITS: &str = "1234567890";
const LETTERS: [&str; 3] = ["qwertyuiop", "asdfghjkl", "zxcvbnm"];
const ACCENTS: [&str; 3] = ["áéíóöőúüűä", "ßàèçñâêîô", "ûëïøåæœ"];
const SIGNS: [&str; 3] = ["!@#$%&*()-", "_+=/:;'\"?", ",<>[]{}"];
/// The first row of signs with shift.
const MORE_SIGNS: &str = "^~`\\|€£§°…";

#[derive(Clone, Debug, Default)]
pub struct Keyboard {
    set: Set,
    shift: bool,
}

impl Keyboard {
    pub fn new() -> Self {
        Self::default()
    }

    /// The rows from the top: each key and its width in twentieths of the keyboard's.
    fn rows(&self) -> Vec<Vec<(Cap, i32)>> {
        let upper = |letter: char| {
            let mut upper = letter.to_uppercase();
            // "ß" has no capital of one letter.
            match (upper.next(), upper.next()) {
                (Some(one), None) if self.shift => one,
                _ => letter,
            }
        };
        let rows = match (self.set, self.shift) {
            (Set::Letters, _) => LETTERS,
            (Set::Accents, _) => ACCENTS,
            (Set::Signs, false) => SIGNS,
            (Set::Signs, true) => [MORE_SIGNS, SIGNS[1], SIGNS[2]],
        };
        let keys = |row: &str| row.chars().map(|letter| (Cap::Char(upper(letter)), 2)).collect::<Vec<_>>();
        let around = |left: (Cap, i32), row: &str, right: (Cap, i32)| [vec![left], keys(row), vec![right]].concat();
        // The keys that lead to another set say where they lead; from there, back to letters.
        let to = |set| Cap::To(if self.set == set { Set::Letters } else { set });
        vec![
            keys(DIGITS),
            keys(rows[0]),
            around((Cap::Gap, (20 - 2 * rows[1].chars().count() as i32) / 2), rows[1], (Cap::Gap, 0)),
            around((Cap::Shift, 3), rows[2], (Cap::Backspace, 3)),
            vec![(to(Set::Signs), 3), (to(Set::Accents), 3), (Cap::Char(' '), 8), (Cap::Char('.'), 2), (Cap::Enter, 4)],
        ]
    }

    /// Every key with its box inside `rect`; together they cover it but for the gaps.
    fn keys(&self, rect: Rect) -> Vec<(Cap, Rect)> {
        let rows = self.rows();
        let count = rows.len() as i32;
        let mut keys = Vec::new();
        for (row, caps) in rows.into_iter().enumerate() {
            let (top, bottom) = (rect.y + rect.h * row as i32 / count, rect.y + rect.h * (row as i32 + 1) / count);
            let mut units = 0;
            for (cap, width) in caps {
                let (left, right) = (rect.x + rect.w * units / 20, rect.x + rect.w * (units + width) / 20);
                keys.push((cap, Rect::new(left, top, right - left, bottom - top)));
                units += width;
            }
        }
        keys.retain(|(cap, _)| *cap != Cap::Gap);
        keys
    }

    pub fn draw(&self, canvas: &mut Canvas, rect: Rect) {
        canvas.fill(rect, WHITE);
        for (cap, place) in self.keys(rect) {
            let key = place.inset(5);
            // Shift, while it is on, is white on black.
            let on = cap == Cap::Shift && self.shift;
            let (ground, ink) = if on { (BLACK, WHITE) } else { (WHITE, BLACK) };
            canvas.round(key, kit::RADIUS, ground);
            canvas.ring(key, kit::RADIUS, kit::RULE + 1, BLACK);
            let (icon, word) = match cap {
                Cap::Char(' ') | Cap::Gap => continue,
                Cap::Char(letter) => ("", letter.to_string()),
                Cap::Shift => ("arrow-fat-up", String::new()),
                Cap::Backspace => ("backspace", String::new()),
                Cap::Enter => ("arrow-elbow-down-left", String::new()),
                Cap::To(Set::Letters) => ("", "abc".to_string()),
                Cap::To(Set::Signs) => ("", "#+=".to_string()),
                Cap::To(Set::Accents) => ("", "áű".to_string()),
            };
            if icon.is_empty() {
                canvas.label(key.inset(6), &word, if word.chars().count() > 1 { SMALL } else { BODY }, ink, Align::Centre);
            } else {
                canvas.icon(key, icon, kit::ICON, ink);
            }
        }
    }

    /// What a finger that came down at `at` typed, if it hit a key of the keyboard in `rect`.
    pub fn touch(&mut self, rect: Rect, at: (i32, i32)) -> Option<Key> {
        let (cap, _) = self.keys(rect).into_iter().find(|(_, place)| place.contains(at))?;
        Some(match cap {
            Cap::Char(letter) => Key::Char(letter),
            Cap::Backspace => Key::Backspace,
            Cap::Enter => Key::Enter,
            Cap::Shift => {
                self.shift = !self.shift;
                Key::Layout
            }
            Cap::To(set) => {
                (self.set, self.shift) = (set, false);
                Key::Layout
            }
            Cap::Gap => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{text, Image};

    const BOX: Rect = Rect::new(0, 1272, 1404, 600);

    /// The middle of the key with this cap.
    fn middle(keyboard: &Keyboard, cap: Cap) -> (i32, i32) {
        let (_, place) = keyboard.keys(BOX).into_iter().find(|(c, _)| *c == cap).unwrap_or_else(|| panic!("no key {cap:?}"));
        (place.x + place.w / 2, place.y + place.h / 2)
    }

    /// Every letter that can be typed from where the keyboard stands, by touching each key.
    fn typed(keyboard: &mut Keyboard) -> String {
        let caps: Vec<Cap> = keyboard.keys(BOX).into_iter().map(|(cap, _)| cap).filter(|cap| matches!(cap, Cap::Char(_))).collect();
        caps.into_iter().filter_map(|cap| match keyboard.touch(BOX, middle(keyboard, cap)) {
            Some(Key::Char(letter)) => Some(letter),
            _ => None,
        }).collect()
    }

    #[test]
    fn every_sign_of_a_password_can_be_typed() {
        let mut keyboard = Keyboard::new();
        let mut all = typed(&mut keyboard);
        assert!(all.starts_with("1234567890qwertyuiopasdfghjklzxcvbnm ."), "{all}");
        for step in [Cap::Shift, Cap::To(Set::Signs), Cap::Shift, Cap::To(Set::Accents), Cap::Shift] {
            assert_eq!(keyboard.touch(BOX, middle(&keyboard, step)), Some(Key::Layout));
            all += &typed(&mut keyboard);
        }
        for letter in (' '..='~').chain("áéíóöőúüűÁÉÍÓÖŐÚÜŰ€ß".chars()) {
            assert!(all.contains(letter), "{letter:?} cannot be typed");
        }
        // Another set starts without shift, and its key leads back to the letters.
        assert_eq!(keyboard.touch(BOX, middle(&keyboard, Cap::To(Set::Letters))), Some(Key::Layout));
        assert_eq!(keyboard.touch(BOX, middle(&keyboard, Cap::Char('q'))), Some(Key::Char('q')));
        assert_eq!(keyboard.touch(BOX, middle(&keyboard, Cap::Backspace)), Some(Key::Backspace));
        assert_eq!(keyboard.touch(BOX, middle(&keyboard, Cap::Enter)), Some(Key::Enter));
    }

    #[test]
    fn keys_are_large_apart_and_inside() {
        for area in [BOX, Rect::new(0, 804, 1872, 600), Rect::new(13, 7, 701, 333)] {
            for set in [Set::Letters, Set::Signs, Set::Accents] {
                let keys = Keyboard { set, shift: false }.keys(area);
                for (i, (cap, a)) in keys.iter().enumerate() {
                    assert!(a.x >= area.x && a.y >= area.y && a.x + a.w <= area.x + area.w && a.y + a.h <= area.y + area.h, "{cap:?} {a:?}");
                    // On the Nomad a key is at least 11 mm wide and 10 mm high (a millimetre is 11.8 pixels).
                    assert!(area != BOX || (a.w >= 130 && a.h >= 118), "{cap:?} {a:?}");
                    for (_, b) in &keys[i + 1..] {
                        let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
                        assert!(apart, "{cap:?} {a:?} {b:?}");
                    }
                }
            }
        }
        // Outside the keyboard, and beside the shorter row, nothing is typed.
        let mut keyboard = Keyboard::new();
        assert_eq!((keyboard.touch(BOX, (700, 1271)), keyboard.touch(BOX, (3, 1272 + 300))), (None, None));
    }

    #[test]
    fn every_key_has_a_letter_in_the_font() {
        for (set, shift) in [(Set::Letters, false), (Set::Letters, true), (Set::Signs, false), (Set::Signs, true), (Set::Accents, false), (Set::Accents, true)] {
            for (cap, _) in (Keyboard { set, shift }).keys(BOX) {
                if let Cap::Char(letter) = cap {
                    assert!(text::has(letter), "{letter:?} is not in the font");
                }
            }
        }
    }

    #[test]
    fn it_draws_itself_inside_its_box_only() {
        let mut image = Image::new(1404, 1872);
        let mut canvas = image.canvas();
        let mut keyboard = Keyboard::new();
        keyboard.draw(&mut canvas, BOX);
        assert_eq!(canvas.damage(), Some(BOX));
        let plain = canvas.pixels().iter().filter(|&&p| p == BLACK).count();
        assert!(plain > 20_000);
        // Shift on: its key turns black, so there is more black than before.
        keyboard.touch(BOX, middle(&keyboard, Cap::Shift));
        keyboard.draw(&mut canvas, BOX);
        assert!(canvas.pixels().iter().filter(|&&p| p == BLACK).count() > plain + 10_000);
        assert!(canvas.pixels().iter().all(|p| [BLACK, 0x0055_5555, 0x00aa_aaaa, WHITE].contains(p)));
        // For a look: UI_SHOTS=/some/folder cargo test, then ffmpeg -i keyboard.ppm keyboard.png
        if let Some(folder) = std::env::var_os("UI_SHOTS") {
            let mut name = crate::Field::new();
            "Árvíztűrő".chars().for_each(|letter| _ = name.key(Key::Char(letter)));
            name.draw(&mut canvas, Rect::new(40, 1100, 1324, 110), true);
            std::fs::write(std::path::Path::new(&folder).join("keyboard.ppm"), canvas.ppm()).unwrap();
        }
    }
}
