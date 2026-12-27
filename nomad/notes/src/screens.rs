// SPDX-License-Identifier: Apache-2.0
//! What the program shows, made of the parts the tablet's programs share (`ui::kit`, see
//! `ui/DESIGN.md`): `App::render` draws the whole picture and says which places of it answer a
//! touch (`Spot`s). Nothing here changes what the program knows.
//!
//! Over the page there is one slim bar: close, the three pens, eraser, lasso, undo, redo, and
//! at the far end the page's number between the two that turn pages, and the menu. It stands at
//! the top, or at another edge of the screen if the person says so (`Side`); what is left is
//! the page (`App::area`). How a tool is set, the menu and what belongs to the page (layers,
//! paper, export) are panels next to the bar; what the lasso holds has its row of things to do
//! at the foot of the page. The pages as small pictures,
//! the notebooks, the lists and typing are screens of their own, with the bar every program has.
//!
//! Not in the kit, and drawn here in its measures: a heading inside a panel (`kit::heading`
//! spans the screen), `tool` (an icon over a word), and what stands in a choice in place of a
//! word (a line as wide as the pen, a dot of its grey, a ring as large as the eraser).

use super::*;
use ui::{
    kit::{Look, Row, Tail, EDGE, HEADING, ICON, MARGIN, PALE, RADIUS, ROW, RULE},
    Align, Rect as Place, BODY, HEAD, SMALL,
};

/// White between a panel and the edge of the screen.
pub const GAP: i32 = 16;
/// The height of the row that says which rows of a list are shown, and of a row of tools.
pub const PAGER: i32 = 118;
pub const STRIP: i32 = 156;
/// The width of a tool in the bar: a centimetre. The two that turn pages, and the number
/// between them, share what is left of an upright screen.
const CELL: i32 = 118;
/// The pens' pictures in the bar, in the order of `Pen`.
const PENS_ICONS: [&str; 4] = ["pen", "pen-nib", "highlighter", "paint-brush"];

/// The picture while it is drawn: the canvas, what answers a touch, and the pages to show
/// small when the rest is there (the page's place in the book, the part of it or all, where).
struct Screen<'a> {
    c: ui::Canvas<'a>,
    spots: Vec<Spot>,
    pictures: Vec<(usize, Option<Rect>, Place)>,
    /// How much of the foot of the screen is taken, for what is said to stand over it.
    foot: i32,
}

impl Screen<'_> {
    fn spot(&mut self, rect: Place, label: &str, act: Act) {
        self.spots.push(Spot { rect, label: label.to_string(), act });
    }

    /// The bar of a screen of its own: what `left` and each of `right` are (icon, name, what
    /// they do).
    fn bar(&mut self, title: &str, left: (&str, &str, Act), right: &[(&str, &str, Act)]) {
        let icons: Vec<&str> = right.iter().map(|(icon, ..)| *icon).collect();
        let places = kit::bar(&mut self.c, title, left.0, &icons);
        self.spot(places.left, left.1, left.2);
        for ((_, name, act), place) in right.iter().zip(places.right) {
            self.spot(place, name, act.clone());
        }
        // The title answers no touch; it is here for whoever asks what is shown.
        self.spot(Place::new(BAR, 0, 0, 0), title, Act::None);
    }

    /// A row of a list that does `act`. The `last` one of a panel has no line under it.
    fn row(&mut self, rect: Place, row: &Row, act: Act, last: bool) {
        kit::row(&mut self.c, rect, row);
        if last && !row.chosen {
            self.c.fill(Place::new(rect.x + MARGIN, rect.y + rect.h - RULE, rect.w - 2 * MARGIN, RULE), WHITE);
        }
        self.spot(rect, row.label, act);
    }

    /// A heading with its heavy rule, as `kit::heading`, in a panel `w` wide from `x`. Returns
    /// the y below it.
    fn heading(&mut self, x: i32, y: i32, w: i32, text: &str) -> i32 {
        self.c.label(Place::new(x + MARGIN, y + HEADING - 60, w - 2 * MARGIN, 52), text, HEAD, BLACK, Align::Left);
        self.c.fill(Place::new(x + MARGIN, y + HEADING - EDGE, w - 2 * MARGIN, EDGE), BLACK);
        y + HEADING
    }

    /// What a choice is about, and what is chosen now, in a line over it. Returns the y below.
    fn caption(&mut self, x: i32, y: i32, w: i32, text: &str, value: &str) -> i32 {
        self.c.label(Place::new(x, y + 24, w, 52), text, HEAD, BLACK, Align::Left);
        self.c.label(Place::new(x, y + 24, w, 52), value, SMALL, BLACK, Align::Right);
        y + 88
    }

    /// An icon over a word: one of a row of things to do. One that does nothing now is pale.
    fn tool(&mut self, rect: Place, icon: &str, word: &str, act: Act) {
        let ink = if act == Act::None { PALE } else { BLACK };
        self.c.icon(Place::new(rect.x, rect.y + 22, rect.w, ICON + 8), icon, ICON, ink);
        // (A little over its sides if need be: nine tools beside a bar at the side are narrow.)
        self.c.label(Place::new(rect.x - 8, rect.y + rect.h - 62, rect.w + 16, 40), word, SMALL, ink, Align::Centre);
        self.spot(rect, word, act);
    }

    /// Such tools side by side, sharing `rect`.
    fn tools(&mut self, rect: Place, tools: &[(&str, &str, Act)]) {
        let count = tools.len() as i32;
        for (n, (icon, word, act)) in tools.iter().enumerate() {
            let (left, right) = (rect.x + rect.w * n as i32 / count, rect.x + rect.w * (n as i32 + 1) / count);
            self.tool(Place::new(left, rect.y, right - left, rect.h), icon, word, act.clone());
        }
    }

    /// Which of `count` rows are shown, `room` at a time from `first`, in the middle of the
    /// row `PAGER` high from `y` that is `w` wide from `x`; nothing if all are.
    // shortcut: the two arrows only; a finger acts here when it comes down, so a swipe cannot
    // turn a list. Tell swipes from taps (`ui::swipe`) when lists get long.
    fn pager(&mut self, (x, y, w): (i32, i32, i32), first: usize, room: usize, count: usize) {
        if count <= room {
            return;
        }
        let (page, pages) = (first / room + 1, count.div_ceil(room));
        let (back, on) = kit::pager(&mut self.c, Place::new(x + (w - 520) / 2, y, 520, PAGER), page, pages);
        self.spot(back, "Earlier", if page > 1 { Act::Scroll(false) } else { Act::None });
        self.spot(on, "Later", if page < pages { Act::Scroll(true) } else { Act::None });
    }

    /// A line in the middle of an empty list: there is nothing yet, and how to begin.
    fn empty(&mut self, icon: &str, text: &str) {
        let (width, height) = (self.c.width(), self.c.height());
        kit::empty(&mut self.c, Place::new(0, BAR, width, height - BAR), icon, text);
        self.spot(Place::new(0, BAR, 0, 0), text, Act::None);
    }
}

