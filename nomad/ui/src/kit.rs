// SPDX-License-Identifier: Apache-2.0
//! The parts every program's screens are made of, so that they look and answer alike: the bar
//! at the top, rows of a list, headings, buttons, switches, panels.
//!
//! The look is that of a printed form: black on white, a heavy rule over a heading, hairlines
//! between rows, values at the right. For e-ink it has no grey areas, no shadows and nothing
//! that moves; what is chosen is white on black, which the panel shows at once; touch targets
//! are a centimetre high. Each part is drawn into the box it is given and says, where it has
//! several, which boxes answer to a finger.

use crate::{Align, Canvas, Rect, Type, BLACK, BODY, HEAD, SMALL, STRONG, TITLE, WHITE};

/// White at the sides of a page.
pub const MARGIN: i32 = 64;
/// The height of the bar at the top, and of one row of a list.
pub const BAR: i32 = 132;
pub const ROW: i32 = 128;
/// The height a heading takes.
pub const HEADING: i32 = 112;
/// Hairlines, and the lines of frames and heavy rules.
pub const RULE: i32 = 2;
pub const EDGE: i32 = 5;
/// How round corners are.
pub const RADIUS: i32 = 14;
/// The size of icons in bars and rows.
pub const ICON: i32 = 56;
/// What cannot be used now is drawn in this: every second pixel black, which looks grey and needs
/// no grey from the panel. No colour of a pixel's (those are 0x00RRGGBB), so that the greys of
/// pictures are not taken for it.
pub const PALE: u32 = 0x0100_0000;

/// Where a finger works the bar.
pub struct Bar {
    pub left: Rect,
    /// One for each icon at the right, in the order given.
    pub right: Vec<Rect>,
}

/// The bar at the top: an icon to go back with (`left`, "" for none), the screen's title, and
/// icons for what can be done here (Phosphor names; one that starts with `!` is drawn chosen).
pub fn bar(canvas: &mut Canvas, title: &str, left: &str, right: &[&str]) -> Bar {
    let width = canvas.width();
    canvas.fill(Rect::new(0, 0, width, BAR), WHITE);
    canvas.fill(Rect::new(0, BAR - RULE, width, RULE), BLACK);
    let cell = |at: i32| Rect::new(at, 0, BAR, BAR - RULE);
    let places = Bar { left: cell(0), right: (0..right.len() as i32).map(|n| cell(width - MARGIN / 2 - (right.len() as i32 - n) * BAR)).collect() };
    let mut x = MARGIN;
    if !left.is_empty() {
        canvas.icon(places.left, left, ICON, BLACK);
        x = BAR;
    }
    for (name, place) in right.iter().zip(&places.right) {
        match name.strip_prefix('!') {
            Some(name) => {
                canvas.round(place.inset(14), RADIUS, BLACK);
                canvas.icon(*place, name, ICON, WHITE);
            }
            None => canvas.icon(*place, name, ICON, BLACK),
        }
    }
    let room = places.right.first().map_or(width - MARGIN, |first| first.x) - x;
    canvas.label(Rect::new(x, 0, room, BAR - RULE), title, TITLE, BLACK, Align::Left);
    places
}

/// What stands at the right end of a row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tail<'a> {
    #[default]
    None,
    /// It leads to another screen.
    Go,
    /// A switch, on or off.
    Switch(bool),
    /// One of several to choose from: ticked or not.
    Tick(bool),
    Icon(&'a str),
}

/// One row of a list.
#[derive(Clone, Copy, Debug, Default)]
pub struct Row<'a> {
    /// An icon before the label, "" for none.
    pub icon: &'a str,
    pub label: &'a str,
    /// What it is set to now; at the right.
    pub value: &'a str,
    pub tail: Tail<'a>,
    /// White on black.
    pub chosen: bool,
    /// It cannot be used now.
    pub off: bool,
}

