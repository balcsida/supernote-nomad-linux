// SPDX-License-Identifier: Apache-2.0
//! The parts of `ui::kit` on the real panel, to judge type, lines and what a change of the
//! whole screen leaves behind:   kit
//! A touch shows the other of its two screens; a touch on the bar's left corner ends it.

use ui::kit::{self, Look, Row, Tail, BAR, MARGIN, ROW};
use ui::{App, Canvas, Field, Key, Keyboard, Rect, BODY, WHITE};

struct Show {
    second: bool,
    open: bool,
}

impl App for Show {
    fn draw(&mut self, canvas: &mut Canvas) {
        let (width, height) = (canvas.width(), canvas.height());
        canvas.fill(Rect::new(0, 0, width, height), WHITE);
        if self.second {
            kit::bar(canvas, "Notebooks", "x", &["plus", "magnifying-glass", "gear"]);
            kit::empty(canvas, Rect::new(0, BAR, width, 700), "notebook", "No notebooks yet");
            kit::ask(canvas, "Delete this notebook?", "“Meeting notes” and its 14 pages will be removed from this tablet.", &["Cancel", "Delete"]);
            return;
        }
        kit::bar(canvas, "Wi-Fi", "x", &["arrows-clockwise", "!list"]);
        let rows = [
            Row { label: "Wi-Fi", tail: Tail::Switch(true), ..Row::default() },
            Row { icon: "wifi-high", label: "Home", value: "Connected", tail: Tail::Go, ..Row::default() },
            Row { icon: "wifi-medium", label: "Árvíztűrő tükörfúrógép", value: "Saved", tail: Tail::Go, ..Row::default() },
            Row { icon: "wifi-low", label: "Chosen", chosen: true, tail: Tail::Tick(true), ..Row::default() },
            Row { icon: "wifi-slash", label: "Out of reach", off: true, tail: Tail::Switch(false), ..Row::default() },
        ];
        let mut y = BAR;
        for row in &rows {
            kit::row(canvas, Rect::new(0, y, width, ROW), row);
            y += ROW;
        }
        y = kit::heading(canvas, y, "Other networks");
        kit::row(canvas, Rect::new(0, y, width, ROW), &Row { label: "Join a hidden network", tail: Tail::Go, ..Row::default() });
        y = kit::note(canvas, y + ROW, "Networks with a company login cannot be joined yet.");
        kit::choice(canvas, Rect::new(MARGIN, y + 40, width - 2 * MARGIN, 104), &["Fine", "Ink", "Marker", "Nib"], 1, BODY);
        kit::button(canvas, Rect::new(MARGIN, y + 180, 380, 112), "Forget", Look::Plain);
        kit::button(canvas, Rect::new(MARGIN + 410, y + 180, 380, 112), "Join", Look::Main);
        let (keyboard, mut field) = (Keyboard::new(), Field::new());
        "Hello".chars().for_each(|letter| {
            field.key(Key::Char(letter));
        });
        field.draw(canvas, Rect::new(MARGIN, height - 620 - 150, 800, 112), true);
        keyboard.draw(canvas, Rect::new(0, height - 620, width, 620));
    }

    fn touch(&mut self, canvas: &mut Canvas, at: (i32, i32)) {
        self.open = !Rect::new(0, 0, BAR, BAR).contains(at);
        self.second = !self.second;
        self.draw(canvas);
    }

    fn running(&self) -> bool {
        self.open
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    ui::window::run(Show { second: false, open: true }, "Kit", "nomad.kit")
}