/// The first of the rows to show: where `first` says, but never past the end of the list.
fn from(first: usize, room: usize, count: usize) -> usize {
    first.min(count.saturating_sub(1)) / room * room
}

impl App {
    /// Whether what is shown is a screen of its own, without the page.
    pub(super) fn screen(&self) -> bool {
        matches!(self.panel, Panel::Overview { .. } | Panel::Type(_) | Panel::Sheet(Sheet::Files | Sheet::Titles | Sheet::Found, _))
    }

    /// The whole picture, from what the program knows; and what on it answers a touch.
    pub fn render(&self, c: &mut Canvas) -> Vec<Spot> {
        let (width, height) = (c.width, c.height);
        c.clip = (0, 0, width, height);
        c.fill(c.clip, WHITE);
        if !self.screen() {
            paint(c, self.book.open(), self.paper.as_ref().map(|(_, paper)| &paper[..]), self.view());
            self.stroke.iter().for_each(|stroke| draw_stroke(c, stroke, self.view(), 0));
            if let Some((around, _)) = &self.around {
                c.line(&around.iter().map(|&at| self.view().map(at)).collect::<Vec<_>>(), 1, BLACK);
            }
            self.render_selection(c);
        }
        let mut s = Screen { c: ui::Canvas::new(&mut c.pixels, width, height), spots: Vec::new(), pictures: Vec::new(), foot: 0 };
        match &self.panel {
            Panel::Overview { first, starred, link } => self.overview(&mut s, *first, *starred, *link),
            Panel::Type(ask) => self.typing_screen(&mut s, ask),
            Panel::Sheet(Sheet::Files, first) => self.files(&mut s, *first),
            Panel::Sheet(Sheet::Titles, first) => self.titles(&mut s, *first),
            Panel::Sheet(Sheet::Found, first) => self.found(&mut s, *first),
            Panel::Place(_) => s.bar("Tap where the text goes", ("x", "Cancel", Act::Close), &[]),
            Panel::Sheet(sheet, first) => {
                self.toolbar(&mut s);
                self.sheet(&mut s, sheet, *first);
            }
            Panel::None => {
                self.toolbar(&mut s);
                if self.selection.is_some() && self.drag.is_none() {
                    self.held_tools(&mut s);
                }
            }
        }
        let Screen { mut spots, pictures, foot, .. } = s;
        for (page, part, place) in pictures {
            self.small(c, page, part, place);
        }
        // Over all of it: a question or a small menu, which alone answer then; what was said last.
        let mut s = Screen { c: ui::Canvas::new(&mut c.pixels, width, height), spots: Vec::new(), pictures: Vec::new(), foot: 0 };
        if let Some((title, text, _)) = &self.asking {
            let buttons = kit::ask(&mut s.c, title, text, &["Cancel", "Delete"]);
            s.spot(buttons[0], "Cancel", Act::Close);
            s.spot(buttons[1], "Delete", Act::Yes);
            spots = s.spots;
        } else if let Some(path) = &self.picked {
            self.more(&mut s, path);
            spots = s.spots;
        } else if !self.said.is_empty() && !matches!(self.panel, Panel::Type(_)) {
            // Clear of what stands at the foot: drawn as on a screen that ends above it. It is
            // named for whoever asks what is shown, and a touch goes through it.
            let lift = (foot + 24 - 2 * MARGIN).max(0);
            let place = kit::notice(&mut ui::Canvas::new(&mut c.pixels[..(width * (height - lift)) as usize], width, height - lift), &self.said);
            spots.push(Spot { rect: Place::new(place.x, place.y, 0, place.h), label: self.said.clone(), act: Act::None });
        }
        spots
    }

    /// A page, or a part of one, small in `place`, in the four greys a list is drawn with.
    fn small(&self, c: &mut Canvas, page: usize, part: Option<Rect>, place: Place) {
        let page = &self.book.pages[page];
        let mut view = View { turns: self.turns, shrink: SMALLER, at: (place.x, place.y) };
        c.clip = (place.x, place.y, place.x + place.w, place.y + place.h);
        match part {
            // As large as its place lets it be, at the left and in the middle of the height.
            Some(area) => {
                (view.shrink, view.at) = (1, (0, 0));
                let shown = view.area(area);
                view.shrink = 1 + ((shown.3 - shown.1 - 1) / place.h.max(1)).max((shown.2 - shown.0 - 1) / place.w.max(1));
                let shown = view.area(area);
                view.at = (place.x - shown.0, place.y + (place.h - (shown.3 - shown.1)) / 2 - shown.1);
                paint(c, page, None, view);
            }
            None => paint(c, page, self.under(page).as_deref(), view),
        }
        c.clip = (0, 0, c.width, c.height);
        for y in place.y.max(0)..(place.y + place.h).min(c.height) {
            for x in place.x.max(0)..(place.x + place.w).min(c.width) {
                let level = (c.get(x, y) & 255) as u8;
                c.dot(x, y, grey(((level as u32 + 42) / 85 * 85) as u8));
            }
        }
    }