/// Draws `row` in `rect` (the full width of the page, `ROW` high), with the hairline under it.
pub fn row(canvas: &mut Canvas, rect: Rect, row: &Row) {
    let (ground, ink) = match (row.chosen, row.off) {
        (true, _) => (BLACK, WHITE),
        (_, true) => (WHITE, PALE),
        _ => (WHITE, BLACK),
    };
    canvas.fill(rect, ground);
    if !row.chosen {
        canvas.fill(Rect::new(rect.x + MARGIN, rect.y + rect.h - RULE, rect.w - 2 * MARGIN, RULE), BLACK);
    }
    let (mut left, mut right) = (rect.x + MARGIN, rect.x + rect.w - MARGIN);
    if !row.icon.is_empty() {
        canvas.icon(Rect::new(left, rect.y, ICON, rect.h), row.icon, ICON, ink);
        left += ICON + 32;
    }
    match row.tail {
        Tail::None => {}
        Tail::Go => {
            canvas.icon(Rect::new(right - 36, rect.y, 36, rect.h), "caret-right", 40, ink);
            right -= 36 + 20;
        }
        Tail::Switch(on) => {
            switch(canvas, Rect::new(right - 108, rect.y + (rect.h - 60) / 2, 108, 60), on, ink, ground);
            right -= 108 + 28;
        }
        Tail::Tick(on) => {
            if on {
                canvas.icon(Rect::new(right - ICON, rect.y, ICON, rect.h), "check", ICON, ink);
            }
            right -= ICON + 24;
        }
        Tail::Icon(name) => {
            canvas.icon(Rect::new(right - ICON, rect.y, ICON, rect.h), name, ICON, ink);
            right -= ICON + 24;
        }
    }
    // The value keeps its room; the label is cut if both do not fit.
    let value = SMALL.fit(row.value, (right - left) * 3 / 5);
    canvas.label(Rect::new(left, rect.y, right - left, rect.h), &value, SMALL, ink, Align::Right);
    let room = right - left - if value.is_empty() { 0 } else { SMALL.width(&value) + 32 };
    canvas.label(Rect::new(left, rect.y, room, rect.h), row.label, BODY, ink, Align::Left);
}

/// A switch: a black track with the knob at the right when on, an outline with the knob at the
/// left when off.
pub fn switch(canvas: &mut Canvas, rect: Rect, on: bool, ink: u32, ground: u32) {
    let knob = rect.h - 20;
    if on {
        canvas.round(rect, rect.h / 2, ink);
        canvas.round(Rect::new(rect.x + rect.w - knob - 10, rect.y + 10, knob, knob), knob / 2, ground);
    } else {
        canvas.round(rect, rect.h / 2, ground);
        canvas.ring(rect, rect.h / 2, EDGE - 1, ink);
        canvas.round(Rect::new(rect.x + 10, rect.y + 10, knob, knob), knob / 2, ink);
    }
}

/// A heading over a group of rows, with its heavy rule: `HEADING` high from `y`. Returns the y
/// below it.
pub fn heading(canvas: &mut Canvas, y: i32, text: &str) -> i32 {
    let width = canvas.width();
    canvas.fill(Rect::new(0, y, width, HEADING), WHITE);
    canvas.label(Rect::new(MARGIN, y + HEADING - 60, width - 2 * MARGIN, 52), text, HEAD, BLACK, Align::Left);
    canvas.fill(Rect::new(MARGIN, y + HEADING - EDGE, width - 2 * MARGIN, EDGE), BLACK);
    y + HEADING
}

/// A few lines of explanation under a group of rows, in small type. Returns the y below them.
pub fn note(canvas: &mut Canvas, y: i32, text: &str) -> i32 {
    let width = canvas.width();
    canvas.lines(Rect::new(MARGIN, y + 28, width - 2 * MARGIN, 0), text, SMALL, BLACK) + 12
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// An outline.
    Plain,
    /// The one that the screen is for: black.
    Main,
    /// Cannot be used now.
    Off,
}

pub fn button(canvas: &mut Canvas, rect: Rect, label: &str, look: Look) {
    let (ground, ink, kind) = match look {
        Look::Plain => (WHITE, BLACK, BODY),
        Look::Main => (BLACK, WHITE, STRONG),
        Look::Off => (WHITE, PALE, BODY),
    };
    canvas.round(rect, RADIUS, ground);
    if look != Look::Main {
        canvas.ring(rect, RADIUS, if look == Look::Off { RULE } else { EDGE - 1 }, ink);
    }
    canvas.label(rect.inset(20), label, kind, ink, Align::Centre);
}

