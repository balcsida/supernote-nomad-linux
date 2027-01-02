// SPDX-License-Identifier: Apache-2.0
//! A keyboard on the screen: five rows of large keys in whatever box it is given.
//!
//! Three sets of keys under a row of digits: letters, signs (every sign of a US keyboard, the
//! rarer ones with shift) and accented letters. Shift stays on until it is touched again: on
//! e-ink every change of the keys is a redraw of all of them. The letters lie as the layout
//! chosen in Settings has them ([`LAYOUTS`]). For a field of numbers there are only digits.

use crate::{kit, strips, Align, Canvas, Field, Rect, BLACK, BODY, SMALL, WHITE};
use std::collections::BTreeSet;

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
/// The layouts there are: the name, what xkb and the setting `keyboard_layout` call it, and the
/// letters with the digits over them, 10 to 12 to the longest row. The first holds until another
/// is chosen.
pub const LAYOUTS: [(&str, &str, [&str; 4]); 2] = [
    ("English (US)", "us", [DIGITS, "qwertyuiop", "asdfghjkl", "zxcvbnm"]),
    // As on the real one, but for the "ó", which has no room behind the "ü".
    ("Hungarian", "hu", ["1234567890öü", "qwertzuiopőú", "asdfghjkléáű", "íyxcvbnmó"]),
];
const ACCENTS: [&str; 4] = [DIGITS, "áéíóöőúüűä", "ßàèçñâêîô", "ûëïøåæœ"];
const SIGNS: [&str; 4] = [DIGITS, "!@#$%&*()-", "_+=/:;'\"?", ",<>[]{}"];
/// The first row of signs with shift.
const MORE_SIGNS: &str = "^~`\\|€£§°…";

#[derive(Clone, Debug, Default)]
pub struct Keyboard {
    /// Which of [`LAYOUTS`].
    layout: usize,
    set: Set,
    shift: bool,
    /// Only digits and these signs, as in [`Field::numbers`].
    numbers: Option<&'static str>,
}

/// Which of [`LAYOUTS`] the settings text `settings` says.
fn chosen(settings: &str) -> usize {
    let said = strips::kept(settings, "keyboard_layout");
    LAYOUTS.iter().position(|(_, layout, _)| Some(*layout) == said).unwrap_or(0)
}

/// Every letter and sign that can be typed, in whatever layout.
pub fn letters() -> BTreeSet<char> {
    let sets = [Set::Letters, Set::Signs, Set::Accents].map(|set| [false, true].map(|shift| (set, shift)));
    let keyboards = (0..LAYOUTS.len()).flat_map(|layout| sets.concat().into_iter().map(move |(set, shift)| Keyboard { layout, set, shift, numbers: None }));
    let caps = keyboards.flat_map(|keyboard| keyboard.rows().concat());
    caps.filter_map(|(cap, _)| if let Cap::Char(letter) = cap { Some(letter) } else { None }).collect()
}

impl Keyboard {
    /// A keyboard of the layout that is chosen now.
    pub fn new() -> Self {
        Self { layout: chosen(&strips::settings()), ..Self::default() }
    }

    /// Has the keys that `field` takes; to be called when typing goes to another field.
    pub fn suit(&mut self, field: &Field) {
        self.numbers = field.numbers;
    }