    /// Where the bar's buttons are, on a screen of this size: in a row at the top or the
    /// bottom, in a column at the left or the right, in the same order.
    fn buttons(&self, (width, height): (i32, i32)) -> Vec<(Button, Place)> {
        let column = matches!(self.side, Side::Left | Side::Right);
        // Along the bar from `at`, `size` long; across it all but the line to the page.
        let cell = |at: i32, size: i32| match self.side {
            Side::Top => Place::new(at, 0, size, BAR - RULE),
            Side::Bottom => Place::new(at, height - BAR + RULE, size, BAR - RULE),
            Side::Left => Place::new(0, at, BAR - RULE, size),
            Side::Right => Place::new(width - BAR + RULE, at, BAR - RULE, size),
        };
        // Ten buttons share the bar's length, 140 pixels each on an upright screen's top: fingers
        // land up to half a centimetre beside where they aim (measured on the tablet, with twelve
        // buttons of a centimetre one touch in five came down a millimetre from the next button).
        // So the two that turned pages are not here: a swipe over the page or along a side strip
        // does that.
        let long = if column { height } else { width };
        let size = long / 10;
        let tools = [Tool::Pen(0), Tool::Pen(1), Tool::Pen(2), Tool::Eraser, Tool::Lasso].map(Button::Tool);
        let buttons = [Button::Close].into_iter().chain(tools).chain([Button::Undo, Button::Redo, Button::Number, Button::Menu]);
        // The last one has what the division leaves.
        let all = buttons.enumerate().map(|(n, button)| (button, cell(size * n as i32, if n == 9 { long - 9 * size } else { size }))).collect();
        all
    }

    /// The bar of tools at its edge of the page.
    fn toolbar(&self, s: &mut Screen) {
        if self.bare {
            return;
        }
        let (width, height) = (s.c.width(), s.c.height());
        let (bar, rule, column) = match self.side {
            Side::Top => (Place::new(0, 0, width, BAR), Place::new(0, BAR - RULE, width, RULE), false),
            Side::Bottom => (Place::new(0, height - BAR, width, BAR), Place::new(0, height - BAR, width, RULE), false),
            Side::Left => (Place::new(0, 0, BAR, height), Place::new(BAR - RULE, 0, RULE, height), true),
            Side::Right => (Place::new(width - BAR, 0, BAR, height), Place::new(width - BAR, 0, RULE, height), true),
        };
        s.c.fill(bar, WHITE);
        s.c.fill(rule, BLACK);
        // What is said stands clear of a bar at the foot.
        s.foot = if self.side == Side::Bottom { BAR } else { 0 };
        let (page, pages) = (self.book.page + 1, self.book.pages.len());
        for (button, place) in self.buttons((width, height)) {
            // The tool that is picked is white on black.
            let on = button == Button::Tool(self.tool);
            let ink = if on { WHITE } else { BLACK };
            if on {
                s.c.round(Place::new(place.x + 9, place.y + 10, place.w - 18, place.h - 20), RADIUS, BLACK);
            }
            let (icon, name) = match button {
                // Not on the bar: what a side strip's swipe does.
                Button::Back | Button::On => continue,
                Button::Close => ("caret-left", "Close".to_string()),
                Button::Tool(Tool::Pen(slot)) => (PENS_ICONS[self.nibs[slot].pen as usize], format!("Pen {}", slot + 1)),
                Button::Tool(Tool::Eraser) => ("eraser", "Eraser".into()),
                Button::Tool(Tool::Lasso) => ("lasso", "Lasso".into()),
                Button::Undo => ("arrow-u-up-left", "Undo".into()),
                Button::Redo => ("arrow-u-up-right", "Redo".into()),
                Button::Menu => ("dots-three-outline-vertical", "Menu".into()),
                Button::Number => ("", "Page number".into()),
            };
            match button {
                // In a column: the page over the number of pages, a short line between them.
                Button::Number if column => {
                    let half = place.h / 2;
                    s.c.label(Place::new(place.x, place.y + 6, place.w, half - 6), &page.to_string(), SMALL, BLACK, Align::Centre);
                    s.c.fill(Place::new(place.x + (place.w - 48) / 2, place.y + half - 1, 48, RULE), BLACK);
                    s.c.label(Place::new(place.x, place.y + half, place.w, half - 6), &pages.to_string(), SMALL, BLACK, Align::Centre);
                }
                Button::Number => s.c.label(place, &format!("{page} / {pages}"), SMALL, BLACK, Align::Centre),
                // A pen: its kind, under it a line as wide as it writes, and a dot of its
                // grey if that is not black.
                Button::Tool(Tool::Pen(slot)) => {
                    let nib = self.nibs[slot];
                    let (thick, middle) = (nib.width.min(11), place.y + 12 + (place.h - 54) / 2);
                    s.c.icon(Place::new(place.x, place.y + 12, place.w, place.h - 54), icon, ICON, ink);
                    s.c.round(Place::new(place.x + (place.w - 44) / 2, place.y + place.h - 25 - thick / 2, 44, thick), thick / 2, ink);
                    if nib.grey != 0 {
                        let dot = Place::new(place.x + place.w / 2 + 17, middle - 30, 22, 22);
                        s.c.round(dot, 11, grey(nib.grey));
                        s.c.ring(dot, 11, 3, ink);
                    }
                }
                _ => s.c.icon(place, icon, ICON, ink),
            }
            s.spot(place, &name, Act::Bar(button));
        }
    }

    /// A panel next to the bar, at most `w` wide and `h` high: at the end of the bar where the
    /// pens are, or at its `far` end, where the menu is.
    fn under_bar(&self, s: &mut Screen, w: i32, h: i32, far: bool) -> Place {
        let area = self.area();
        let (w, h) = (w.min(area.w - 2 * GAP), h.min(area.h - 2 * GAP));
        let (left, right, top, bottom) = (area.x + GAP, area.x + area.w - GAP - w, area.y + GAP, area.y + area.h - GAP - h);
        let place = match self.side {
            Side::Top => Place::new(if far { right } else { left }, top, w, h),
            Side::Bottom => Place::new(if far { right } else { left }, bottom, w, h),
            Side::Left => Place::new(left, if far { bottom } else { top }, w, h),
            Side::Right => Place::new(right, if far { bottom } else { top }, w, h),
        };
        kit::panel(&mut s.c, place);
        // A touch on the panel beside its rows keeps it.
        s.spot(place, "", Act::None);
        place
    }