/// Several to choose one from, side by side in one frame; the chosen one is black. Returns
/// each one's box.
pub fn choice(canvas: &mut Canvas, rect: Rect, labels: &[&str], chosen: usize, kind: Type) -> Vec<Rect> {
    canvas.round(rect, RADIUS, WHITE);
    let count = labels.len().max(1) as i32;
    let parts: Vec<Rect> = (0..count).map(|n| Rect::new(rect.x + rect.w * n / count, rect.y, rect.w * (n + 1) / count - rect.w * n / count, rect.h)).collect();
    for (n, (label, part)) in labels.iter().zip(&parts).enumerate() {
        if n == chosen {
            canvas.round(*part, RADIUS, BLACK);
        } else if n > 0 && n != chosen + 1 {
            canvas.fill(Rect::new(part.x - 1, part.y + 18, RULE, part.h - 36), BLACK);
        }
        canvas.label(part.inset(12), label, kind, if n == chosen { WHITE } else { BLACK }, Align::Centre);
    }
    canvas.ring(rect, RADIUS, EDGE - 1, BLACK);
    parts
}

/// A white box with a black frame, to lay over a page: a menu, a question.
pub fn panel(canvas: &mut Canvas, rect: Rect) {
    canvas.round(rect, RADIUS + 6, WHITE);
    canvas.ring(rect, RADIUS + 6, EDGE, BLACK);
}

/// A question in the middle of the screen: a title, a sentence or two, and buttons, of which
/// the last is the one that goes ahead. Returns the buttons' boxes.
pub fn ask(canvas: &mut Canvas, title: &str, text: &str, buttons: &[&str]) -> Vec<Rect> {
    let (width, height) = (canvas.width(), canvas.height());
    let w = (width - 4 * MARGIN).min(1080);
    let lines = SMALL.wrap(text, w - 2 * MARGIN).len() as i32;
    let h = 72 + TITLE.cap() + 44 + lines * SMALL.line() + 56 + 112 + 56;
    let place = Rect::new((width - w) / 2, (height - h) * 2 / 5, w, h);
    panel(canvas, place);
    canvas.text(title, place.x + MARGIN, place.y + 72, TITLE, BLACK);
    canvas.lines(Rect::new(place.x + MARGIN, place.y + 72 + TITLE.cap() + 44, w - 2 * MARGIN, 0), text, SMALL, BLACK);
    let count = buttons.len() as i32;
    let each = ((w - 2 * MARGIN - (count - 1) * 28) / count.max(1)).min(420);
    let boxes: Vec<Rect> = (0..count).map(|n| Rect::new(place.x + w - MARGIN - (count - n) * each - (count - 1 - n) * 28, place.y + h - 56 - 112, each, 112)).collect();
    for (n, (label, place)) in buttons.iter().zip(&boxes).enumerate() {
        button(canvas, *place, label, if n + 1 == buttons.len() { Look::Main } else { Look::Plain });
    }
    boxes
}

/// A short message at the foot of the screen, for what just happened.
pub fn notice(canvas: &mut Canvas, text: &str) -> Rect {
    let (width, height) = (canvas.width(), canvas.height());
    let lines = SMALL.wrap(text, width - 6 * MARGIN);
    let w = lines.iter().map(|line| SMALL.width(line)).max().unwrap_or(0) + 2 * 48;
    let h = lines.len() as i32 * SMALL.line() + 2 * 36 - (SMALL.line() - SMALL.cap());
    let place = Rect::new((width - w) / 2, height - h - 2 * MARGIN, w, h);
    canvas.round(place, RADIUS, BLACK);
    let mut y = place.y + 36;
    for line in lines {
        canvas.text(&line, place.x + 48, y, SMALL, WHITE);
        y += SMALL.line();
    }
    place
}

/// "‹ 3 / 12 ›": which page of how many, with something to touch at either side. Returns the
/// boxes for back and on.
pub fn pager(canvas: &mut Canvas, rect: Rect, page: usize, pages: usize) -> (Rect, Rect) {
    canvas.fill(rect, WHITE);
    let (back, on) = (Rect::new(rect.x, rect.y, rect.h, rect.h), Rect::new(rect.x + rect.w - rect.h, rect.y, rect.h, rect.h));
    canvas.icon(back, "caret-left", 44, if page > 1 { BLACK } else { PALE });
    canvas.icon(on, "caret-right", 44, if page < pages { BLACK } else { PALE });
    canvas.label(Rect::new(back.x + back.w, rect.y, rect.w - 2 * rect.h, rect.h), &format!("{page} / {pages}"), SMALL, BLACK, Align::Centre);
    (back, on)
}

