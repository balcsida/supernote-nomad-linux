// SPDX-License-Identifier: Apache-2.0
//! One line of text that a keyboard types into, the one on the screen or a real one.

use crate::{kit, Canvas, Key, Rect, BLACK, BODY, WHITE};

/// The room between the frame and the text.
const PAD: i32 = 28;

#[derive(Debug)]
pub struct Field {
    text: String,
    /// Where typing goes: before the letter of this number.
    cursor: usize,
    /// Show a dot for every letter.
    pub secret: bool,
    /// The most letters it takes.
    pub limit: usize,
    /// Only digits are typed into it, and these signs, two at most: a keyboard that is to
    /// [`suit`](crate::Keyboard::suit) it has no other keys.
    pub numbers: Option<&'static str>,
}

impl Default for Field {
    fn default() -> Self {
        Self { text: String::new(), cursor: 0, secret: false, limit: 256, numbers: None }
    }
}

impl Field {
    pub fn new() -> Self {
        Self::default()
    }

    /// A field for a password.
    pub fn secret() -> Self {
        Self { secret: true, ..Self::default() }
    }

    /// A field for a number, or for several with one of `signs` between them.
    pub fn numbers(signs: &'static str) -> Self {
        Self { numbers: Some(signs), ..Self::default() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text; the cursor goes to its end.
    pub fn set(&mut self, text: &str) {
        self.clear();
        self.text = text.chars().take(self.limit).collect();
        self.cursor = self.text.chars().count();
    }

    /// Empties the field and overwrites what was in it, so that a password does not stay in
    /// memory.
    // shortcut: the copies the string made while it grew are not overwritten; type passwords
    // into a field made `with_capacity` if that ever matters.
    pub fn clear(&mut self) {
        let mut old = std::mem::take(&mut self.text).into_bytes();
        old.fill(0);
        // Keeps the compiler from dropping the overwriting as useless.
        std::hint::black_box(&old);
        self.cursor = 0;
    }

    /// Types a key; `true` if the field looks different now. Enter is the caller's business.
    pub fn key(&mut self, key: Key) -> bool {
        let at = |text: &str, letter: usize| text.char_indices().nth(letter).map_or(text.len(), |(byte, _)| byte);
        let letters = self.text.chars().count();
        match key {
            Key::Char(letter) if letters < self.limit && self.numbers.is_none_or(|signs| letter.is_ascii_digit() || signs.contains(letter)) => {
                self.text.insert(at(&self.text, self.cursor), letter);
                self.cursor += 1;
                true
            }
            Key::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.text.remove(at(&self.text, self.cursor));
                true
            }
            Key::Delete if self.cursor < letters => {
                self.text.remove(at(&self.text, self.cursor));
                true
            }
            Key::Left | Key::Right | Key::Home | Key::End => {
                let to = match key {
                    Key::Left => self.cursor.saturating_sub(1),
                    Key::Right => letters.min(self.cursor + 1),
                    Key::Home => 0,
                    _ => letters,
                };
                std::mem::replace(&mut self.cursor, to) != to
            }
            _ => false,
        }
    }

    /// What is drawn for each letter.
    fn letters(&self) -> Vec<char> {
        self.text.chars().map(|letter| if self.secret { '•' } else { letter }).collect()
    }

    /// The first letter `rect` shows: as far back as keeps the cursor in sight.
    fn first(&self, rect: Rect) -> usize {
        let (letters, room) = (self.letters(), rect.w - 2 * PAD);
        let width = |from: usize| BODY.width(&letters[from..self.cursor.min(letters.len())].iter().collect::<String>());
        (0..=self.cursor).find(|&from| width(from) <= room).unwrap_or(self.cursor)
    }

    /// The field in `rect`; the one that typing goes to (`active`) has a heavy frame and the
    /// cursor, a bar that does not blink.
    pub fn draw(&self, canvas: &mut Canvas, rect: Rect, active: bool) {
        let (letters, first) = (self.letters(), self.first(rect));
        canvas.round(rect, kit::RADIUS, WHITE);
        canvas.ring(rect, kit::RADIUS, if active { kit::EDGE } else { kit::RULE }, BLACK);
        let shown: String = letters[first..].iter().collect();
        let (x, y) = (rect.x + PAD, rect.y + (rect.h - BODY.cap()) / 2);
        canvas.text(&BODY.fit(&shown, rect.w - 2 * PAD), x, y, BODY, BLACK);
        if active {
            let before: String = letters[first..self.cursor.min(letters.len())].iter().collect();
            canvas.fill(Rect::new(x + BODY.width(&before) + 1, y - 12, 3, BODY.cap() + 24), BLACK);
        }
    }

    /// A finger came down at `at`: if that is in the field drawn in `rect`, the cursor goes to
    /// the nearest gap between letters, and `true` comes back.
    pub fn touch(&mut self, rect: Rect, at: (i32, i32)) -> bool {
        if !rect.contains(at) {
            return false;
        }
        let (letters, first) = (self.letters(), self.first(rect));
        let far = |upto: usize| (rect.x + PAD + BODY.width(&letters[first..upto].iter().collect::<String>()) - at.0).abs();
        self.cursor = (first..=letters.len()).min_by_key(|&gap| far(gap)).unwrap_or(first);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Image;

    const BOX: Rect = Rect::new(40, 100, 320 + 2 * PAD, 110);

    /// Where the gap before letter `gap` of `text` is drawn in a field that shows it from its start.
    fn gap(text: &str, gap: usize) -> i32 {
        BOX.x + PAD + BODY.width(&text.chars().take(gap).collect::<String>())
    }

    fn type_in(field: &mut Field, text: &str) {
        text.chars().for_each(|letter| assert!(field.key(Key::Char(letter))));
    }

    #[test]
    fn typing_and_deleting_at_the_cursor() {
        let mut field = Field::new();
        assert!(!field.key(Key::Backspace) && !field.key(Key::Enter) && !field.key(Key::Layout));
        type_in(&mut field, "tűzőgép");
        assert!(field.key(Key::Backspace));
        assert_eq!(field.text(), "tűzőgé");
        // A touch between the second and third letter, then typing and deleting there.
        assert!(field.touch(BOX, (gap("tűzőgé", 2) + 3, BOX.y + 5)));
        type_in(&mut field, "X");
        assert_eq!(field.text(), "tűXzőgé");
        assert!(field.key(Key::Backspace) && field.key(Key::Backspace));
        assert_eq!(field.text(), "tzőgé");
        // A touch far to the right is the end; one outside the field is not for it.
        assert!(field.touch(BOX, (BOX.x + BOX.w - 1, BOX.y + 5)) && !field.touch(BOX, (BOX.x, BOX.y - 1)));
        type_in(&mut field, "!");
        assert_eq!(field.text(), "tzőgé!");
        field.set("new");
        type_in(&mut field, "er");
        assert_eq!(field.text(), "newer");
    }

    #[test]
    fn the_keys_of_a_real_keyboard_move_the_cursor() {
        let mut field = Field::new();
        assert!(![Key::Left, Key::Right, Key::Home, Key::End, Key::Delete, Key::Up, Key::Tab].into_iter().any(|key| field.key(key)));
        type_in(&mut field, "tűzőgép");
        assert!(!field.key(Key::Right) && field.key(Key::Left) && field.key(Key::Delete) && !field.key(Key::Delete));
        assert!(field.key(Key::Home) && field.key(Key::Right) && field.key(Key::Delete));
        type_in(&mut field, "í");
        assert!(field.key(Key::End));
        type_in(&mut field, "!");
        assert_eq!(field.text(), "tízőgé!");
    }

    #[test]
    fn it_takes_no_more_than_its_limit() {
        let mut field = Field { limit: 3, ..Field::new() };
        type_in(&mut field, "abc");
        assert!(!field.key(Key::Char('d')));
        field.set("abcdef");
        assert_eq!(field.text(), "abc");
    }

    #[test]
    fn a_field_of_numbers_takes_no_letters() {
        let mut field = Field::numbers("-.");
        type_in(&mut field, "2026-12.5");
        assert!(![' ', 'x', '/', ':', '٣'].into_iter().any(|letter| field.key(Key::Char(letter))));
        assert!(field.key(Key::Backspace) && field.key(Key::Left) && !Field::numbers("").key(Key::Char('-')));
        assert_eq!(field.text(), "2026-12.");
    }

    #[test]
    fn a_long_text_keeps_its_cursor_in_sight() {
        let mut field = Field::new();
        type_in(&mut field, "0123456789abcdef");
        // Not all of it fits: the end is shown, with the cursor behind it.
        let first = field.first(BOX);
        assert!(first > 0 && BODY.width(&"0123456789abcdef"[first..]) <= 320 && BODY.width(&"0123456789abcdef"[first - 1..]) > 320, "{first}");
        let mut image = Image::new(500, 300);
        let mut canvas = image.canvas();
        field.draw(&mut canvas, BOX, true);
        assert_eq!(canvas.damage(), Some(BOX));
        // A touch on the first letter shown puts the cursor before it.
        assert!(field.touch(BOX, (BOX.x + PAD + 2, BOX.y + 5)));
        field.key(Key::Char('_'));
        assert_eq!(field.text(), format!("{}_{}", &"0123456789abcdef"[..first], &"0123456789abcdef"[first..]));
    }

    #[test]
    fn a_secret_is_drawn_as_dots_and_wiped() {
        let draw = |field: &Field| {
            let mut image = Image::new(500, 300);
            field.draw(&mut image.canvas(), BOX, true);
            image.pixels().to_vec()
        };
        let (mut secret, mut other, mut plain) = (Field::secret(), Field::secret(), Field::new());
        type_in(&mut secret, "hunter2");
        type_in(&mut other, "abcdefg");
        type_in(&mut plain, "hunter2");
        // The picture tells how long the secret is and nothing else.
        assert!(draw(&secret) == draw(&other) && draw(&secret) != draw(&plain));
        secret.clear();
        assert_eq!((secret.text(), secret.secret), ("", true));
        assert!(draw(&secret) == draw(&Field::secret()));
    }
}