    fn sheet(&self, s: &mut Screen, sheet: &Sheet, first: usize) {
        let page = self.book.open();
        match sheet {
            Sheet::Pen => self.pen_sheet(s),
            Sheet::Eraser => self.eraser_sheet(s),
            Sheet::Lasso => {
                let place = self.under_bar(s, 760, ROW + 2 * EDGE + 16, false);
                let value = match self.clip.len() {
                    0 => "Nothing copied yet".to_string(),
                    1 => "1 stroke".to_string(),
                    n => format!("{n} strokes"),
                };
                let (off, act) = if self.clip.is_empty() { (true, Act::None) } else { (false, Act::Paste) };
                s.row(Place::new(place.x + EDGE, place.y + EDGE + 8, place.w - 2 * EDGE, ROW), &Row { icon: "clipboard", label: "Paste", value: &value, off, ..Row::default() }, act, true);
            }
            Sheet::Menu => self.menu(s),
            Sheet::Layers => self.layers(s),
            Sheet::Paper => {
                let (papers, room) = (self.papers(), self.room(sheet));
                let (first, more) = (from(first, room, papers.len()), papers.len() > room);
                let shown = &papers[first..(first + room).min(papers.len())];
                let place = self.under_bar(s, 760, EDGE + HEADING + shown.len() as i32 * ROW + if more { PAGER } else { 0 } + 44 + 112 + 52, true);
                let (x, w) = (place.x + EDGE, place.w - 2 * EDGE);
                let mut y = s.heading(x, place.y, w, "Paper");
                for (name, word) in shown {
                    s.row(Place::new(x, y, w, ROW), &Row { label: word, tail: Tail::Tick(page.template == *name), ..Row::default() }, Act::Template(name.clone(), false), false);
                    y += ROW;
                }
                if more {
                    s.pager((x, y, w), first, room, papers.len());
                    y += PAGER;
                }
                let button = Place::new(x + MARGIN, y + 44, w - 2 * MARGIN, 112);
                kit::button(&mut s.c, button, "Use on every page", Look::Plain);
                s.spot(button, "Use on every page", Act::Template(page.template.clone(), true));
            }
            Sheet::Export => {
                let mut rows = vec![("image", "This page as a picture", Out::Page), ("images", "Every page as pictures", Out::Pages), ("file-pdf", "Notebook as a PDF", Out::Pdf), ("notebook", "Supernote notebook", Out::Note)];
                if self.reads {
                    rows.push(("text-t", "Handwriting as text", Out::Text));
                }
                let rows: Vec<_> = rows.into_iter().map(|(icon, label, out)| (icon, label, Act::Export(out))).collect();
                let place = self.list(s, "Export", &rows, true, ROW);
                let row = Place::new(place.x + EDGE, place.y + place.h - EDGE - 12 - ROW, place.w - 2 * EDGE, ROW);
                s.row(row, &Row { label: "Smaller files", value: "Slower", tail: Tail::Switch(self.small), ..Row::default() }, Act::Small, true);
            }
            Sheet::Style => {
                let mut rows: Vec<_> = STYLES.iter().enumerate().map(|(i, name)| ("", *name, Act::Title(Some(i as u8)))).collect();
                rows.push(("", "No title", Act::Title(None)));
                let place = self.list(s, "Title", &rows, false, 0);
                // Each way to set a title off, shown on a bit of line at the right of its row.
                for look in 0..4 {
                    let (x, y) = (place.x + place.w - EDGE - MARGIN - 120, place.y + HEADING + look * ROW + ROW / 2);
                    match look {
                        0 => s.c.fill(Place::new(x, y + 16, 120, 6), BLACK),
                        1 => s.c.frame(Place::new(x, y - 26, 120, 52), 4, BLACK),
                        2 => s.c.fill(Place::new(x, y - 26, 120, 52), BLACK),
                        _ => s.c.fill(Place::new(x, y - 26, 10, 52), BLACK),
                    }
                    s.c.fill(Place::new(x + 24, y - 3, 72, 6), if look == 2 { WHITE } else { BLACK });
                }
            }
            Sheet::Link => {
                let rows = [("file", "To a page", Act::LinkPage), ("notebook", "To a notebook", Act::LinkFile), ("globe", "To the web", Act::Ask(Ask::Web)), ("link-break", "No link", Act::Unlink)];
                self.list(s, "Link", &rows, false, 0);
            }
            Sheet::Text(text) => {
                let tools = [
                    ("pencil-simple", "Edit", Act::Ask(Ask::Text(Some(*text)))),
                    ("arrows-out-cardinal", "Move", Act::Place(*text)),
                    ("plus", "Larger", Act::TextSize(*text, true)),
                    ("minus", "Smaller", Act::TextSize(*text, false)),
                    ("trash", "Delete", Act::TextGone(*text)),
                ];
                self.foot(s, &tools, None);
            }
            Sheet::Bar => {
                let place = self.under_bar(s, 1000, EDGE + HEADING + 36 + CELL + 48 + EDGE, true);
                let (x, w) = (place.x + EDGE, place.w - 2 * EDGE);
                let y = s.heading(x, place.y, w, "Toolbar");
                let chosen = SIDES.iter().position(|(side, ..)| *side == self.side).unwrap_or(SIDES.len());
                let parts = kit::choice(&mut s.c, Place::new(x + MARGIN, y + 36, w - 2 * MARGIN, CELL), &SIDES.map(|(.., word)| word), chosen, BODY);
                for (part, (side, _, word)) in parts.into_iter().zip(SIDES) {
                    s.spot(part, word, Act::Side(side));
                }
            }
            Sheet::Files | Sheet::Titles | Sheet::Found => {}
        }
    }

    /// A panel under the bar with a heading and rows that each do one thing; gives its box.
    /// A list of things to do under the bar, with `more` pixels of room under the last one.
    fn list(&self, s: &mut Screen, title: &str, rows: &[(&str, &str, Act)], right: bool, more: i32) -> Place {
        let place = self.under_bar(s, 760, EDGE + HEADING + rows.len() as i32 * ROW + more + EDGE + 12, right);
        let (x, w) = (place.x + EDGE, place.w - 2 * EDGE);
        let mut y = s.heading(x, place.y, w, title);
        for (n, (icon, label, act)) in rows.iter().enumerate() {
            s.row(Place::new(x, y, w, ROW), &Row { icon, label, ..Row::default() }, act.clone(), more == 0 && n + 1 == rows.len());
            y += ROW;
        }
        place
    }