    /// The rows from the top: each key and its width in 120ths of the keyboard's.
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
            (Set::Letters, _) => LAYOUTS[self.layout].2,
            (Set::Accents, _) => ACCENTS,
            (Set::Signs, false) => SIGNS,
            (Set::Signs, true) => [DIGITS, MORE_SIGNS, SIGNS[2], SIGNS[3]],
        };
        // The longest row fills the width; what a shorter one leaves is shared by its two sides.
        let wide = 120 / rows.map(|row| row.chars().count() as i32).into_iter().fold(10, i32::max);
        let beside = |row: &str| (120 - wide * row.chars().count() as i32) / 2;
        let keys = |row: &str| row.chars().map(|letter| (Cap::Char(upper(letter)), wide)).collect::<Vec<_>>();
        let around = |left: (Cap, i32), row: &str, right: (Cap, i32)| [vec![left], keys(row), vec![right]].concat();
        // The keys that lead to another set say where they lead; from there, back to letters.
        let to = |set| Cap::To(if self.set == set { Set::Letters } else { set });
        vec![
            keys(rows[0]),
            keys(rows[1]),
            around((Cap::Gap, beside(rows[2])), rows[2], (Cap::Gap, 0)),
            around((Cap::Shift, beside(rows[3])), rows[3], (Cap::Backspace, beside(rows[3]))),
            vec![(to(Set::Signs), 18), (to(Set::Accents), 18), (Cap::Char(' '), 48), (Cap::Char('.'), 12), (Cap::Enter, 24)],
        ]
    }

    /// Every key with its box inside `rect`; together they cover it but for the gaps.
    fn keys(&self, rect: Rect) -> Vec<(Cap, Rect)> {
        // From `left` to `right` in 120ths of the width, from row `top` to row `bottom` of `count`.
        let place = |(left, right): (i32, i32), (top, bottom): (i32, i32), count: i32| {
            let (x, y) = (rect.x + rect.w * left / 120, rect.y + rect.h * top / count);
            Rect::new(x, y, rect.x + rect.w * right / 120 - x, rect.y + rect.h * bottom / count - y)
        };
        let mut keys = Vec::new();
        if let Some(signs) = self.numbers {
            // As on a telephone, the signs beside the 0; at the right two keys of two rows each.
            let sign = |n| signs.chars().nth(n).map_or(Cap::Gap, Cap::Char);
            let caps = DIGITS.chars().take(9).map(Cap::Char).chain([sign(0), Cap::Char('0'), sign(1)]);
            keys.extend((0..).zip(caps).map(|(n, cap)| (cap, place((n % 3 * 30, n % 3 * 30 + 30), (n / 3, n / 3 + 1), 4))));
            keys.extend([(Cap::Backspace, place((90, 120), (0, 2), 4)), (Cap::Enter, place((90, 120), (2, 4), 4))]);
        } else {
            let rows = self.rows();
            let count = rows.len() as i32;
            for (row, caps) in (0..).zip(rows) {
                let mut units = 0;
                for (cap, width) in caps {
                    keys.push((cap, place((units, units + width), (row, row + 1), count)));
                    units += width;
                }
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
        let hungarian = Keyboard { layout: 1, ..Keyboard::default() };
        let sets = [Set::Letters, Set::Signs, Set::Accents].map(|set| Keyboard { set, ..Keyboard::default() });
        let numbers = ["", ":", "-."].map(|signs| Keyboard { numbers: Some(signs), ..Keyboard::default() });
        for area in [BOX, Rect::new(0, 804, 1872, 600), Rect::new(13, 7, 701, 333)] {
            for keyboard in sets.iter().chain(&numbers).chain([&hungarian]) {
                let keys = keyboard.keys(area);
                // On the Nomad a key is at least 11 mm wide and 10 mm high (a millimetre is 11.8
                // pixels); with twelve in a row, as Hungarian needs, 9.9 mm wide.
                let least = if keyboard.layout == 1 { 117 } else { 130 };
                for (i, (cap, a)) in keys.iter().enumerate() {
                    assert!(a.x >= area.x && a.y >= area.y && a.x + a.w <= area.x + area.w && a.y + a.h <= area.y + area.h, "{cap:?} {a:?}");
                    assert!(area != BOX || (a.w >= least && a.h >= 118), "{cap:?} {a:?}");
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
            for layout in 0..LAYOUTS.len() {
                for (cap, _) in (Keyboard { layout, set, shift, numbers: None }).keys(BOX) {
                    if let Cap::Char(letter) = cap {
                        assert!(text::has(letter), "{letter:?} is not in the font");
                    }
                }
            }
        }
    }

    #[test]
    fn the_letters_lie_as_the_chosen_layout_has_them() {
        assert_eq!(["", "keyboard_layout=us\n", "wifi=on\nkeyboard_layout = hu\n", "keyboard_layout=xx\n"].map(chosen), [0, 0, 1, 0]);
        let mut keyboard = Keyboard { layout: 1, ..Keyboard::default() };
        // Every letter of the language without another set of keys, small and large.
        assert_eq!(typed(&mut keyboard), "1234567890öüqwertzuiopőúasdfghjkléáűíyxcvbnmó .");
        keyboard.touch(BOX, middle(&keyboard, Cap::Shift));
        assert_eq!(typed(&mut keyboard), "1234567890ÖÜQWERTZUIOPŐÚASDFGHJKLÉÁŰÍYXCVBNMÓ .");
        // From the signs the way back leads to the same letters.
        keyboard.touch(BOX, middle(&keyboard, Cap::To(Set::Signs)));
        keyboard.touch(BOX, middle(&keyboard, Cap::To(Set::Letters)));
        assert!(typed(&mut keyboard).contains("qwertz"));
    }

    #[test]
    fn a_field_of_numbers_has_digits_and_its_signs_alone() {
        let mut keyboard = Keyboard::new();
        keyboard.touch(BOX, middle(&keyboard, Cap::Shift));
        for (signs, all) in [("", "1234567890"), (":", "123456789:0"), ("-.", "123456789-0.")] {
            let mut field = Field::numbers(signs);
            keyboard.suit(&field);
            assert_eq!(typed(&mut keyboard), all);
            // What the keyboard has is what the field takes.
            assert!(all.chars().all(|letter| field.key(Key::Char(letter))));
            assert_eq!(keyboard.touch(BOX, middle(&keyboard, Cap::Backspace)), Some(Key::Backspace));
            assert_eq!(keyboard.touch(BOX, middle(&keyboard, Cap::Enter)), Some(Key::Enter));
            assert_eq!(keyboard.keys(BOX).len(), all.chars().count() + 2);
        }
        // Back in a field of text the letters are as they were left.
        keyboard.suit(&Field::new());
        assert!(typed(&mut keyboard).contains("QWERTY"));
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
            let folder = std::path::Path::new(&folder);
            std::fs::write(folder.join("keyboard.ppm"), canvas.ppm()).unwrap();
            for (name, layout, numbers) in [("hungarian", 1, None), ("numbers", 0, Some("")), ("date", 0, Some("-."))] {
                Keyboard { layout, numbers, ..Keyboard::default() }.draw(&mut canvas, BOX);
                std::fs::write(folder.join(format!("keyboard-{name}.ppm")), canvas.ppm()).unwrap();
            }
        }
    }
}