/// For a page with nothing on it yet: an icon and a line, in the middle of `rect`.
pub fn empty(canvas: &mut Canvas, rect: Rect, icon: &str, text: &str) {
    let middle = rect.y + rect.h * 2 / 5;
    canvas.icon(Rect::new(rect.x, middle - 140, rect.w, 140), icon, 112, BLACK);
    canvas.label(Rect::new(rect.x + MARGIN, middle + 24, rect.w - 2 * MARGIN, 60), text, BODY, BLACK, Align::Centre);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Field, Image, Key, Keyboard};

    /// The parts together, as a program would use them. For a look:
    /// `UI_SHOTS=/some/folder cargo test`, then `ffmpeg -i kit.ppm kit.png`.
    #[test]
    fn a_screen_of_every_part() {
        let mut image = Image::new(1404, 1872);
        let mut canvas = image.canvas();
        let places = bar(&mut canvas, "Wi-Fi", "caret-left", &["arrows-clockwise", "!list"]);
        assert!(places.left.contains((40, 60)) && places.right.len() == 2 && places.right[1].x > places.right[0].x);
        let mut y = BAR;
        let rows = [
            Row { label: "Wi-Fi", tail: Tail::Switch(true), ..Row::default() },
            Row { icon: "wifi-high", label: "Home", value: "Connected", tail: Tail::Go, ..Row::default() },
            Row { icon: "wifi-medium", label: "A network with a very long name that does not fit", value: "Saved", tail: Tail::Go, ..Row::default() },
            Row { icon: "wifi-low", label: "Chosen", chosen: true, tail: Tail::Tick(true), ..Row::default() },
            Row { icon: "wifi-slash", label: "Out of reach", off: true, tail: Tail::Switch(false), ..Row::default() },
        ];
        for one in &rows {
            row(&mut canvas, Rect::new(0, y, 1404, ROW), one);
            y += ROW;
        }
        y = heading(&mut canvas, y, "Other networks");
        row(&mut canvas, Rect::new(0, y, 1404, ROW), &Row { label: "Join a hidden network", tail: Tail::Go, ..Row::default() });
        y = note(&mut canvas, y + ROW, "Networks with a company login cannot be joined yet.");
        let parts = choice(&mut canvas, Rect::new(MARGIN, y + 40, 1404 - 2 * MARGIN, 104), &["Fine", "Ink", "Marker", "Nib"], 1, BODY);
        assert_eq!(parts.len(), 4);
        button(&mut canvas, Rect::new(MARGIN, y + 180, 380, 112), "Forget", Look::Plain);
        button(&mut canvas, Rect::new(MARGIN + 410, y + 180, 380, 112), "Join", Look::Main);
        button(&mut canvas, Rect::new(MARGIN + 820, y + 180, 380, 112), "Not now", Look::Off);
        let (back, on) = pager(&mut canvas, Rect::new(452, y + 320, 500, 100), 1, 12);
        assert!(back.x < on.x);
        let (keyboard, mut field) = (Keyboard::new(), Field::new());
        "Hello".chars().for_each(|letter| assert!(field.key(Key::Char(letter))));
        keyboard.draw(&mut canvas, Rect::new(0, 1872 - 620, 1404, 620));
        field.draw(&mut canvas, Rect::new(MARGIN, 1872 - 620 - 150, 800, 112), true);
        notice(&mut canvas, "Saved to Export.");
        // No grey anywhere, also not in what is off.
        assert!(canvas.pixels().iter().all(|pixel| [BLACK, WHITE].contains(pixel)));
        shot(&canvas, "kit");

        let mut image = Image::new(1404, 1872);
        let mut canvas = image.canvas();
        bar(&mut canvas, "Notebooks", "", &["plus", "magnifying-glass", "gear"]);
        empty(&mut canvas, Rect::new(0, BAR, 1404, 800), "notebook", "No notebooks yet");
        let buttons = ask(&mut canvas, "Delete this notebook?", "“Meeting notes” and its 14 pages will be removed from this tablet. It stays in the cloud until the next sync.", &["Cancel", "Delete"]);
        assert!(buttons.len() == 2 && buttons[0].x + buttons[0].w < buttons[1].x);
        shot(&canvas, "kit-ask");
    }

    fn shot(canvas: &Canvas, name: &str) {
        if let Some(folder) = std::env::var_os("UI_SHOTS") {
            std::fs::write(std::path::Path::new(&folder).join(format!("{name}.ppm")), canvas.ppm()).unwrap();
        }
    }
}