    /// A row of tools in a panel at the foot of the screen, or two where one would be too tight
    /// for fingers and words; under the bar if it would lie on what it is about, if that is a part of the
    /// page `frame`.
    fn foot(&self, s: &mut Screen, tools: &[(&str, &str, Act)], frame: Option<Rect>) {
        let area = self.area();
        let across = if tools.len() as i32 * 132 > area.w { tools.len().div_ceil(2) } else { tools.len() };
        let each = STRIP - 2 * EDGE;
        let (w, h) = ((across as i32 * 152 + 2 * EDGE).min(area.w - 2 * GAP), tools.len().div_ceil(across) as i32 * each + 2 * EDGE);
        let low = frame.is_some_and(|frame| self.view().area(frame).3 > area.y + area.h - h - 3 * GAP - 80);
        let place = Place::new(area.x + (area.w - w) / 2, if low { area.y + GAP } else { area.y + area.h - GAP - h }, w, h);
        kit::panel(&mut s.c, place);
        s.spot(place, "", Act::None);
        if !low {
            s.foot = s.c.height() - place.y;
        }
        for (n, row) in tools.chunks(across).enumerate() {
            s.tools(Place::new(place.x + EDGE, place.y + EDGE + n as i32 * each, place.w - 2 * EDGE, each), row);
        }
    }

    /// What can be done with what the lasso holds.
    fn held_tools(&self, s: &mut Screen) {
        let Some(selection) = &self.selection else { return };
        let mut tools = vec![
            ("copy", "Copy", Act::Copy),
            ("scissors", "Cut", Act::Cut),
            ("trash", "Delete", Act::Delete),
            ("flip-horizontal", "Mirror", Act::Flip(false)),
            ("flip-vertical", "Flip", Act::Flip(true)),
            ("arrow-clockwise", "Turn", Act::Quarter),
            ("text-h", "Title", Act::Show(Sheet::Style)),
            ("tag", "Keyword", if self.reads { Act::Read(Ask::Keyword) } else { Act::Ask(Ask::Keyword) }),
            ("link", "Link", Act::Show(Sheet::Link)),
            ("check-square", "To-do", Act::Plan(false)),
            ("quotes", "Digest", Act::Plan(true)),
        ];
        if self.reads {
            tools.insert(6, ("text-t", "To text", Act::Read(Ask::Convert)));
        }
        self.foot(s, &tools, Some(selection.frame));
    }

    /// How the picked pen is set: its kind, how wide it writes, its grey.
    fn pen_sheet(&self, s: &mut Screen) {
        let Some(nib) = self.nib() else { return };
        let place = self.under_bar(s, 1372, 48 + CELL + 12 + 88 + CELL + 12 + 88 + CELL + 56, false);
        let (x, w) = (place.x + MARGIN, place.w - 2 * MARGIN);
        let mut y = place.y + 48;
        let chosen = PENS.iter().position(|(pen, ..)| *pen == nib.pen).unwrap_or(PENS.len());
        let parts = kit::choice(&mut s.c, Place::new(x, y, w, CELL), &PENS.map(|(.., word)| word), chosen, BODY);
        for (part, (pen, _, word)) in parts.into_iter().zip(PENS) {
            s.spot(part, word, Act::Kind(pen));
        }
        let chosen = WIDTHS.iter().position(|(width, _)| *width == nib.width).unwrap_or(WIDTHS.len());
        y = s.caption(x, y + CELL + 12, w, "Width", &WIDTHS.get(chosen).map_or(String::new(), |(_, mm)| format!("{mm} mm")));
        let parts = kit::choice(&mut s.c, Place::new(x, y, w, CELL), &[""; WIDTHS.len()], chosen, BODY);
        for (n, (part, (width, mm))) in parts.into_iter().zip(WIDTHS).enumerate() {
            // A bit of line as wide as the pen writes.
            let ink = if n == chosen { WHITE } else { BLACK };
            s.c.round(Place::new(part.x + (part.w - 72) / 2, part.y + (part.h - width) / 2, 72, width), width / 2, ink);
            s.spot(part, mm, Act::Width(width));
        }
        let chosen = GREYS.iter().position(|(level, _)| *level == nib.grey).unwrap_or(GREYS.len());
        y = s.caption(x, y + CELL + 12, w, "Shade", GREYS.get(chosen).map_or("", |(_, word)| word));
        let parts = kit::choice(&mut s.c, Place::new(x, y, w, CELL), &[""; GREYS.len()], chosen, BODY);
        for (n, (part, (level, word))) in parts.into_iter().zip(GREYS).enumerate() {
            // A dot of the grey, with an edge that shows it on white and on black.
            let dot = Place::new(part.x + (part.w - 56) / 2, part.y + (part.h - 56) / 2, 56, 56);
            s.c.round(dot, 28, grey(level));
            s.c.ring(dot, 28, 3, if n == chosen { WHITE } else { BLACK });
            s.spot(part, word, Act::Grey(level));
        }
    }

    /// How the eraser is set: what it takes away, how large it is; and the whole layer at once.
    fn eraser_sheet(&self, s: &mut Screen) {
        let place = self.under_bar(s, 1000, 48 + CELL + 76 + 88 + 128 + 44 + CELL + 56, false);
        let (x, w) = (place.x + MARGIN, place.w - 2 * MARGIN);
        let mut y = place.y + 48;
        let chosen = RUBBERS.iter().position(|(rubber, ..)| *rubber == self.rubber).unwrap_or(RUBBERS.len());
        let parts = kit::choice(&mut s.c, Place::new(x, y, w, CELL), &RUBBERS.map(|(.., word)| word), chosen, BODY);
        for (part, (rubber, _, word)) in parts.into_iter().zip(RUBBERS) {
            s.spot(part, word, Act::Rubber(rubber));
        }
        let does = ["It takes away the ink it touches.", "It takes away every line it touches, whole.", "Draw a line around what should go, or across it."];
        s.c.label(Place::new(x, y + CELL + 16, w, 52), does.get(chosen).copied().unwrap_or(""), SMALL, BLACK, Align::Left);
        let chosen = REACHES.iter().position(|(reach, _)| *reach == self.reach).unwrap_or(REACHES.len());
        y = s.caption(x, y + CELL + 76, w, "Size", REACHES.get(chosen).map_or("", |(_, word)| word));
        let parts = kit::choice(&mut s.c, Place::new(x, y, w, 128), &[""; REACHES.len()], chosen, BODY);
        for (n, (part, (reach, word))) in parts.into_iter().zip(REACHES).enumerate() {
            // A ring as large as what it reaches.
            let ring = Place::new(part.x + part.w / 2 - reach, part.y + part.h / 2 - reach, 2 * reach, 2 * reach);
            s.c.ring(ring, reach, 4, if n == chosen { WHITE } else { BLACK });
            s.spot(part, word, Act::Reach(reach));
        }
        let button = Place::new(x, y + 128 + 44, 500, CELL);
        kit::button(&mut s.c, button, "Clear this layer", Look::Plain);
        s.spot(button, "Clear this layer", Act::Clear);
    }

