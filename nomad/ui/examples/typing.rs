// SPDX-License-Identifier: Apache-2.0
//! For trying a real keyboard: one field, and every key it hears on the standard output, with
//! the milliseconds since the last one. Enter empties the field, Esc ends it.
//! Needs a compositor:   cargo run --example typing

use std::time::Instant;
use ui::{kit, Canvas, Field, Key, Rect, WHITE};

struct Typing(Field, Instant, bool);

impl ui::App for Typing {
    fn draw(&mut self, canvas: &mut Canvas) {
        canvas.fill(Rect::new(0, 0, canvas.width(), canvas.height()), WHITE);
        self.0.draw(canvas, Rect::new(kit::MARGIN, 300, canvas.width() - 2 * kit::MARGIN, 112), true);
    }

    fn strip(&mut self, _: &mut Canvas, does: ui::strips::Does) {
        println!("strip {does:?}");
    }

    fn typed(&mut self, canvas: &mut Canvas, key: Key) {
        println!("{key:?} {}", std::mem::replace(&mut self.1, Instant::now()).elapsed().as_millis());
        match key {
            Key::Enter => {
                println!("text {}", self.0.text());
                self.0.clear();
            }
            Key::Escape => self.2 = false,
            key => _ = self.0.key(key),
        }
        self.draw(canvas);
    }

    fn running(&self) -> bool {
        self.2
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    ui::window::run(Typing(Field::new(), Instant::now(), true), "Typing", "typing")
}