    /// The menu: what there is for the page, for the notebook and for the tablet, side by side.
    fn menu(&self, s: &mut Screen) {
        type Item = (&'static str, &'static str, Act, bool);
        let page: Vec<Item> = vec![
            ("rows-plus-bottom", "Add page", Act::Insert(true), false),
            ("rows-plus-top", "Add page before", Act::Insert(false), false),
            ("text-t", "Add text", Act::Ask(Ask::Text(None)), true),
            ("stack", "Layers", Act::Show(Sheet::Layers), true),
            ("grid-four", "Paper", Act::Show(Sheet::Paper), true),
            ("trash", "Delete page", Act::DeletePage, false),
        ];
        let book: Vec<Item> = vec![
            ("squares-four", "Pages", Act::Overview(false), true),
            ("star", "Starred pages", Act::Overview(true), true),
            ("text-h", "Titles", Act::Show(Sheet::Titles), true),
            ("tag", "Keywords", Act::Keywords, true),
            ("magnifying-glass", "Search", Act::Ask(Ask::Search), true),
            ("hash", "Go to page", Act::Ask(Ask::Page), true),
            ("export", "Export", Act::Show(Sheet::Export), true),
            ("notebook", "Notebooks", Act::Show(Sheet::Files), true),
        ];
        let mut tablet: Vec<Item> = vec![("device-rotate", "Turn screen", Act::Turn, false), ("layout", "Toolbar", Act::Show(Sheet::Bar), true), ("gear", "Settings", Act::Settings, true)];
        if !self.trail.is_empty() {
            tablet.insert(0, ("arrow-bend-up-left", "Back to the link", Act::Return, false));
        }
        let groups = [("Page", page), ("Notebook", book), ("Tablet", tablet)];
        // Upright in two columns, the third group under the first; lying in three.
        let wide = s.c.width() > s.c.height();
        let columns: Vec<Vec<usize>> = if wide { vec![vec![0], vec![1], vec![2]] } else { vec![vec![0, 2], vec![1]] };
        let tall = |column: &Vec<usize>| column.iter().map(|&group| HEADING + groups[group].1.len() as i32 * ROW).sum::<i32>();
        let h = columns.iter().map(tall).max().unwrap_or(0) + 2 * EDGE + 20;
        let place = self.under_bar(s, columns.len() as i32 * 620 + 2 * EDGE, h, true);
        let each = (place.w - 2 * EDGE) / columns.len() as i32;
        for (n, column) in columns.iter().enumerate() {
            let (x, mut y) = (place.x + EDGE + each * n as i32, place.y + EDGE);
            for &group in column {
                let (title, rows) = &groups[group];
                y = s.heading(x, y, each, title);
                for (icon, label, act, on) in rows {
                    let tail = if *on { Tail::Go } else { Tail::None };
                    s.row(Place::new(x, y, each, ROW), &Row { icon, label, tail, ..Row::default() }, act.clone(), y + ROW + 40 > place.y + place.h);
                    y += ROW;
                }
            }
        }
    }

    /// The layers of the open page, the top one first: which is written on, which are shown;
    /// the paper; and what can be done with the one written on.
    fn layers(&self, s: &mut Screen) {
        let page = self.book.open();
        let count = page.layers.len();
        let place = self.under_bar(s, 860, EDGE + HEADING + (count as i32 + 1) * ROW + STRIP + EDGE, true);
        let (x, w) = (place.x + EDGE, place.w - 2 * EDGE);
        let mut y = s.heading(x, place.y, w, "Layers");
        for (i, layer) in page.layers.iter().enumerate().rev() {
            let (row, on) = (Place::new(x, y, w, ROW), page.layer == i);
            // The one written on is always shown; the others have an eye to shut.
            let tail = if on { Tail::None } else { Tail::Icon(if layer.hidden { "eye-slash" } else { "eye" }) };
            kit::row(&mut s.c, row, &Row { label: &layer.name, value: if on { "Written on" } else { "" }, tail, chosen: on, ..Row::default() });
            let eye = if on { 0 } else { 2 * MARGIN + ICON };
            s.spot(Place::new(row.x, row.y, row.w - eye, ROW), &layer.name, Act::Layer(i));
            if !on {
                s.spot(Place::new(row.x + row.w - eye, row.y, eye, ROW), &format!("{} {}", if layer.hidden { "Show" } else { "Hide" }, layer.name), Act::Hide(i));
            }
            y += ROW;
        }
        s.row(Place::new(x, y, w, ROW), &Row { label: "Paper", tail: Tail::Switch(!page.bare), ..Row::default() }, Act::Bare, false);
        let (on, can) = (page.layer, |can: bool, act: Act| if can { act } else { Act::None });
        let tools = [
            ("plus", "Add layer", can(count < LAYERS, Act::AddLayer)),
            ("arrow-up", "Up", can(on + 1 < count, Act::Raise(on, true))),
            ("arrow-down", "Down", can(on > 0, Act::Raise(on, false))),
            ("pencil-simple", "Rename", Act::Ask(Ask::Layer(on))),
            ("trash", "Delete", can(count > 1, Act::Drop(on))),
        ];
        s.tools(Place::new(x, y + ROW, w, STRIP - 8), &tools);
    }

    /// The pages as small pictures: to open one; with a star only; or to pick where a link goes.
    fn overview(&self, s: &mut Screen, first: usize, starred: bool, link: bool) {
        let (width, height) = (s.c.width(), s.c.height());
        let marking = self.marked.is_some() && !starred && !link;
        let chosen = self.chosen();
        match (link, starred, marking) {
            (true, ..) => s.bar("Link to a page", ("x", "Cancel", Act::Close), &[]),
            (_, true, _) => s.bar("Starred pages", ("caret-left", "Back", Act::Close), &[]),
            (.., true) => {
                let title = match chosen.len() {
                    0 => "Select pages".to_string(),
                    1 => "1 page selected".to_string(),
                    n => format!("{n} pages selected"),
                };
                s.bar(&title, ("x", "Done", Act::Select(false)), &[]);
            }
            _ => s.bar("Pages", ("caret-left", "Back", Act::Close), &[("list-checks", "Select", Act::Select(true))]),
        }
        let listed = self.listed(starred);
        if listed.is_empty() {
            return s.empty("star", "No starred pages yet. Draw a star on a page to keep it here.");
        }
        let (across, down, place, small) = self.grid();
        let room = (across * down) as usize;
        let first = from(first, room, listed.len());
        for (i, &page) in listed.iter().skip(first).take(room).enumerate() {
            let (column, row) = (i as i32 % across, i as i32 / across);
            let (left, top) = (place.0 * column + (place.0 - small.0) / 2, BAR + 40 + place.1 * row);
            s.pictures.push((page, None, Place::new(left, top, small.0, small.1)));
            // The open page, or while pages are marked the marked ones, have a heavy frame.
            let on = if marking { chosen.contains(&page) } else { page == self.book.page && !link };
            let thick = if on { EDGE + 3 } else { RULE };
            s.c.frame(Place::new(left - thick, top - thick, small.0 + 2 * thick, small.1 + 2 * thick), thick, BLACK);
            s.c.label(Place::new(left, top + small.1 + 12, small.0, 44), &(page + 1).to_string(), if on { HEAD } else { SMALL }, BLACK, Align::Centre);
            if marking {
                // A box to tick at the corner; this part is white under the small picture.
                let tick = Place::new(left + small.0 - 64, top + 12, 52, 52);
                s.c.round(tick, 10, if on { BLACK } else { WHITE });
                s.c.ring(tick, 10, 4, BLACK);
                if on {
                    s.c.icon(tick, "check", 40, WHITE);
                }
            }
            let act = if link { Act::LinkTo(page) } else if marking { Act::Mark(page) } else { Act::Go(page) };
            s.spot(Place::new(place.0 * column, top - 20, place.0, place.1), &format!("Page {}", page + 1), act);
        }
        let plain = !starred && !link;
        s.pager((0, height - PAGER - if plain { STRIP } else { 0 }, width), first, room, listed.len());
        if !plain {
            return;
        }
        // What can be done with the open page, or with the marked ones.
        s.c.fill(Place::new(0, height - STRIP, width, RULE), BLACK);
        s.foot = STRIP;
        let (some, can) = (!chosen.is_empty(), |can: bool, act: Act| if can { act } else { Act::None });
        let mut tools = vec![
            ("columns-plus-left", "Add before", Act::Insert(false)),
            ("columns-plus-right", "Add after", Act::Insert(true)),
            ("copy", "Copy", can(some, Act::CopyPage)),
            ("clipboard", "Paste", can(!self.page_clip.is_empty(), Act::PastePage)),
            ("arrow-left", "Move left", can(some, Act::Shift(false))),
            ("arrow-right", "Move right", can(some, Act::Shift(true))),
            ("trash", "Delete", can(some && self.book.pages.len() > 1, Act::DeletePage)),
        ];
        // Adding and pasting are about the open page, not about marked ones.
        if marking {
            tools.retain(|(_, word, _)| !["Add before", "Add after", "Paste"].contains(word));
        }
        let w = (tools.len() as i32 * 200).min(width);
        s.tools(Place::new((width - w) / 2, height - STRIP + RULE, w, STRIP - RULE), &tools);
    }

    /// A line to type into and the keys, with what is asked for as the screen's name.
    fn typing_screen(&self, s: &mut Screen, ask: &Ask) {
        let (done, mut under) = (if matches!(ask, Ask::Unlock(_)) { "Open" } else { "Done" }, self.said.clone());
        s.bar(ask.prompt(), ("x", "Cancel", Act::Close), &[("check", done, Act::Done)]);
        let (line, keys) = self.typing();
        self.field.draw(&mut s.c, line, true);
        // What a password is asked for; and why what was typed will not do.
        if let (Ask::Unlock(path), true) = (ask, under.is_empty()) {
            under = format!("“{}” is locked. Type the password that locks files in the Supernote software.", stem(path));
        }
        if !under.is_empty() {
            kit::note(&mut s.c, line.y + line.h, &under);
            s.spot(Place::new(line.x, line.y + line.h, 0, 0), &under, Act::None);
        }
        self.keyboard.draw(&mut s.c, keys);
    }

    /// The notebooks and folders of a folder, to open one or do something with it; or to pick
    /// the notebook a link goes to; or the folder one is moved to.
    fn files(&self, s: &mut Screen, first: usize) {
        let (width, height) = (s.c.width(), s.c.height());
        let (top, link, entries) = (self.folder == self.root, self.mode == Mode::Link, list(&self.folder));
        let title = if !top { stem(&self.folder) } else if link { "Link to a notebook".into() } else { "Notebooks".into() };
        let left = match (top, link) {
            (false, _) => ("caret-left", "Up", Act::Folder(self.folder.parent().unwrap_or(&self.root).to_path_buf())),
            (true, true) => ("x", "Cancel", Act::Close),
            (true, false) => ("caret-left", "Back", Act::Close),
        };
        let plain = !link && self.held.is_none();
        let new = [("plus", "New notebook", Act::Ask(Ask::Book)), ("folder-plus", "New folder", Act::Ask(Ask::Folder))];
        s.bar(&title, left, if link { &[] } else if plain { &new } else { &new[1..] });
        let room = self.room(&Sheet::Files);
        let first = from(first, room, entries.len());
        let mut y = BAR;
        for entry in entries.iter().skip(first).take(room) {
            let (row, more) = (Place::new(0, y, width, ROW), 2 * MARGIN + ICON);
            let (path, icon, act) = match entry {
                Entry::Folder(name) => (self.folder.join(name), "folder", Act::Folder(self.folder.join(name))),
                Entry::File(name) => (self.folder.join(name), "notebook", if self.held.is_some() { Act::None } else { Act::File(self.folder.join(name)) }),
            };
            let icon = if lock::locked(&path) { "lock" } else { icon };
            let (name, folder) = (stem(&path), matches!(entry, Entry::Folder(_)));
            let value = if self.is_open(&path) { "Open" } else { "" };
            let tail = if plain { Tail::Icon("dots-three") } else if folder { Tail::Go } else { Tail::None };
            // While a notebook is being moved only folders lead somewhere.
            kit::row(&mut s.c, row, &Row { icon, label: &name, value, tail, off: self.held.is_some() && !folder, ..Row::default() });
            s.spot(Place::new(0, y, width - if plain { more } else { 0 }, ROW), &name, act);
            if plain {
                s.spot(Place::new(width - more, y, more, ROW), &format!("More for {name}"), Act::More(path));
            }
            y += ROW;
        }
        if entries.is_empty() {
            s.empty("notebook", "Nothing in this folder yet");
        }
        let foot = !plain;
        s.pager((0, height - PAGER - if foot { STRIP } else { 0 }, width), first, room, entries.len());
        if !foot {
            return;
        }
        // At the foot: what is being done, and for a move the buttons that end it.
        s.c.fill(Place::new(0, height - STRIP, width, RULE), BLACK);
        s.foot = STRIP;
        let line = Place::new(MARGIN, height - STRIP + RULE, width - 2 * MARGIN, STRIP - RULE);
        match &self.held {
            Some(held) => {
                let (cancel, here) = (Place::new(width - MARGIN - 2 * 330 - 28, line.y + 21, 330, 112), Place::new(width - MARGIN - 330, line.y + 21, 330, 112));
                s.c.label(Place::new(line.x, line.y, cancel.x - line.x - 28, line.h), &format!("Moving “{}”", stem(held)), BODY, BLACK, Align::Left);
                kit::button(&mut s.c, cancel, "Cancel", Look::Plain);
                kit::button(&mut s.c, here, "Move here", Look::Main);
                s.spot(cancel, "Cancel", Act::Hold(None));
                s.spot(here, "Move here", Act::Here);
            }
            None => s.c.label(line, "Tap the notebook the link goes to.", BODY, BLACK, Align::Left),
        }
    }

    /// What can be done with one notebook or folder of the list: a small menu in the middle.
    fn more(&self, s: &mut Screen, path: &Path) {
        let (width, height) = (s.c.width(), s.c.height());
        let (folder, open) = (path.is_dir(), self.is_open(path) || self.file.starts_with(path));
        // The open notebook stays where it is being written to; so does a folder it is in.
        let can = |can: bool, act: Act| if can { act } else { Act::None };
        let mut rows = vec![
            ("copy", "Copy", Act::CopyFile(path.to_path_buf())),
            ("folder", "Move", can(!open, Act::Hold(Some(path.to_path_buf())))),
            ("pencil-simple", "Rename", can(!(folder && open), Act::Ask(Ask::Rename(path.to_path_buf())))),
            ("trash", "Delete", can(!open, Act::Remove(path.to_path_buf()))),
        ];
        // shortcut: a folder is not copied or moved, as before; when somebody keeps many notebooks in folders.
        if folder {
            rows.drain(..2);
        }
        let w = 760.min(width - 2 * GAP);
        let h = EDGE + HEADING + rows.len() as i32 * ROW + EDGE + 12;
        let place = Place::new((width - w) / 2, (height - h) * 2 / 5, w, h);
        kit::panel(&mut s.c, place);
        s.spot(place, "", Act::None);
        let (x, w) = (place.x + EDGE, place.w - 2 * EDGE);
        let mut y = s.heading(x, place.y, w, &stem(path));
        for (n, (icon, label, act)) in rows.iter().enumerate() {
            s.row(Place::new(x, y, w, ROW), &Row { icon, label, off: *act == Act::None, ..Row::default() }, act.clone(), n + 1 == rows.len());
            y += ROW;
        }
    }

    /// The titles of the notebook, each as it is written, with its page.
    fn titles(&self, s: &mut Screen, first: usize) {
        let (width, height) = (s.c.width(), s.c.height());
        s.bar("Titles", ("caret-left", "Back", Act::Close), &[]);
        let title = |mark: &&Mark| matches!(mark.what, What::Title(_));
        let titles: Vec<(usize, Rect)> = self.book.pages.iter().enumerate().flat_map(|(i, page)| page.marks.iter().filter(title).map(move |mark| (i, mark.area))).collect();
        if titles.is_empty() {
            return s.empty("text-h", "No titles yet. Circle a line with the lasso, then Title.");
        }
        let room = self.room(&Sheet::Titles);
        let first = from(first, room, titles.len());
        for (n, &(page, area)) in titles.iter().skip(first).take(room).enumerate() {
            let row = Place::new(0, BAR + n as i32 * ROW, width, ROW);
            let value = format!("Page {}", page + 1);
            s.row(row, &Row { value: &value, tail: Tail::Go, ..Row::default() }, Act::Go(page), false);
            s.spots.last_mut().unwrap().label = value;
            // With a little of what is around it, so that a frame or a line under it shows.
            s.pictures.push((page, Some((area.0 - 20, area.1 - 14, area.2 + 20, area.3 + 14)), Place::new(MARGIN, row.y + 14, width - 2 * MARGIN - 300, ROW - 28)));
        }
        s.pager((0, height - PAGER, width), first, room, titles.len());
    }

    /// What a search found, or the keywords of the notebook: a tap goes to the page.
    fn found(&self, s: &mut Screen, first: usize) {
        let (width, height) = (s.c.width(), s.c.height());
        let again = [("magnifying-glass", "Search", Act::Ask(Ask::Search))];
        match &self.searched {
            Some(_) => s.bar("Search", ("caret-left", "Back", Act::Close), &again),
            None => s.bar("Keywords", ("caret-left", "Back", Act::Close), &[]),
        }
        if self.found.is_empty() {
            return match &self.searched {
                Some(words) => s.empty("magnifying-glass", &format!("Nothing found for “{}”{}", SMALL.fit(words, width / 3), if self.looking { " yet. Handwriting is still being read." } else { "" })),
                None => s.empty("tag", "No keywords yet. Circle a word with the lasso, then Keyword."),
            };
        }
        let heading = match (&self.searched, self.found.len()) {
            (Some(words), _) => format!("{} found for “{}”{}", self.found.len(), HEAD.fit(words, width / 3), if self.looking { ", still reading" } else { "" }),
            (None, 1) => "1 keyword".to_string(),
            (None, n) => format!("{n} keywords"),
        };
        let top = kit::heading(&mut s.c, BAR, &heading);
        let room = self.room(&Sheet::Found);
        let first = from(first, room, self.found.len());
        for (n, (label, value, act)) in self.found.iter().skip(first).take(room).enumerate() {
            let icon = if matches!(act, Act::File(_)) { "notebook" } else { "" };
            s.row(Place::new(0, top + n as i32 * ROW, width, ROW), &Row { icon, label, value, tail: Tail::Go, ..Row::default() }, act.clone(), false);
        }
        s.pager((0, height - PAGER, width), first, room, self.found.len());
    }
}
