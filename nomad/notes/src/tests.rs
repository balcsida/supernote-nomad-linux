// SPDX-License-Identifier: Apache-2.0
//! The program as its user meets it, without a screen: taps, strokes and swipes go in as
//! calls, and the tests look at the notebook and at the picture.
//!
//! To see the pictures, run the tests with NOTES_SHOTS set to a folder: each test leaves
//! `NAME.ppm` files there (`ffmpeg -i NAME.ppm NAME.png` makes them easy to look at).

use crate::{
    app::{letters, load, paint, turn, Act, App, Nib, Rubber, Sheet, Side, Spot, Tool, View, BAR, PAGE, PANEL, SIDES},
    book::{Book, Mark, Pen, Point, Stroke, Target, What},
    canvas::{Canvas, BLACK, WHITE},
    ink,
};
use std::{env, fs, path::{Path, PathBuf}};
use ui::{strips::Does, Key, Rect};

/// A folder of its own for a test, empty.
fn folder(test: &str) -> PathBuf {
    let folder = env::temp_dir().join(format!("notes-test-{}-{test}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// The program with a new notebook in `folder`, the screen upright.
fn app(folder: &PathBuf) -> App {
    let (file, book, note) = load(folder.join("test.notes")).unwrap();
    let mut app = App::new(file, book, note);
    app.now = 10_000;
    app.turned(1);
    app.resize(PAGE.0, PAGE.1);
    app.frame();
    app
}

fn shot(app: &mut App, name: &str) {
    app.frame();
    let Some(folder) = env::var_os("NOTES_SHOTS") else { return };
    let mut file = format!("P6 {} {} 255\n", app.canvas.width, app.canvas.height).into_bytes();
    file.extend(app.canvas.pixels.iter().flat_map(|pixel| [*pixel as u8; 3]));
    fs::write(PathBuf::from(folder).join(format!("{name}.ppm")), file).unwrap();
}

/// Where a place of the page is in the window.
fn window(app: &App, at: Point) -> Point {
    turn(at, PAGE, 5 - app.turns)
}

/// A stroke of the pen through places of the page, 5 ms from one to the next.
fn pen(app: &mut App, points: &[Point]) {
    app.pen_near(true);
    app.pen_move(window(app, points[0]), points[0]);
    app.pen_down(false);
    for &at in &points[1..] {
        app.now += 5;
        app.pen_move(window(app, at), at);
    }
    lift(app);
}

fn lift(app: &mut App) {
    app.pen_up();
    app.pen_near(false);
    app.now += 1000;
    app.frame();
}

/// A tap of the pen on a place of the window.
fn tap(app: &mut App, at: Point) {
    app.pen_near(true);
    app.pen_move(at, turn(at, app.window(), app.turns + 3));
    app.pen_down(false);
    lift(app);
}

/// The middle of what is called `label` among the things on the screen that answer a touch.
fn find(app: &mut App, label: &str) -> Point {
    match app.spots().iter().find(|spot| spot.label == label) {
        Some(spot) => (spot.rect.x + spot.rect.w / 2, spot.rect.y + spot.rect.h / 2),
        None => panic!("no {label:?} among {:?}", app.spots().iter().map(|spot| &spot.label).collect::<Vec<_>>()),
    }
}

fn press(app: &mut App, label: &str) {
    let at = find(app, label);
    tap(app, at);
}

/// What is on the screen under its bar, by name: the rows of a panel or a list, the things
/// to do at the foot, what was said.
fn labels(app: &mut App) -> Vec<String> {
    app.spots().iter().filter(|spot| spot.rect.y >= BAR && !spot.label.is_empty()).map(|spot| spot.label.clone()).collect()
}

/// Whether something called `label` is on the screen: a button, a row, the title of the bar.
fn has(app: &mut App, label: &str) -> bool {
    app.spots().iter().any(|spot| spot.label == label)
}

/// A place beside every panel, to tap it away.
const AWAY: Point = (120, 1600);

/// A tap of the pen on a key of the keyboard that is shown.
fn key(app: &mut App, key: Key) {
    let keys = app.typing().1;
    let mut places = (keys.y..keys.y + keys.h).step_by(20).flat_map(|y| (0..keys.w).step_by(20).map(move |x| (x, y)));
    let at = places.find(|&at| app.keyboard.clone().touch(keys, at) == Some(key)).unwrap_or_else(|| panic!("no key {key:?}"));
    tap(app, at);
}

fn typed(app: &mut App, text: &str) {
    text.chars().for_each(|letter| key(app, Key::Char(letter)));
}

/// The buttons of the bar with the screen upright, by the middle of each (see `the_bar`).
const CLOSE: Point = (70, 65);
const PEN: [Point; 3] = [(210, 65), (350, 65), (490, 65)];
const ERASER: Point = (630, 65);
const LASSO: Point = (770, 65);
const UNDO: Point = (910, 65);
const REDO: Point = (1050, 65);
const NUMBER: Point = (1190, 65);
const MENU: Point = (PAGE.0 - 72, 65);

/// A page on or back, as a swipe along a side strip does it; the bar has no buttons for it.
fn on(app: &mut App) {
    app.strip(Does::Next);
}

fn back(app: &mut App) {
    app.strip(Does::Previous);
}

/// The picture is what drawing everything anew gives.
fn settled(app: &mut App) -> bool {
    app.frame();
    let mut anew = Canvas::new(app.canvas.width, app.canvas.height);
    let _ = app.render(&mut anew);
    let off: Vec<_> = (0..anew.pixels.len()).filter(|&i| anew.pixels[i] != app.canvas.pixels[i]).map(|i| (i as i32 % anew.width, i as i32 / anew.width)).collect();
    assert!(off.is_empty(), "{} pixels differ, from {:?} to {:?}", off.len(), off.first(), off.last());
    true
}

fn strokes(app: &App) -> Vec<Stroke> {
    app.book.open().strokes().iter().map(|stroke| (**stroke).clone()).collect()
}

fn black(app: &App, at: Point) -> bool {
    app.canvas.get(at.0, at.1) == BLACK
}

/// A line around the square from `a` to `b` on the page, as the lasso draws it.
fn around(a: Point, b: Point) -> Vec<Point> {
    let corners = [a, (b.0, a.1), b, (a.0, b.1), a];
    corners.windows(2).flat_map(|side| (0..20).map(move |i| (side[0].0 + (side[1].0 - side[0].0) * i / 20, side[0].1 + (side[1].1 - side[0].1) * i / 20))).collect()
}

#[test]
fn turns() {
    // The page's top left is the panel's bottom left, and four quarters are none.
    assert_eq!((turn((0, 0), PAGE, 1), turn((1403, 0), PAGE, 1), turn((7, 9), PAGE, 4)), ((0, 1403), (0, 0), (7, 9)));
    for quarters in 0..4 {
        let window = if quarters % 2 == 1 { PAGE } else { PANEL };
        // Window to page and back, by way of the panel.
        let at = (100, 300);
        assert_eq!(turn(turn(at, window, quarters + 3), PAGE, 5 - quarters), at);
        assert_eq!(turn(turn(at, window, quarters), PANEL, 3), turn(at, window, quarters + 3));
    }
    // A line drawn on the page and then turned is the line between the turned ends: the app
    // draws in the window what the driver draws on the panel.
    for (a, b, width) in [((10, 20), (300, 170), 3), ((50, 400), (60, 30), 5), ((700, 700), (701, 900), 9)] {
        let (mut turned, mut drawn) = (Vec::new(), Vec::new());
        ink::segment(a, b, width, |x, y| turned.push(turn((x, y), PAGE, 1)));
        ink::segment(turn(a, PAGE, 1), turn(b, PAGE, 1), width, |x, y| drawn.push((x, y)));
        turned.sort();
        drawn.sort();
        assert_eq!(turned, drawn);
    }
}

#[test]
fn a_hovering_pen_changes_nothing() {
    let folder = folder("hover");
    let mut app = app(&folder);
    pen(&mut app, &[(300, 500), (600, 520)]);
    let before = app.canvas.pixels.clone();
    app.ink_due = false;
    // Over the page, the buttons, and with every tool.
    for tool in [Tool::Pen(0), Tool::Eraser, Tool::Lasso] {
        app.tool = tool;
        app.pen_near(true);
        for at in [(300, 500), (450, 510), (600, 520), (55, 55), (825, 55), (700, 1800)] {
            app.now += 5;
            app.pen_pressure(0);
            app.pen_move(at, at);
            assert_eq!(app.frame(), None);
        }
        app.pen_up();
        app.pen_near(false);
        assert_eq!(app.frame(), None);
    }
    assert!(app.canvas.pixels == before && !app.ink_due && strokes(&app).len() == 1);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn writing() {
    let folder = folder("writing");
    let mut app = app(&folder);
    // Upright, the pen writes by itself below the buttons: on the panel, which lies on its
    // side, that is all but a strip at the left. The middle pen is 5 wide.
    assert_eq!(app.ink_request(), [BAR as u16, 0, 1872, 1404, 5, 0]);
    app.pen_near(true);
    app.pen_move((300, 500), (300, 500));
    app.pen_down(false);
    app.pen_move((400, 520), (400, 520));
    // Only the stroke's own part of the picture goes out while it is written.
    let damage = app.frame().unwrap();
    assert!(damage.0 >= 290 && damage.1 >= 490 && damage.2 <= 411 && damage.3 <= 531, "{damage:?}");
    assert!(app.writing() && black(&app, (350, 510)));
    lift(&mut app);
    assert_eq!(strokes(&app), [Stroke { width: 5, points: vec![(300, 500), (400, 520)], ..Stroke::default() }]);
    assert!(settled(&mut app));
    // It is in the file, which reads back the same.
    let kept = Book::from_text(&fs::read_to_string(&app.file).unwrap()).unwrap();
    assert_eq!(kept.pages, app.book.pages);
    // Undo and redo, by their buttons.
    tap(&mut app, UNDO);
    assert!(strokes(&app).is_empty() && !black(&app, (350, 510)));
    tap(&mut app, REDO);
    assert!(strokes(&app).len() == 1 && black(&app, (350, 510)) && settled(&mut app));
    // And by the side strips, as they are set.
    app.strip(Does::Undo);
    assert!(strokes(&app).is_empty() && settled(&mut app) && !black(&app, (350, 510)));
    app.strip(Does::Redo);
    assert!(strokes(&app).len() == 1 && settled(&mut app) && black(&app, (350, 510)));
    app.strip(Does::Menu);
    assert!(has(&mut app, "Add page"));
    // Over the menu undo does nothing; its own swipe shuts it; the refresh is the window's.
    app.strip(Does::Undo);
    assert!(strokes(&app).len() == 1 && has(&mut app, "Add page"));
    app.strip(Does::Menu);
    app.strip(Does::Refresh);
    assert!(!has(&mut app, "Add page") && strokes(&app).len() == 1 && settled(&mut app));
    // Not in the middle of a line.
    app.pen_move((300, 700), (300, 700));
    app.pen_down(false);
    app.pen_move((400, 720), (400, 720));
    app.strip(Does::Undo);
    lift(&mut app);
    assert_eq!(strokes(&app).len(), 2);
    app.strip(Does::Undo);
    assert_eq!(strokes(&app).len(), 1);
    // A stroke that starts on the buttons presses one and writes nothing.
    pen(&mut app, &[PEN[0], (60, 300)]);
    assert_eq!((strokes(&app).len(), app.tool), (1, Tool::Pen(0)));
    assert_eq!(app.ink_request()[4], 3);
    shot(&mut app, "writing");
    fs::remove_dir_all(folder).unwrap();
}

/// A line of the plain pen is on the picture what the screen driver's own ink is on the panel,
/// dot for dot, and nothing else changes: the panel has nothing to draw twice.
#[test]
fn a_line_is_the_drivers_ink() {
    let folder = folder("ink");
    let mut app = app(&folder);
    let before = app.canvas.pixels.clone();
    // The pen's way over the panel: slanted, back on itself, slow, and onto the buttons.
    let corners = [(600, 700), (1500, 705), (1503, 300), (900, 311), (905, 313), (300, 1000), (60, 1020)];
    let way: Vec<Point> = corners
        .windows(2)
        .flat_map(|leg| (0..40).map(move |i| (leg[0].0 + (leg[1].0 - leg[0].0) * i / 40, leg[0].1 + (leg[1].1 - leg[0].1) * i / 40)))
        .collect();
    // The driver's side, as `Panel::pen` in ebc_rs has it: every sample's segment, inside the
    // rectangle of the request.
    let [left, top, right, bottom, width, _] = app.ink_request().map(i32::from);
    let mut ink = vec![false; (PANEL.0 * PANEL.1) as usize];
    for (i, &to) in way.iter().enumerate() {
        ink::segment(way[i.saturating_sub(1)], to, width, |x, y| {
            if (left..right).contains(&x) && (top..bottom).contains(&y) {
                ink[(y * PANEL.0 + x) as usize] = true;
            }
        });
    }
    // The program's side: the same samples, as the compositor hands them on.
    let page: Vec<Point> = way.iter().map(|&at| turn(at, PANEL, 3)).collect();
    app.pen_near(true);
    app.pen_move(window(&app, page[0]), page[0]);
    app.pen_down(false);
    for &at in &page[1..] {
        app.now += 5;
        app.pen_move(window(&app, at), at);
        // No picture goes out meanwhile, see `show`.
        assert!(app.inked());
    }
    app.pen_up();
    app.pen_near(false);
    // One picture then, of the line's part; none after it.
    let (damage, (w, h)) = (app.frame().unwrap(), app.window());
    let (xs, ys) = (page.iter().map(|at| window(&app, *at).0), page.iter().map(|at| window(&app, *at).1));
    assert!(damage.0 >= xs.clone().min().unwrap() - 6 && damage.2 <= xs.max().unwrap() + 7, "{damage:?}");
    assert!(damage.1 >= (ys.clone().min().unwrap() - 6).max(0) && damage.3 <= ys.max().unwrap() + 7, "{damage:?}");
    app.now += 1000;
    assert!(!app.inked() && app.frame().is_none());
    let wanted = |i: i32| {
        let on = turn((i % w, i / w), (w, h), app.turns);
        if ink[(on.1 * PANEL.0 + on.0) as usize] { BLACK } else { before[i as usize] }
    };
    let off: Vec<_> = (0..w * h).filter(|&i| app.canvas.pixels[i as usize] != wanted(i)).map(|i| (i % w, i / w)).collect();
    assert!(off.is_empty(), "{} pixels differ, from {:?} to {:?}", off.len(), off.first(), off.last());
    assert_eq!(ink.iter().filter(|&&dot| dot).count(), app.canvas.pixels.iter().zip(&before).filter(|(now, before)| now != before).count());

    // A pen whose line the driver only sketches shows its own picture as it goes.
    tap(&mut app, PEN[1]);
    press(&mut app, "Ink");
    tap(&mut app, AWAY);
    app.pen_near(true);
    app.pen_move((300, 500), (300, 500));
    app.pen_down(false);
    app.pen_move((400, 520), (400, 520));
    assert!(app.writing() && !app.inked() && app.frame().is_some());
    lift(&mut app);
    fs::remove_dir_all(folder).unwrap();
}

/// What goes from the page while it stays open is to be cleaned from the screen, and no more
/// than its part of it; ink that is only added and a page that is turned ask for nothing.
#[test]
fn what_goes_is_cleaned() {
    type Part = (i32, i32, i32, i32);
    let holds = |outer: Part, inner: Part| outer.0 <= inner.0 && outer.1 <= inner.1 && outer.2 >= inner.2 && outer.3 >= inner.3;
    let wide = |part: Part, by: i32| (part.0 - by, part.1 - by, part.2 + by, part.3 + by);
    let folder = folder("cleaning");
    let mut app = app(&folder);
    // Two lines, 5 wide. Writing asks for nothing.
    let (upper, lower) = ((198, 398, 603, 403), (198, 898, 603, 903));
    pen(&mut app, &[(200, 400), (400, 400), (600, 400)]);
    pen(&mut app, &[(200, 900), (600, 900)]);
    assert_eq!((app.gone, app.clean_request()), (None, None));
    // Taken back, a line leaves its own place to clean, with a little around it. On the panel,
    // which lies on its side, that is counted as where the pen writes is: the page's top is
    // the panel's left. It is asked once.
    tap(&mut app, UNDO);
    assert_eq!(app.gone, Some(wide(lower, 8)));
    assert_eq!((app.clean_request(), app.clean_request(), app.ink_request()[0]), (Some([890, 793, 911, 1214]), None, BAR as u16));
    // Brought back, it is ink on white again.
    tap(&mut app, REDO);
    assert_eq!(app.gone, None);
    // Rubbed out, a line leaves its place, not the page.
    tap(&mut app, ERASER);
    pen(&mut app, &[(300, 380), (300, 420)]);
    assert_eq!((strokes(&app).len(), app.gone.take()), (1, Some(wide(upper, 8))));
    tap(&mut app, UNDO);
    assert_eq!(app.gone, None);
    // The lasso: its own line goes when it holds something. Moved, what it holds leaves the
    // place it was at, with its frame and the knob over it; nothing above that is asked for.
    tap(&mut app, LASSO);
    pen(&mut app, &around((150, 850), (650, 950)));
    assert!(app.gone.take().is_some_and(|gone| holds(gone, (150, 850, 651, 951)) && holds((140, 840, 661, 961), gone)));
    pen(&mut app, &[(400, 900), (420, 1000), (440, 1100)]);
    let gone = app.gone.take().unwrap();
    assert!(strokes(&app)[1].points[0] == (240, 1100) && holds(gone, (198, 813, 617, 917)) && gone.1 >= 800, "{gone:?}");
    // Let go of: the frame around the new place, and the row of things to do at the foot.
    tap(&mut app, AWAY);
    let gone = app.gone.take().unwrap();
    assert!(holds(gone, (238, 1098, 643, 1103)) && gone.1 >= 1000 && gone.3 > 1800, "{gone:?}");
    // A panel takes the ink it lies on from the screen: here both lines. Put away, it leaves
    // the place it covered.
    tap(&mut app, PEN[1]);
    tap(&mut app, MENU);
    let panel = app.spots().iter().find(|spot| spot.label.is_empty()).map(|spot| (spot.rect.x, spot.rect.y, spot.rect.x + spot.rect.w, spot.rect.y + spot.rect.h)).unwrap();
    assert!(has(&mut app, "Add page") && panel.0 > 0 && panel.1 > BAR && panel.3 < AWAY.1, "{panel:?}");
    assert_eq!(app.gone.take(), Some((190, 390, 651, 1111)));
    tap(&mut app, AWAY);
    assert!(!has(&mut app, "Add page"));
    assert_eq!(app.gone.take(), Some(wide(panel, 8)));
    // So does a question, of the place in the middle that it had. A new page, a turned one,
    // a screen of its own and the way back from it ask for nothing.
    tap(&mut app, MENU);
    app.gone = None;
    press(&mut app, "Add page");
    assert_eq!((app.gone, app.book.page), (None, 1));
    press(&mut app, "Delete page");
    assert_eq!(app.gone.take(), Some(wide(panel, 8)));
    press(&mut app, "Cancel");
    assert!(app.gone.take().is_some_and(|gone| gone.0 > 100 && gone.2 < PAGE.0 - 100 && gone.1 > 400 && gone.3 < PAGE.1 - 400));
    back(&mut app);
    on(&mut app);
    tap(&mut app, MENU);
    press(&mut app, "Titles");
    press(&mut app, "Back");
    assert_eq!((app.gone, app.book.page, has(&mut app, "Menu")), (None, 1, true));
    // With the screen on its side the window is the panel. Taking the new page back leaves
    // nothing; the move, the place the line was moved to; and the line itself, taken back
    // here as it was upright, is the same part of the panel.
    back(&mut app);
    app.turned(0);
    app.resize(PANEL.0, PANEL.1);
    app.frame();
    press(&mut app, "Undo");
    assert_eq!((app.book.pages.len(), app.gone), (1, None));
    press(&mut app, "Undo");
    assert_eq!((strokes(&app)[1].points[0], app.gone.take()), ((200, 900), Some((1090, 753, 1111, 1174))));
    press(&mut app, "Undo");
    assert_eq!((strokes(&app).len(), app.gone, app.clean_request()), (1, Some((890, 793, 911, 1214)), Some([890, 793, 911, 1214])));
    // The pen's other end, rubbing a bit out of the line that is left: that bit, as far as the
    // eraser reaches (20) and little more. The bar, sent to another edge: the strip it stood on.
    app.rubber = Rubber::Part;
    app.pen_near(true);
    app.pen_move(window(&app, (400, 400)), (400, 400));
    app.pen_down(true);
    lift(&mut app);
    let gone = app.gone.take().unwrap();
    assert!(strokes(&app).len() == 2 && holds(gone, (398, 990, 403, 1017)) && holds((385, 965, 416, 1042), gone), "{gone:?}");
    app.act(Act::Side(Side::Bottom));
    app.frame();
    assert!(app.gone.is_some_and(|gone| (gone.0, gone.2, gone.3) == (0, PANEL.0, BAR + 8) && gone.1 < BAR / 2), "{:?}", app.gone);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn pens() {
    let folder = folder("pens");
    let mut app = app(&folder);
    // A second tap on the pen that is picked shows how it is set; no ink from the driver then.
    tap(&mut app, PEN[1]);
    assert_eq!(labels(&mut app)[..5], ["Fine", "Ink", "Marker", "Nib", "0.1"]);
    assert_eq!(app.ink_request()[4], 0);
    shot(&mut app, "pen-sheet");
    press(&mut app, "Ink");
    press(&mut app, "0.75");
    assert_eq!((app.nibs[1].pen, app.nibs[1].width, app.nibs[0].pen), (Pen::Ink, 9, Pen::Fine));
    // A tap beside the sheet puts it away. The driver draws the thinnest the pen gets.
    tap(&mut app, AWAY);
    assert!(labels(&mut app).is_empty() && strokes(&app).is_empty());
    assert_eq!(app.ink_request()[4], 3);
    // Pressed harder, the line gets wider.
    app.pen_near(true);
    app.pen_move((200, 400), (200, 400));
    app.pen_down(false);
    for i in 1..=10 {
        app.pen_pressure(6000 * i);
        app.pen_move((200 + 20 * i as i32, 400), (200 + 20 * i as i32, 400));
    }
    lift(&mut app);
    let ink = &strokes(&app)[0];
    assert_eq!((ink.pen, ink.width, ink.widths.len(), ink.widths[0], ink.widths[10]), (Pen::Ink, 9, 11, 3, 13));
    assert!(ink.widths.windows(2).all(|pair| pair[0] <= pair[1]) && ink.widths.iter().all(|width| width % 2 == 1));
    assert!(black(&app, (390, 406)) && !black(&app, (215, 404)) && settled(&mut app));

    // The nib: thin up and to the right, wide down and to the right.
    tap(&mut app, PEN[2]);
    tap(&mut app, PEN[2]);
    press(&mut app, "Nib");
    tap(&mut app, PEN[2]);
    assert_eq!((app.nibs[2].pen, app.ink_request()[4]), (Pen::Nib, 1));
    pen(&mut app, &(0..=10).map(|i| (300 + 10 * i, 800 - 10 * i)).collect::<Vec<_>>());
    pen(&mut app, &(0..=10).map(|i| (300 + 10 * i, 900 + 10 * i)).collect::<Vec<_>>());
    let nib = strokes(&app);
    assert_eq!((nib[1].widths[5], nib[2].widths[5]), (1, 9));
    assert!(settled(&mut app));

    // A grey marker: three times as wide, the slow way, and it leaves the writing under it.
    tap(&mut app, PEN[0]);
    tap(&mut app, PEN[0]);
    press(&mut app, "Marker");
    press(&mut app, "Light grey");
    press(&mut app, "1.1");
    tap(&mut app, PEN[0]);
    assert_eq!(app.ink_request()[4], 0);
    pen(&mut app, &[(180, 400), (420, 400)]);
    let marker = &strokes(&app)[3];
    assert_eq!((marker.pen, marker.width, marker.grey), (Pen::Marker, 39, 0xcc));
    assert!(black(&app, (390, 406)) && app.canvas.get(390, 415) == 0xcccccc && app.canvas.get(190, 415) == 0xcccccc);
    assert!(settled(&mut app));
    // White ink covers what is there.
    tap(&mut app, PEN[0]);
    press(&mut app, "Fine");
    press(&mut app, "White");
    tap(&mut app, PEN[0]);
    pen(&mut app, &[(390, 380), (390, 430)]);
    assert!(app.canvas.get(390, 406) == WHITE && settled(&mut app));
    shot(&mut app, "pens");
    // All of it is in the file.
    assert_eq!(Book::from_text(&fs::read_to_string(&app.file).unwrap()).unwrap().pages, app.book.pages);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn straight_lines_and_stars() {
    let folder = folder("straight");
    let mut app = app(&folder);
    // A wobbly line with the pen resting a second at its end: straight, and level if it nearly is.
    app.pen_near(true);
    app.pen_move((200, 400), (200, 400));
    app.pen_down(false);
    for i in 1..=20 {
        app.now += 5;
        app.pen_move((200 + 20 * i, 400 + i % 5), (200 + 20 * i, 400 + i % 5));
    }
    app.now += 1100;
    lift(&mut app);
    assert_eq!(strokes(&app)[0].points, [(200, 400), (600, 400)]);
    assert!(settled(&mut app));
    // Without the rest it stays as it was drawn; a slanted one stays slanted.
    pen(&mut app, &[(200, 600), (300, 603), (400, 600)]);
    assert_eq!(strokes(&app)[1].points.len(), 3);
    app.pen_near(true);
    app.pen_move((200, 700), (200, 700));
    app.pen_down(false);
    app.pen_move((300, 760), (300, 760));
    app.pen_move((400, 790), (400, 790));
    app.now += 1100;
    lift(&mut app);
    assert_eq!(strokes(&app)[2].points, [(200, 700), (400, 790)]);

    // A star drawn in one go becomes a tidy one, and the list of pages with stars has its page.
    let corner = |i: i32| {
        let angle = (i as f32 * 144.0 - 90.0).to_radians();
        ((700.0 + 110.0 * angle.cos()) as i32, (1200.0 + 110.0 * angle.sin()) as i32)
    };
    let star: Vec<Point> = (0..5).flat_map(|i| (0..10).map(move |step| (corner(i).0 + (corner(i + 1).0 - corner(i).0) * step / 10, corner(i).1 + (corner(i + 1).1 - corner(i).1) * step / 10 + step % 2))).chain([corner(5)]).collect();
    pen(&mut app, &star);
    let drawn = &strokes(&app)[3];
    assert!(drawn.star && drawn.points.len() == 6 && settled(&mut app));
    on(&mut app);
    pen(&mut app, &[(200, 600), (300, 603)]);
    tap(&mut app, MENU);
    press(&mut app, "Starred pages");
    assert!(has(&mut app, "Starred pages") && labels(&mut app) == ["Page 1"]);
    shot(&mut app, "starred");
    // One small picture, of page 1: a tap opens it.
    press(&mut app, "Page 1");
    assert_eq!((app.book.page, labels(&mut app).len()), (0, 0));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn erasers() {
    let folder = folder("erasers");
    let mut app = app(&folder);
    for y in [400, 500, 600] {
        pen(&mut app, &[(200, y), (400, y), (600, y)]);
    }
    // Whole strokes: one rub over two lines is one step for undo.
    tap(&mut app, ERASER);
    assert_eq!((app.tool, app.rubber, app.ink_request()[4]), (Tool::Eraser, Rubber::Strokes, 0));
    pen(&mut app, &[(300, 380), (300, 450), (300, 520)]);
    assert!(strokes(&app).len() == 1 && !black(&app, (500, 400)) && settled(&mut app));
    tap(&mut app, UNDO);
    assert_eq!(strokes(&app).len(), 3);
    // Rubbing out leaves the rest of the stroke.
    tap(&mut app, ERASER);
    assert_eq!(labels(&mut app), ["Rub out", "Strokes", "Circle", "Small", "Medium", "Large", "Clear this layer"]);
    shot(&mut app, "eraser-sheet");
    press(&mut app, "Rub out");
    press(&mut app, "Large");
    tap(&mut app, ERASER);
    pen(&mut app, &[(300, 350), (300, 400), (300, 450)]);
    assert_eq!(strokes(&app).len(), 4);
    assert!(black(&app, (220, 400)) && !black(&app, (300, 400)) && black(&app, (380, 400)) && black(&app, (300, 500)) && settled(&mut app));
    // A circle with the eraser takes the strokes inside it; a swipe takes those it crosses.
    tap(&mut app, ERASER);
    press(&mut app, "Circle");
    press(&mut app, "Small");
    tap(&mut app, ERASER);
    pen(&mut app, &around((150, 550), (650, 650)));
    assert!(strokes(&app).len() == 3 && !black(&app, (400, 600)) && settled(&mut app));
    pen(&mut app, &[(500, 450), (500, 560)]);
    assert_eq!(strokes(&app).len(), 2);
    // The other end of the pen rubs out whatever tool is picked.
    tap(&mut app, PEN[1]);
    app.pen_near(true);
    app.pen_move((250, 400), (250, 400));
    app.pen_down(true);
    lift(&mut app);
    assert_eq!((strokes(&app).len(), app.tool), (1, Tool::Pen(1)));
    // The whole layer; and all of it back.
    tap(&mut app, ERASER);
    tap(&mut app, ERASER);
    press(&mut app, "Clear this layer");
    assert!(strokes(&app).is_empty() && labels(&mut app).is_empty());
    (0..4).for_each(|_| tap(&mut app, UNDO));
    assert_eq!(strokes(&app).len(), 4);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn lasso() {
    let folder = folder("lasso");
    let mut app = app(&folder);
    for y in [400, 500, 900] {
        pen(&mut app, &[(200, y), (400, y), (600, y)]);
    }
    tap(&mut app, LASSO);
    pen(&mut app, &around((150, 350), (650, 550)));
    // Two lines are held: a frame around them, and what can be done with them at the bottom.
    assert_eq!(labels(&mut app), ["Copy", "Cut", "Delete", "Mirror", "Flip", "Turn", "Title", "Keyword", "Link", "To-do", "Digest"]);
    assert!(black(&app, (198, 400)) && settled(&mut app));
    shot(&mut app, "lasso");
    // Dragged by its inside: both lines move, the third stays.
    pen(&mut app, &[(300, 450), (350, 600), (400, 750)]);
    let moved = strokes(&app);
    assert_eq!((moved[0].points[0], moved[1].points[2], moved[2].points[0]), ((300, 700), (700, 800), (200, 900)));
    assert!(settled(&mut app));
    // By its corner: half the size, from the corner that stays.
    pen(&mut app, &[(703, 803), (500, 750)]);
    let small = strokes(&app);
    let wide = small[0].points[2].0 - small[0].points[0].0;
    assert!((195..=205).contains(&wide) && small[0].points[0].1 < 705 && small[0].width == 1, "{:?}", small[0]);
    // By the knob above it: a quarter turn makes the level lines upright.
    let knob = ((small[0].points[0].0 + small[0].points[2].0) / 2, 697 - 70);
    let middle = (knob.0, (small[0].points[0].1 + small[1].points[0].1) / 2);
    pen(&mut app, &[knob, (middle.0 + (middle.1 - knob.1), middle.1)]);
    let upright = strokes(&app);
    assert!((upright[0].points[0].0 - upright[0].points[2].0).abs() <= 3 && (upright[0].points[2].1 - upright[0].points[0].1 - wide).abs() <= 3, "{:?}", upright[0]);
    assert!(settled(&mut app));
    shot(&mut app, "lasso-turned");
    // Mirror, flip and a quarter turn from the row; undo takes them back.
    let before = strokes(&app);
    press(&mut app, "Mirror");
    assert!(strokes(&app) != before);
    press(&mut app, "Mirror");
    assert!(strokes(&app) == before);
    press(&mut app, "Flip");
    press(&mut app, "Turn");
    (0..2).for_each(|_| tap(&mut app, UNDO));
    assert!(strokes(&app) == before);
    // Copy, to another page: pasted from the lasso's own sheet, and held to be put in place.
    pen(&mut app, &around((100, 300), (1300, 850)));
    press(&mut app, "Copy");
    on(&mut app);
    assert!(app.book.page == 1 && labels(&mut app).is_empty());
    tap(&mut app, LASSO);
    assert!(has(&mut app, "Paste"));
    shot(&mut app, "lasso-sheet");
    press(&mut app, "Paste");
    assert_eq!((strokes(&app).len(), labels(&mut app)[0].as_str()), (2, "Copy"));
    assert_eq!(strokes(&app)[0].points[0], (before[0].points[0].0 + 40, before[0].points[0].1 + 40));
    // Cut takes them away again; a tap outside the frame lets go.
    press(&mut app, "Cut");
    assert!(strokes(&app).is_empty() && labels(&mut app).is_empty());
    tap(&mut app, LASSO);
    press(&mut app, "Paste");
    tap(&mut app, AWAY);
    assert!(labels(&mut app).is_empty() && strokes(&app).len() == 2 && settled(&mut app));
    pen(&mut app, &around((100, 300), (1300, 950)));
    press(&mut app, "Delete");
    assert!(strokes(&app).is_empty());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn pages_and_their_overview() {
    let folder = folder("pages");
    let mut app = app(&folder);
    for page in 0..3 {
        pen(&mut app, &[(200, 400 + 100 * page), (600, 400 + 100 * page)]);
        on(&mut app);
    }
    assert_eq!((app.book.page, app.book.pages.len()), (3, 4));
    back(&mut app);
    // The page number shows the pages as small pictures, with what can be done at the foot;
    // the open one has the heavy frame. The pen writes nothing here.
    tap(&mut app, NUMBER);
    assert!(has(&mut app, "Pages") && has(&mut app, "Select"));
    assert_eq!(labels(&mut app), ["Page 1", "Page 2", "Page 3", "Page 4", "Add before", "Add after", "Copy", "Paste", "Move left", "Move right", "Delete"]);
    assert_eq!(app.ink_request()[4], 0);
    shot(&mut app, "overview");
    // Page 1's line, a fifth of the size, in the first place.
    let (left, top) = ((351 - 280) / 2, BAR + 40);
    assert!(black(&app, (left + 80, top + 80)) && !black(&app, (left + 80, top + 100)));
    assert!(black(&app, (2 * 351 + left - 5, top + 100)) && !black(&app, (351 + left - 5, top + 100)));
    // Only the four greys the panel shows quickly.
    assert!(app.canvas.pixels.iter().all(|pixel| [0, 0x55_5555, 0xaa_aaaa, WHITE].contains(pixel)));
    // Move the open page (3) to the front, copy it, paste the copy after page 1.
    press(&mut app, "Move left");
    press(&mut app, "Move left");
    let ids = |app: &App| app.book.pages.iter().map(|page| page.id).collect::<Vec<_>>();
    assert_eq!((ids(&app), app.book.page), (vec![3, 1, 2, 4], 0));
    press(&mut app, "Copy");
    assert!(labels(&mut app).contains(&"Copied 1 page.".to_string()));
    shot(&mut app, "copied");
    press(&mut app, "Paste");
    assert_eq!((ids(&app), app.book.page, strokes(&app)[0].points[0]), (vec![3, 5, 1, 2, 4], 1, (200, 600)));
    press(&mut app, "Add after");
    press(&mut app, "Add before");
    assert_eq!((ids(&app), app.book.page), (vec![3, 5, 7, 6, 1, 2, 4], 2));
    // Deleting asks first; "Cancel", or a touch beside the question, keeps the page.
    press(&mut app, "Delete");
    assert_eq!(labels(&mut app), ["Cancel", "Delete"]);
    shot(&mut app, "delete-page");
    press(&mut app, "Cancel");
    press(&mut app, "Delete");
    tap(&mut app, (300, 300));
    assert_eq!(ids(&app).len(), 7);
    for _ in 0..2 {
        press(&mut app, "Delete");
        press(&mut app, "Delete");
    }
    assert_eq!((ids(&app), app.book.page), (vec![3, 5, 1, 2, 4], 2));
    // A tap on a small picture opens that page.
    press(&mut app, "Page 2");
    assert_eq!((app.book.page, labels(&mut app).len(), strokes(&app)[0].points[0]), (1, 0, (200, 600)));
    assert!(settled(&mut app));
    // The page number again, and the way back, is back at the page.
    tap(&mut app, NUMBER);
    press(&mut app, "Back");
    assert!(labels(&mut app).is_empty());
    // From the menu, too; and undo takes the new page out again.
    tap(&mut app, MENU);
    assert_eq!(labels(&mut app)[..3], ["Add page", "Add page before", "Add text"]);
    shot(&mut app, "menu");
    press(&mut app, "Add page");
    assert_eq!((ids(&app).len(), app.book.page), (6, 2));
    tap(&mut app, UNDO);
    assert_eq!(ids(&app).len(), 5);
    // From the menu a page is deleted after the same question.
    tap(&mut app, MENU);
    press(&mut app, "Delete page");
    assert!(labels(&mut app) == ["Cancel", "Delete"] && app.ink_request()[4] == 0);
    press(&mut app, "Delete");
    assert_eq!(ids(&app).len(), 4);
    tap(&mut app, UNDO);
    // More pages than a screen of small pictures holds: twelve, then the other two.
    (0..9).for_each(|_| app.act(Act::Insert(true)));
    tap(&mut app, NUMBER);
    assert_eq!((app.book.pages.len(), labels(&mut app)[11].as_str(), has(&mut app, "Page 13")), (14, "Page 12", false));
    shot(&mut app, "overview-many");
    press(&mut app, "Later");
    assert_eq!(labels(&mut app)[..2], ["Page 13", "Page 14"]);
    shot(&mut app, "overview-second");
    press(&mut app, "Page 13");
    assert_eq!(app.book.page, 12);
    // It opens on the screen that has the open page.
    tap(&mut app, NUMBER);
    assert_eq!(labels(&mut app)[0], "Page 13");
    press(&mut app, "Earlier");
    press(&mut app, "Page 1");
    assert_eq!(app.book.page, 0);
    fs::remove_dir_all(folder).unwrap();
}

/// Several pages marked in the small pictures: copied, moved and deleted together.
#[test]
fn several_pages_at_once() {
    let folder = folder("several");
    let mut app = app(&folder);
    (0..5).for_each(|_| app.act(Act::Insert(true)));
    let ids = |app: &App| app.book.pages.iter().map(|page| page.id).collect::<Vec<_>>();
    app.act(Act::Go(0));
    tap(&mut app, NUMBER);
    // Nothing is marked to begin with, and nothing can be done; a tap marks, another unmarks.
    press(&mut app, "Select");
    assert!(has(&mut app, "Select pages") && !has(&mut app, "Paste") && !has(&mut app, "Add after"));
    press(&mut app, "Copy");
    assert!(app.said.is_empty());
    for page in ["Page 2", "Page 4", "Page 5", "Page 5", "Page 5"] {
        press(&mut app, page);
    }
    assert!(has(&mut app, "3 pages selected") && app.book.page == 0);
    shot(&mut app, "overview-select");
    // Each one place on; the open page stays the open one. At the end they stay.
    press(&mut app, "Move right");
    assert_eq!((ids(&app), app.book.page), (vec![1, 3, 2, 6, 4, 5], 0));
    press(&mut app, "Move right");
    press(&mut app, "Move right");
    assert_eq!(ids(&app), [1, 3, 6, 2, 4, 5]);
    (0..5).for_each(|_| press(&mut app, "Move left"));
    assert_eq!(ids(&app), [2, 4, 5, 1, 3, 6]);
    // Copied together, pasted after the open page when marking is done.
    press(&mut app, "Copy");
    assert!(labels(&mut app).contains(&"Copied 3 pages.".to_string()));
    press(&mut app, "Done");
    assert!(has(&mut app, "Pages") && labels(&mut app).contains(&"Paste".to_string()));
    press(&mut app, "Paste");
    assert_eq!((ids(&app), app.book.page), (vec![2, 4, 5, 1, 7, 8, 9, 3, 6], 6));
    // Deleted together, after one question; undo brings them back one by one.
    press(&mut app, "Select");
    press(&mut app, "Page 1");
    press(&mut app, "Page 9");
    press(&mut app, "Delete");
    assert!(app.spots().len() == 2 && has(&mut app, "Cancel"));
    shot(&mut app, "delete-pages");
    // "Cancel" keeps them, and keeps them marked.
    press(&mut app, "Cancel");
    assert!(ids(&app).len() == 9 && has(&mut app, "2 pages selected"));
    press(&mut app, "Delete");
    press(&mut app, "Delete");
    assert!(ids(&app) == [4, 5, 1, 7, 8, 9, 3] && has(&mut app, "Select pages"));
    press(&mut app, "Done");
    press(&mut app, "Back");
    tap(&mut app, UNDO);
    tap(&mut app, UNDO);
    assert_eq!(ids(&app).len(), 9);
    // All of them marked: the last page of a notebook stays.
    tap(&mut app, NUMBER);
    press(&mut app, "Select");
    (1..=9).for_each(|page| press(&mut app, &format!("Page {page}")));
    press(&mut app, "Delete");
    press(&mut app, "Delete");
    assert_eq!(app.book.pages.len(), 1);
    assert_eq!(load(app.file.clone()).unwrap().1.pages, app.book.pages);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn layers_and_paper() {
    let folder = folder("layers");
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    tap(&mut app, MENU);
    press(&mut app, "Layers");
    assert_eq!(labels(&mut app), ["Main", "Paper", "Add layer", "Up", "Down", "Rename", "Delete"]);
    press(&mut app, "Add layer");
    assert_eq!((labels(&mut app)[0].as_str(), app.book.open().layer), ("Layer 1", 1));
    // A name of one's own for it, which the file keeps; undone like everything.
    press(&mut app, "Rename");
    typed(&mut app, " b");
    key(&mut app, Key::Enter);
    assert_eq!(labels(&mut app)[0], "Layer 1 b");
    assert!(fs::read_to_string(&app.file).unwrap().contains("layer + Layer 1 b\n"));
    tap(&mut app, UNDO);
    assert_eq!(app.book.open().layers[1].name, "Layer 1");
    tap(&mut app, MENU);
    press(&mut app, "Layers");
    tap(&mut app, AWAY);
    pen(&mut app, &[(200, 500), (600, 500)]);
    assert!(strokes(&app).len() == 1 && black(&app, (400, 400)) && settled(&mut app));
    // The eraser only reaches the layer that is written on.
    tap(&mut app, ERASER);
    pen(&mut app, &[(400, 380), (400, 420)]);
    assert!(black(&app, (400, 400)));
    // Hide the main layer: its line is gone from the picture, not from the notebook.
    tap(&mut app, MENU);
    press(&mut app, "Layers");
    shot(&mut app, "layers");
    press(&mut app, "Hide Main");
    assert!(has(&mut app, "Show Main"));
    tap(&mut app, AWAY);
    assert!(!black(&app, (400, 400)) && black(&app, (400, 500)) && app.book.open().layers[0].strokes.len() == 1);
    // Picking a layer shows it; the one written on cannot be hidden.
    tap(&mut app, MENU);
    press(&mut app, "Layers");
    press(&mut app, "Main");
    assert!(!app.book.open().layers[0].hidden && app.book.open().layer == 0);
    assert!(!has(&mut app, "Hide Main") && has(&mut app, "Hide Layer 1"));
    app.act(Act::Hide(0));
    assert!(!app.book.open().layers[0].hidden);
    // Up with the layer written on; the other one deleted, after a question.
    press(&mut app, "Up");
    assert_eq!(app.book.open().layers.iter().map(|layer| &layer.name[..]).collect::<Vec<_>>(), ["Layer 1", "Main"]);
    press(&mut app, "Layer 1");
    press(&mut app, "Delete");
    assert_eq!(labels(&mut app), ["Cancel", "Delete"]);
    shot(&mut app, "delete-layer");
    press(&mut app, "Delete");
    assert_eq!((app.book.open().layers.len(), app.book.open().layer), (1, 0));
    tap(&mut app, UNDO);
    assert_eq!(app.book.open().layers.len(), 2);

    // Lines on the paper: of this page, of every page, and hidden with the paper.
    tap(&mut app, MENU);
    press(&mut app, "Paper");
    press(&mut app, "Ruled");
    assert_eq!(app.book.open().template, "ruled");
    shot(&mut app, "paper-sheet");
    tap(&mut app, AWAY);
    assert!(black(&app, (300, 200)) && !black(&app, (301, 200)) && settled(&mut app));
    on(&mut app);
    assert_eq!(app.book.open().template, "ruled");
    tap(&mut app, MENU);
    press(&mut app, "Paper");
    press(&mut app, "Squares");
    assert_eq!((&app.book.pages[0].template[..], &app.book.pages[1].template[..]), ("ruled", "grid"));
    press(&mut app, "Use on every page");
    assert!(app.book.pages.iter().all(|page| page.template == "grid"));
    tap(&mut app, UNDO);
    tap(&mut app, UNDO);
    assert!(app.book.pages.iter().all(|page| page.template == "ruled"));
    tap(&mut app, MENU);
    press(&mut app, "Layers");
    press(&mut app, "Paper");
    tap(&mut app, AWAY);
    assert!(app.book.open().bare && !black(&app, (300, 200)));
    // Paper of one's own: a picture in the folder Templates next to the notebook, here a
    // small one with its left half black, which is made the size of the page.
    fs::create_dir_all(folder.join("Templates")).unwrap();
    let picture: Vec<u8> = (0..4 * 4).map(|at| if at % 4 < 2 { 0 } else { 255 }).collect();
    fs::write(folder.join("Templates/half.png"), crate::export::png(&picture, 4)).unwrap();
    fs::write(folder.join("Templates/not one.png"), "").unwrap();
    tap(&mut app, MENU);
    press(&mut app, "Paper");
    assert!(labels(&mut app).contains(&"half".to_string()) && !labels(&mut app).iter().any(|label| label.starts_with("not")));
    press(&mut app, "half");
    tap(&mut app, AWAY);
    tap(&mut app, MENU);
    press(&mut app, "Layers");
    press(&mut app, "Paper");
    tap(&mut app, AWAY);
    assert!(app.book.open().template == "half.png" && black(&app, (600, 1700)) && !black(&app, (800, 1700)) && settled(&mut app));
    assert!(load(app.file.clone()).unwrap().1.pages == app.book.pages);
    // Every kind of paper draws something, and differently.
    let mut seen = Vec::new();
    for (name, _) in crate::app::TEMPLATES {
        let (mut c, mut book) = (Canvas::new(PAGE.0, PAGE.1), Book::new());
        book.set_template(name, false);
        paint(&mut c, book.open(), None, View { turns: 1, shrink: 1, at: (0, 0) });
        let dots = c.pixels.iter().filter(|&&pixel| pixel == BLACK).count();
        assert!((dots > 0) != name.is_empty() && !seen.contains(&dots), "{name} {dots} {seen:?}");
        seen.push(dots);
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn what_the_lasso_holds_goes_to_the_planner() {
    let folder = folder("planner");
    let mut app = app(&folder);
    on(&mut app);
    pen(&mut app, &[(100, 300), (900, 300)]);
    on(&mut app);
    for y in [400, 500, 900] {
        pen(&mut app, &[(200, y), (400, y), (600, y)]);
    }
    tap(&mut app, LASSO);
    pen(&mut app, &around((150, 350), (650, 550)));
    press(&mut app, "To-do");
    // The two lines and a margin, black on white, and nothing of the page around them.
    let todo = app.plan.take().unwrap();
    let ui::plan::What::Picture(w, h, greys) = &todo.what else { panic!() };
    assert!((440..470).contains(w) && (140..170).contains(h) && greys.len() == w * h, "{w} x {h}");
    let dark = |x: usize, y: usize| greys[y * w + x] == 0;
    assert!(dark(w / 2, 26) && dark(w / 2, h - 27) && !dark(w / 2, h / 2) && !dark(5, 5));
    // The ways of the pen go along, in the picture's pixels: the planner reads them.
    let ways: Vec<Vec<(usize, usize)>> = todo.ink.split('/').map(|way| way.split(' ').map(|at| at.split_once(':').map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).unwrap()).collect()).collect();
    assert!(ways.len() == 2 && ways.iter().flatten().all(|&(x, y)| dark(x, y)), "{}", todo.ink);
    let page = app.book.page;
    assert_eq!((todo.digest, &todo.file, todo.source.as_str()), (false, &app.file, &*format!("{}, page {}", app.file.file_stem().unwrap().to_str().unwrap(), page + 1)));
    press(&mut app, "Digest");
    assert!(matches!(app.plan.take(), Some(digest) if digest.digest && digest.ink.is_empty()));
    // On its side the picture is as the page is held then.
    app.turned(0);
    app.resize(PAGE.1, PAGE.0);
    app.frame();
    press(&mut app, "To-do");
    let lying = app.plan.take().unwrap();
    assert!(matches!(lying.what, ui::plan::What::Picture(a, b, _) if (a, b) == (*h, *w)), "turned");
    shot(&mut app, "lasso-lying");
    // Locked in the Supernote software since it was opened: nothing leaves it.
    fs::write(folder.join(".locked"), "test.note\n").unwrap();
    press(&mut app, "Digest");
    assert!(app.plan.is_none() && app.said.contains("locked"), "{}", app.said);
    // The way back, also after the page went to another place; by its place if it is gone.
    let (name, at) = todo.place.split_once(' ').unwrap();
    app.book.shift(page, 0);
    app.go_to(name, at.parse().unwrap());
    assert_eq!(app.book.page, 0);
    app.go_to("4711", 1);
    assert_eq!(app.book.page, 1);
    app.go_to("Pnowhere", 99);
    assert_eq!(app.book.page, app.book.pages.len() - 1);
    // A page that lies on one of a Supernote notebook is known by that one's name.
    let path = folder.join("pages.note");
    let theirs = four_pages();
    fs::write(&path, theirs.write()).unwrap();
    let open = || {
        let (file, book, note) = load(path.clone()).unwrap();
        App::new(file, book, note)
    };
    let mut app = open();
    app.book.page = 2;
    let place = app.place();
    let id = snformat::get(&theirs.pages[2].fields, "PAGEID").unwrap();
    assert_eq!(place, format!("{id} 2"));
    let mut app = open();
    app.book.shift(2, 0);
    app.go_to(id, 2);
    assert_eq!((app.book.page, app.book.open().paper), (0, Some(2)));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn titles_and_links() {
    let folder = folder("titles");
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    on(&mut app);
    pen(&mut app, &[(200, 700), (500, 700)]);
    // The lasso's Title: a choice of how to set it off, then it is one.
    tap(&mut app, LASSO);
    pen(&mut app, &around((150, 650), (550, 750)));
    press(&mut app, "Title");
    assert_eq!(labels(&mut app), ["Underline", "Frame", "Inverse", "Side bar", "No title"]);
    press(&mut app, "Inverse");
    assert_eq!(app.book.open().marks[0].what, What::Title(2));
    // White on black now.
    assert!(!black(&app, (300, 700)) && black(&app, (300, 692)) && !black(&app, (300, 680)) && labels(&mut app).is_empty() && settled(&mut app));
    back(&mut app);
    // The list of titles shows it with its page; a tap goes there.
    tap(&mut app, MENU);
    press(&mut app, "Titles");
    assert!(has(&mut app, "Titles") && labels(&mut app) == ["Page 2"]);
    shot(&mut app, "titles");
    press(&mut app, "Page 2");
    assert_eq!(app.book.page, 1);
    // Another way to set it off replaces the first; "No title" takes it away, undo brings it back.
    for (style, left) in [("Frame", 1), ("No title", 0)] {
        pen(&mut app, &around((150, 650), (550, 750)));
        press(&mut app, "Title");
        press(&mut app, style);
        assert_eq!(app.book.open().marks.len(), left);
    }
    tap(&mut app, UNDO);
    assert_eq!(app.book.open().marks[0].what, What::Title(1));

    // A link from page 1's line to page 2: picked from the small pictures.
    back(&mut app);
    pen(&mut app, &around((150, 350), (650, 450)));
    press(&mut app, "Link");
    press(&mut app, "To a page");
    assert!(has(&mut app, "Link to a page") && labels(&mut app) == ["Page 1", "Page 2"]);
    shot(&mut app, "link-page");
    press(&mut app, "Page 2");
    assert_eq!((app.book.page, &app.book.open().marks[0].what), (0, &What::Link(Target::Page(2))));
    assert!(black(&app, (400, 404)) && settled(&mut app));
    shot(&mut app, "link");
    // A tap of a finger on it goes there; the menu has the way back.
    app.touch_down(1, (400, 395));
    app.touch_up(1);
    assert_eq!(app.book.page, 1);
    tap(&mut app, MENU);
    press(&mut app, "Back to the link");
    assert_eq!(app.book.page, 0);
    // So does a tap of the pen, which leaves no dot.
    tap(&mut app, PEN[1]);
    tap(&mut app, (400, 395));
    assert_eq!((app.book.page, app.book.pages[0].strokes().len()), (1, 1));
    // It still points at the page when that has moved.
    app.act(Act::Insert(false));
    back(&mut app);
    assert_eq!(app.book.page, 0);
    app.touch_down(1, (400, 395));
    app.touch_up(1);
    assert_eq!(app.book.page, 2);

    // A link to another notebook, picked from the list; followed, and back again.
    fs::write(folder.join("other.notes"), "notes 2\npage\nstroke 5 1,2 3,4\n").unwrap();
    app.act(Act::Go(0));
    tap(&mut app, LASSO);
    pen(&mut app, &around((150, 350), (650, 450)));
    press(&mut app, "Link");
    press(&mut app, "To a notebook");
    assert!(has(&mut app, "Link to a notebook") && labels(&mut app) == ["other", "test"]);
    shot(&mut app, "link-notebook");
    press(&mut app, "other");
    let other = folder.join("other.notes").to_string_lossy().into_owned();
    assert_eq!(app.book.open().marks, [Mark { area: app.book.open().marks[0].area, what: What::Link(Target::File(other)) }]);
    app.touch_down(1, (400, 395));
    app.touch_up(1);
    assert_eq!((app.file.clone(), strokes(&app).len()), (folder.join("other.notes"), 1));
    tap(&mut app, MENU);
    press(&mut app, "Back to the link");
    assert_eq!((app.file.clone(), app.book.page), (folder.join("test.notes"), 0));
    // "No link" takes it away.
    pen(&mut app, &around((150, 350), (650, 450)));
    press(&mut app, "Link");
    press(&mut app, "No link");
    assert!(app.book.open().marks.is_empty());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn export() {
    let folder = folder("export");
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    on(&mut app);
    pen(&mut app, &[(200, 700), (500, 700)]);
    tap(&mut app, MENU);
    press(&mut app, "Export");
    shot(&mut app, "export");
    press(&mut app, "This page as a picture");
    // What was done is said at the foot, without a path, until the next touch.
    assert_eq!(labels(&mut app), ["Saved this page to Export."]);
    shot(&mut app, "exported");
    for (how, said) in [("Every page as pictures", "Saved 2 pictures to Export."), ("Notebook as a PDF", "Saved “test.pdf” to Export.")] {
        tap(&mut app, MENU);
        assert!(labels(&mut app).iter().all(|label| !label.starts_with("Saved")));
        press(&mut app, "Export");
        press(&mut app, how);
        assert_eq!(app.said, said);
    }
    let mut written: Vec<_> = fs::read_dir(folder.join("Export")).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    written.sort();
    assert_eq!(written, ["test-1.png", "test-2.png", "test.pdf"]);
    let png = fs::read(folder.join("Export/test-2.png")).unwrap();
    assert!(png.starts_with(b"\x89PNG") && png[16..24] == [0, 0, 5, 124, 0, 0, 7, 80]);
    let pdf = fs::read(folder.join("Export/test.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF") && String::from_utf8_lossy(&pdf).contains("/Count 2"));
    if let Some(shots) = env::var_os("NOTES_SHOTS") {
        fs::copy(folder.join("Export/test-2.png"), PathBuf::from(&shots).join("exported.png")).unwrap();
        fs::copy(folder.join("Export/test.pdf"), PathBuf::from(&shots).join("exported.pdf")).unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn notebooks() {
    let folder = folder("notebooks");
    fs::create_dir_all(folder.join("Work")).unwrap();
    for name in ["b.notes", "A.note", "A.notes", "c.note", "x.txt", ".hidden.notes"] {
        fs::write(folder.join(name), "notes 2\npage\nstroke 5 1,2 3,4\n").unwrap();
    }
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    // A screen of its own: folders first, then notebooks whatever the case, each by its name
    // and with what can be done with it; a written-on Supernote one only once. No path anywhere.
    assert!(has(&mut app, "Notebooks") && has(&mut app, "Back") && has(&mut app, "New notebook") && has(&mut app, "New folder"));
    assert_eq!(labels(&mut app), ["Work", "More for Work", "A", "More for A", "b", "More for b", "c", "More for c", "test", "More for test"]);
    assert!(app.spots().iter().all(|spot| !spot.label.contains('/')));
    shot(&mut app, "notebooks");
    // Open one written by the program before it had layers.
    press(&mut app, "b");
    assert_eq!((app.file.clone(), strokes(&app)[0].points.clone(), labels(&mut app).len()), (folder.join("b.notes"), vec![(1, 2), (3, 4)], 0));
    // One that cannot be read is said so in the person's words, and the open one stays.
    fs::write(folder.join("bad.notes"), "something else").unwrap();
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    for name in ["c", "bad"] {
        press(&mut app, name);
        assert_eq!((app.said.clone(), app.file.clone()), (format!("“{name}” cannot be opened. It is not a notebook this tablet can read."), folder.join("b.notes")));
    }
    assert!(labels(&mut app).contains(&app.said));
    shot(&mut app, "notebooks-said");
    // A copy, from the notebook's own small menu.
    press(&mut app, "More for test");
    assert_eq!(labels(&mut app), ["Copy", "Move", "Rename", "Delete"]);
    shot(&mut app, "notebook-more");
    press(&mut app, "Copy");
    assert!(folder.join("test copy.notes").exists() && labels(&mut app).contains(&"test copy".to_string()));
    // A new folder: a name that is free is offered; Enter takes it.
    press(&mut app, "New folder");
    assert!(has(&mut app, "New folder") && has(&mut app, "Cancel") && has(&mut app, "Done"));
    shot(&mut app, "new-folder");
    key(&mut app, Key::Enter);
    assert!(folder.join("Folder").is_dir() && labels(&mut app)[..2] == ["Folder", "More for Folder"]);
    // The open notebook stays where it is being written to: it is not moved or deleted.
    press(&mut app, "More for b");
    press(&mut app, "Move");
    press(&mut app, "Delete");
    assert_eq!(labels(&mut app), ["Copy", "Move", "Rename", "Delete"]);
    tap(&mut app, AWAY);
    // Move the copy into the folder: pick it, go there, say so.
    press(&mut app, "More for test copy");
    press(&mut app, "Move");
    assert!(has(&mut app, "Move here") && !has(&mut app, "More for Work") && !has(&mut app, "New notebook"));
    shot(&mut app, "notebook-move");
    press(&mut app, "b");
    assert_eq!(app.file, folder.join("b.notes"));
    press(&mut app, "Folder");
    assert!(has(&mut app, "Up") && labels(&mut app)[0] == "Nothing in this folder yet");
    press(&mut app, "Move here");
    assert!(folder.join("Folder/test copy.notes").exists() && !folder.join("test copy.notes").exists());
    assert_eq!(labels(&mut app), ["test copy", "More for test copy"]);
    // Delete asks first.
    press(&mut app, "More for test copy");
    press(&mut app, "Delete");
    assert_eq!(labels(&mut app), ["Cancel", "Delete"]);
    shot(&mut app, "delete-notebook");
    press(&mut app, "Cancel");
    assert!(folder.join("Folder/test copy.notes").exists());
    press(&mut app, "More for test copy");
    press(&mut app, "Delete");
    press(&mut app, "Delete");
    assert!(!folder.join("Folder/test copy.notes").exists());
    shot(&mut app, "notebooks-empty");
    // The empty folder too, from the one above it; one with something in it stays, and why is said.
    press(&mut app, "Up");
    press(&mut app, "More for Folder");
    assert_eq!(labels(&mut app), ["Rename", "Delete"]);
    press(&mut app, "Delete");
    press(&mut app, "Delete");
    assert!(!folder.join("Folder").exists() && has(&mut app, "Notebooks") && !has(&mut app, "Up"));
    fs::write(folder.join("Work/w.notes"), "notes 3\npage\n").unwrap();
    press(&mut app, "More for Work");
    press(&mut app, "Delete");
    press(&mut app, "Delete");
    assert!(folder.join("Work").is_dir() && app.said == "The folder is not empty. Delete what is in it first.");
    // A name of one's own for a notebook: not one that is taken. A Supernote notebook and
    // what was written on it are renamed together.
    press(&mut app, "More for A");
    press(&mut app, "Rename");
    assert!(has(&mut app, "Rename") && labels(&mut app).is_empty());
    key(&mut app, Key::Backspace);
    typed(&mut app, "b");
    key(&mut app, Key::Enter);
    assert_eq!(labels(&mut app), ["“b” is there already. Choose another name."]);
    typed(&mut app, "ook 2");
    shot(&mut app, "rename");
    key(&mut app, Key::Enter);
    assert!(folder.join("book 2.notes").exists() && folder.join("book 2.note").exists() && !folder.join("A.notes").exists() && !folder.join("A.note").exists());
    assert!(labels(&mut app).contains(&"book 2".to_string()));
    // The open one keeps being written to under its new name.
    press(&mut app, "More for b");
    press(&mut app, "Rename");
    typed(&mut app, "c");
    key(&mut app, Key::Enter);
    assert!(app.file == folder.join("bc.notes") && app.file.exists() && !folder.join("b.notes").exists());
    press(&mut app, "More for Work");
    press(&mut app, "Rename");
    key(&mut app, Key::Layout);
    typed(&mut app, "S");
    assert!(settled(&mut app));
    key(&mut app, Key::Enter);
    assert!(folder.join("WorkS").is_dir() && !folder.join("Work").exists());
    fs::rename(folder.join("bc.notes"), folder.join("b.notes")).unwrap();
    // A new notebook: "Cancel" goes back to the list and makes nothing.
    press(&mut app, "New notebook");
    press(&mut app, "Cancel");
    assert!(has(&mut app, "Notebooks") && !folder.join("Notebook.notes").exists());
    // It is there at once, empty, and open.
    press(&mut app, "New notebook");
    key(&mut app, Key::Enter);
    assert_eq!((app.file.clone(), app.book.pages.len(), labels(&mut app).len()), (folder.join("Notebook.notes"), 1, 0));
    assert!(folder.join("Notebook.notes").exists() && app.book.open().is_empty());

    let (file, book, note) = load(folder.join("b.notes")).unwrap();
    assert_eq!((file, book.pages[0].strokes().len(), note.is_none()), (folder.join("b.notes"), 1, true));
    // One that is not there yet is an empty book; nothing is written until it is saved.
    let (file, book, _) = load(folder.join("new.notes")).unwrap();
    assert!(book.pages.iter().all(|page| page.is_empty()) && !file.exists());
    fs::remove_dir_all(folder).unwrap();
}

/// A Supernote notebook and what was written on it here are one notebook in the list: copied,
/// moved and deleted together, and the writing finds its paper again.
#[test]
fn a_supernote_notebook_and_its_writing_stay_together() {
    let folder = folder("pair");
    fs::create_dir_all(folder.join("Work")).unwrap();
    fs::write(folder.join("plan.note"), supernote("N6", false)).unwrap();
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    press(&mut app, "plan");
    pen(&mut app, &[(200, 600), (600, 600)]);
    assert!(app.file == folder.join("plan.notes") && app.file.exists());
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    // Once in the list, and marked as the open one by the same name.
    assert_eq!(labels(&mut app), ["Work", "More for Work", "plan", "More for plan", "test", "More for test"]);
    press(&mut app, "More for plan");
    press(&mut app, "Copy");
    assert!(folder.join("plan copy.note").exists() && folder.join("plan copy.notes").exists());
    press(&mut app, "More for plan copy");
    press(&mut app, "Move");
    press(&mut app, "Work");
    press(&mut app, "Move here");
    assert!(folder.join("Work/plan copy.note").exists() && folder.join("Work/plan copy.notes").exists() && !folder.join("plan copy.note").exists());
    // The copy opens with the line of the paper and the line written on it.
    press(&mut app, "plan copy");
    assert!(app.file == folder.join("Work/plan copy.notes") && strokes(&app).len() == 1 && black(&app, (400, 300)) && black(&app, (400, 600)));
    // Opened from another notebook, deleted: both files go.
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    assert!(has(&mut app, "Work") && has(&mut app, "Up"));
    press(&mut app, "Up");
    press(&mut app, "test");
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    press(&mut app, "Work");
    press(&mut app, "More for plan copy");
    press(&mut app, "Delete");
    press(&mut app, "Delete");
    assert!(fs::read_dir(folder.join("Work")).unwrap().next().is_none());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn many_notebooks_come_in_pages() {
    let folder = folder("scroll");
    (0..40).for_each(|n| fs::write(folder.join(format!("n{n:02}.notes")), "notes 3\npage\n").unwrap());
    let mut app = app(&folder);
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    // Twelve rows fit between the bar and the row that says which of them these are.
    let shown = labels(&mut app);
    assert_eq!((shown.len(), &shown[shown.len() - 3..]), (26, &["More for n11".to_string(), "Earlier".into(), "Later".into()][..]));
    shot(&mut app, "notebooks-many");
    press(&mut app, "Earlier");
    assert_eq!(labels(&mut app)[0], "n00");
    press(&mut app, "Later");
    assert_eq!(labels(&mut app)[0], "n12");
    press(&mut app, "Later");
    press(&mut app, "Later");
    assert_eq!(labels(&mut app)[0], "n36");
    press(&mut app, "Later");
    assert_eq!(labels(&mut app)[0], "n36");
    press(&mut app, "Earlier");
    assert_eq!(labels(&mut app)[0], "n24");
    press(&mut app, "Later");
    press(&mut app, "n39");
    assert_eq!(app.file, folder.join("n39.notes"));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn fingers() {
    let folder = folder("fingers");
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    let swipe = |app: &mut App, from: Point, to: Point| {
        app.touch_down(1, from);
        app.now += 100;
        app.touch_move(1, to);
        app.touch_up(1);
        app.now += 1000;
        app.frame();
    };
    // A swipe to the left turns to the next page, one to the right back; not one down the page.
    swipe(&mut app, (900, 1000), (500, 1020));
    assert_eq!(app.book.page, 1);
    swipe(&mut app, (500, 1000), (900, 1020));
    swipe(&mut app, (500, 1000), (520, 1500));
    assert_eq!(app.book.page, 0);
    // A finger presses buttons.
    app.touch_down(1, ERASER);
    app.touch_up(1);
    assert_eq!(app.tool, Tool::Eraser);
    app.touch_down(1, PEN[1]);
    app.touch_up(1);
    // The hand that holds the pen does nothing: not while the pen is at the screen, nor just after.
    app.pen_near(true);
    swipe(&mut app, (900, 1000), (500, 1020));
    app.touch_down(1, ERASER);
    app.touch_up(1);
    app.pen_near(false);
    app.now += 100;
    swipe(&mut app, (900, 1000), (500, 1020));
    assert_eq!((app.book.page, app.tool), (0, Tool::Pen(1)));

    // Two taps of two fingers put the buttons away: the pen then writes up to the top, and
    // the page is seen there.
    let two = |app: &mut App| {
        app.touch_down(1, (500, 1000));
        app.now += 30;
        app.touch_down(2, (800, 1000));
        app.now += 80;
        app.touch_up(1);
        app.touch_up(2);
        app.now += 150;
        app.frame();
    };
    two(&mut app);
    assert_eq!(app.ink_request()[0], BAR as u16);
    two(&mut app);
    app.now += 1000;
    assert_eq!(app.ink_request()[..5], [0, 0, 1872, 1404, 5]);
    pen(&mut app, &[(200, 20), (940, 20)]);
    assert!(strokes(&app).len() == 2 && black(&app, (915, 20)) && settled(&mut app));
    shot(&mut app, "bare");
    two(&mut app);
    two(&mut app);
    app.now += 1000;
    assert_eq!((app.ink_request()[0], black(&app, (915, 20))), (BAR as u16, false));
    assert!(settled(&mut app));
    // A single tap of two fingers, or two far apart in time, do not.
    two(&mut app);
    app.now += 1000;
    two(&mut app);
    app.now += 1000;
    assert_eq!(app.ink_request()[0], BAR as u16);

    // Two fingers held still make the pen a lasso; the driver draws no ink meanwhile.
    app.touch_down(1, (300, 1500));
    app.now += 30;
    app.touch_down(2, (600, 1500));
    app.now += 600;
    assert_eq!(app.ink_request()[4], 0);
    app.pen_near(true);
    let line = around((150, 350), (650, 450));
    app.pen_move(line[0], line[0]);
    app.pen_down(false);
    line.iter().for_each(|&at| app.pen_move(at, at));
    lift(&mut app);
    app.touch_up(1);
    app.touch_up(2);
    assert_eq!((strokes(&app).len(), labels(&mut app)[0].as_str(), app.tool), (2, "Copy", Tool::Pen(1)));
    // The pen moves what is held, whatever the tool; a tap beside it lets go, and then it writes.
    pen(&mut app, &[(400, 400), (400, 600)]);
    assert_eq!(strokes(&app)[0].points[0], (200, 600));
    tap(&mut app, AWAY);
    assert!(labels(&mut app).is_empty() && app.ink_request()[4] == 5);
    pen(&mut app, &[(200, 900), (600, 900)]);
    assert_eq!(strokes(&app).len(), 3);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn on_its_side() {
    let folder = folder("side");
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    // The screen is turned: the window is wide, the page is seen from the side.
    app.turned(0);
    assert_eq!(app.frame(), None);
    app.resize(PANEL.0, PANEL.1);
    assert_eq!(app.frame(), Some((0, 0, 1872, 1404)));
    // The page's (200, 400) is the window's (400, 1203), and the panel's.
    assert!(black(&app, (400, 1203)) && black(&app, (400, 900)) && !black(&app, (500, 1203)));
    // The pen writes below the buttons, which now lie along the panel's top.
    assert_eq!(app.ink_request(), [0, BAR as u16, 1872, 1404, 5, 0]);
    pen(&mut app, &[(800, 1000), (900, 1100)]);
    assert!(strokes(&app).len() == 2 && black(&app, (1050, 553)) && settled(&mut app));
    // Buttons, sheets and the small pictures work the same.
    press(&mut app, "Pen 2"); // the buttons are longer on a lying screen: by name
    press(&mut app, "Ink");
    assert_eq!(app.nibs[1].pen, Pen::Ink);
    press(&mut app, "Page number");
    assert_eq!(labels(&mut app)[..2], ["Page 1", "Add before"]);
    shot(&mut app, "side-overview");
    press(&mut app, "Page 1");
    assert!(labels(&mut app).is_empty() && settled(&mut app));
    press(&mut app, "Lasso");
    pen(&mut app, &around((150, 350), (650, 450)));
    assert_eq!(labels(&mut app)[0], "Copy");
    pen(&mut app, &[(400, 400), (500, 400)]);
    assert_eq!(strokes(&app)[0].points[0], (300, 400));
    shot(&mut app, "side");
    // A finger's swipe along the long side turns the page.
    app.touch_down(1, (1200, 700));
    app.touch_move(1, (700, 720));
    app.touch_up(1);
    assert_eq!(app.book.page, 1);
    // The menu asks for the screen to be turned back.
    press(&mut app, "Menu");
    shot(&mut app, "side-menu");
    press(&mut app, "Turn screen");
    assert!(app.turn_asked);
    fs::remove_dir_all(folder).unwrap();
}

/// A Supernote notebook of our own making for a tablet (N6 the Nomad, N5 the Manta): a
/// level black line near the top left of its one page, which may lie on its side.
fn supernote(equipment: &str, side: bool) -> Vec<u8> {
    use snformat::{rle, set, Notebook};
    let mut notebook = Notebook::new(equipment);
    let mut page = notebook.blank();
    let (width, height) = if side { (notebook.size().1, notebook.size().0) } else { notebook.size() };
    let mut ink = vec![rle::CLEAR; width * height];
    (300..304).for_each(|y| ink[y * width + 200..y * width + 600].fill(rle::BLACK));
    page.layers[0].bitmap = Some(rle::encode(&ink));
    if side {
        set(&mut page.fields, "ORIENTATION", "1090");
    }
    notebook.pages.push(page);
    notebook.write()
}

#[test]
fn paper_from_a_supernote_notebook() {
    let folder = folder("paper");
    // A Nomad's page is our page; a Manta's is made smaller; one written on its side reads
    // right with our screen on its side, where the window's (x, y) is the page's (1403 - y, x).
    for (name, equipment, side, on, off) in [
        ("nomad", "N6", false, (400, 300), (400, 310)),
        ("manta", "N5", false, (300, 220), (300, 230)),
        ("side", "N6", true, (1100, 400), (1090, 400)),
    ] {
        let written = supernote(equipment, side);
        fs::write(folder.join(format!("{name}.note")), &written).unwrap();
        let (file, book, note) = load(folder.join(format!("{name}.note"))).unwrap();
        assert_eq!((book.pages.len(), book.pages[0].paper, &file), (1, Some(0), &folder.join(format!("{name}.notes"))));
        let mut app = App::new(file, book, note);
        app.now = 10_000;
        app.turned(1);
        app.resize(PAGE.0, PAGE.1);
        app.frame();
        assert!(black(&app, on) && !black(&app, off), "{name}");
        // Written on, it is kept next to the notebook, which stays as it was; and it reads
        // back with the paper still under the page.
        pen(&mut app, &[(200, 400), (600, 400)]);
        assert!(settled(&mut app));
        tap(&mut app, NUMBER);
        assert!(black(&app, ((351 - 280) / 2 + on.0 / 5, BAR + 40 + on.1 / 5)) && settled(&mut app), "{name}");
        let (_, again, _) = load(folder.join(format!("{name}.note"))).unwrap();
        assert_eq!(again.pages, app.book.pages);
        assert!(fs::read(folder.join(format!("{name}.note"))).unwrap() == written);
    }
    fs::remove_dir_all(folder).unwrap();
}

/// Lines a tablet drew an even number of pixels wide do not get thinner when they become ours:
/// a star two pixels wide, a needle's line of four.
#[test]
fn even_widths_do_not_shrink() {
    use snformat::{stroke, Notebook, Stroke as Theirs};
    let mut note = Notebook::new("N6");
    let mut page = note.blank();
    assert!(page.add_star(note.size(), [(700.0, 900.0), (850.0, 1300.0), (480.0, 1040.0), (920.0, 1040.0), (550.0, 1300.0)]));
    let mut lines = page.strokes().unwrap();
    lines[0].thickness = 200;
    lines.extend([300, 400].map(|set| Theirs::ink(note.size(), stroke::pen::NEEDLE, stroke::colour::BLACK, set, &[(100.0, 300.0, 2000), (500.0, 300.0, 2000)])));
    page.set_strokes(&lines);
    note.pages.push(page);
    let mut page = Book::new().pages.remove(0);
    crate::supernote::take(&mut page, &note, 0);
    assert_eq!(page.strokes().iter().map(|line| line.width).collect::<Vec<_>>(), [3, 3, 5]);
}

/// A notebook of ours written as a Supernote one, and that read back: the same strokes on
/// the same layers, the same marks, nearly the same picture.
#[test]
fn a_supernote_notebook_there_and_back() {
    let folder = folder("there");
    let mut app = app(&folder);
    // A line of each pen (the pressed one harder towards its end), one of them grey; a star.
    for (slot, (kind, y)) in [("Fine", 400), ("Ink", 500), ("Marker", 600), ("Nib", 700)].into_iter().enumerate() {
        tap(&mut app, PEN[slot % 3]);
        tap(&mut app, PEN[slot % 3]);
        press(&mut app, kind);
        press(&mut app, if kind == "Marker" { "Light grey" } else { "Black" });
        tap(&mut app, AWAY);
        app.pen_near(true);
        app.pen_move((200, y), (200, y));
        app.pen_down(false);
        for i in 1..=40 {
            app.pen_pressure(65535 * i as u32 / 40);
            app.pen_move((200 + 10 * i, y + i), (200 + 10 * i, y + i));
        }
        lift(&mut app);
    }
    tap(&mut app, PEN[1]);
    pen(&mut app, &[(700, 900), (850, 1300), (480, 1040), (920, 1040), (550, 1300), (700, 900)]);
    assert!(strokes(&app)[4].star);
    // Ruled paper; a title white on black, a keyword, links to a page and to the web; a
    // second layer with a line of its own, hidden; a second page.
    app.act(Act::Template("ruled".into(), false));
    tap(&mut app, LASSO);
    for (y, act) in [(400, Act::Title(Some(2))), (500, Act::Ask(crate::app::Ask::Keyword)), (600, Act::LinkPage), (700, Act::Ask(crate::app::Ask::Web))] {
        pen(&mut app, &around((150, y - 40), (650, y + 60)));
        app.act(act.clone());
        match act {
            Act::LinkPage => press(&mut app, "Page 1"),
            Act::Ask(_) => {
                typed(&mut app, "word");
                key(&mut app, Key::Enter);
            }
            _ => {}
        }
    }
    assert_eq!(app.book.open().marks.len(), 4);
    tap(&mut app, PEN[1]);
    app.act(Act::AddLayer);
    pen(&mut app, &[(200, 1500), (600, 1500)]);
    app.act(Act::Layer(0));
    app.act(Act::Hide(1));
    on(&mut app);
    pen(&mut app, &[(300, 300), (500, 800)]);
    back(&mut app);
    tap(&mut app, MENU);
    press(&mut app, "Export");
    press(&mut app, "Supernote notebook");
    let file = folder.join("Export/test.note");
    assert_eq!(app.said, "Saved “test.note” to Export.");
    // Kept with the pictures when they are asked for: the file to try on a Supernote tablet.
    if let Some(shots) = env::var_os("NOTES_SHOTS") {
        fs::copy(&file, PathBuf::from(shots).join("test.note")).unwrap();
    }
    // It goes with the next touch, whatever that touch does.
    tap(&mut app, MENU);
    assert!(app.said.is_empty() && !labels(&mut app).iter().any(|label| label.starts_with("Saved")));
    tap(&mut app, AWAY);

    // As the format's own reader sees it: the pages, the layers from the top down, the
    // lines, the picture of what shows.
    let note = snformat::Notebook::read(&fs::read(&file).unwrap()).unwrap();
    assert_eq!((note.pages.len(), note.titles().count(), note.keywords().count(), note.links().count()), (2, 1, 1, 2));
    let page = &note.pages[0];
    assert_eq!(snformat::get(&page.fields, "LAYERSEQ"), Some("LAYER1,MAINLAYER,BGLAYER"));
    assert_eq!(snformat::get(&page.fields, "PAGESTYLE"), Some("style_notes_ruled"));
    let lines = page.strokes().unwrap();
    assert_eq!(lines.iter().map(|line| (line.pen, line.colour, line.layer, line.page)).collect::<Vec<_>>(), [(10, 0, 0, 1), (16, 0, 0, 1), (11, 202, 0, 1), (15, 0, 0, 1), (16, 0, 1, 1), (5, 0, 0, 1)]);
    assert_eq!((page.stars().len(), note.pages[1].strokes().unwrap()[0].page), (1, 2));
    let picture = note.picture(0).unwrap();
    let at = |x: usize, y: usize| picture[y * 1404 + x];
    // The fine line, the marker's grey, a dot of the ruled paper; not the hidden layer's line.
    assert_eq!((at(700, 800), at(400, 620), at(900, 200), at(400, 1500), at(700, 850)), (255, 201, 0, 255, 255));

    // Read here it looks as it did: the pages are the tablet's pictures, the marks are ours.
    let (kept, book, paper) = load(file.clone()).unwrap();
    assert_eq!(kept, folder.join("Export/test.notes"));
    let (ours, read) = (app.book.pages[0].clone(), &book.pages[0]);
    let marks: Vec<_> = ours.marks.iter().map(|mark| Mark { area: mark.area, what: if mark.what == What::Title(2) { What::Title(4) } else { mark.what.clone() } }).collect();
    assert_eq!((read.marks.clone(), read.taken, read.paper, &read.template[..], read.strokes().len()), (marks, false, Some(0), "", 0));
    let mut again = App::new(kept, book, paper);
    again.now = 10_000;
    again.turned(1);
    again.resize(PAGE.0, PAGE.1);
    again.frame();
    app.frame();
    // (A tablet's light grey and white are a little darker than ours, and its marker hides
    // the lines of the paper.)
    let unlike = |a: u32, b: u32| (a as u8).abs_diff(b as u8) > 3;
    let differ = |app: &App, again: &App, but: std::ops::Range<i32>| (BAR * PAGE.0..PAGE.0 * PAGE.1).filter(|i| !but.contains(&(i / PAGE.0)) && unlike(app.canvas.pixels[*i as usize], again.canvas.pixels[*i as usize])).count();
    assert!(differ(&app, &again, 0..0) < 100, "{} pixels differ", differ(&app, &again, 0..0));
    // The page with a star is among the starred ones before its strokes are ours.
    tap(&mut again, MENU);
    press(&mut again, "Starred pages");
    press(&mut again, "Page 1");
    assert_eq!(again.book.page, 0);
    // The layers are asked for: now its strokes are ours, on the layers they were on.
    tap(&mut again, MENU);
    press(&mut again, "Layers");
    assert_eq!(labels(&mut again)[..3], ["Layer 1", "Show Layer 1", "Main"]);
    tap(&mut again, AWAY);
    let read = again.book.pages[0].clone();
    assert_eq!(read.layers.iter().map(|layer| (&layer.name[..], layer.hidden, layer.strokes.len())).collect::<Vec<_>>(), [("Main", false, 5), ("Layer 1", true, 1)]);
    for (a, b) in ours.layers.iter().zip(&read.layers).flat_map(|(a, b)| a.strokes.iter().zip(&b.strokes)) {
        // (A star comes back as one of the fine pen, whatever pen drew it; and a tablet's ink
        // pen cannot draw quite as thin as ours where it is hardly pressed.)
        assert_eq!(**a, Stroke { pen: a.pen, widths: a.widths.clone(), ..(**b).clone() });
        assert!((a.pen == b.pen || a.star) && a.widths.len() == b.widths.len() && a.widths.iter().zip(&b.widths).all(|(a, b)| (a - b).abs() <= 2));
    }
    assert!(read.taken && read.layer == 0);
    // And the page still looks as it did, but for the title and the thin end of the pressed line.
    shot(&mut app, "there");
    shot(&mut again, "back");
    assert!(differ(&app, &again, 350..470) < 200, "{} pixels differ", differ(&app, &again, 350..470));
    // What was read can be rubbed out: nothing of it stays behind on the paper.
    assert!(black(&again, (400, 720)));
    tap(&mut again, ERASER);
    pen(&mut again, &[(400, 690), (400, 735)]);
    assert!(again.book.open().strokes().len() == 4 && !(700..735).any(|y| black(&again, (400, y))) && settled(&mut again));
    // Written on, it opens again with its paper.
    let (_, book, _) = load(folder.join("Export/test.notes")).unwrap();
    assert!(book.pages == again.book.pages && fs::read_to_string(folder.join("Export/test.notes")).unwrap().contains("page id=1 paper=0 taken\n"));
    // The other page was not touched, and is paper only. Written on first, then the lasso:
    // it takes the page, and holds the tablet's line and ours, which are on one layer.
    assert!(book.pages[1].strokes().is_empty() && !book.pages[1].taken);
    on(&mut again);
    tap(&mut again, PEN[1]);
    pen(&mut again, &[(300, 1000), (500, 1000)]);
    assert!(strokes(&again).len() == 1 && !again.book.open().taken);
    tap(&mut again, LASSO);
    pen(&mut again, &around((250, 250), (550, 1050)));
    assert_eq!((strokes(&again).iter().map(|stroke| stroke.points[0]).collect::<Vec<_>>(), again.book.open().layers.len(), labels(&mut again).len()), (vec![(300, 300), (300, 1000)], 1, 11));
    // Undo goes back through the taking to the paper as it was.
    press(&mut again, "Delete");
    assert!(strokes(&again).is_empty() && !black(&again, (400, 550)));
    tap(&mut again, UNDO);
    tap(&mut again, UNDO);
    assert!(strokes(&again).is_empty() && !again.book.open().taken && black(&again, (400, 550)) && settled(&mut again));
    fs::remove_dir_all(folder).unwrap();
}

/// The owner's notebooks, if SUPERNOTE_FIXTURES names folders of them (as for `snformat`'s
/// tests): every page of every one is taken, and looks nearly as its picture does. Prints
/// counts with `--nocapture`, and nothing of what is in them.
#[test]
fn real_supernote_notebooks_open() {
    let folders = env::var("SUPERNOTE_FIXTURES").unwrap_or_default();
    let (mut pages, mut lines, mut text, mut most) = (0, 0, 0, 0);
    let (mut reading, mut wiping, mut writing) = (std::time::Duration::ZERO, std::time::Duration::ZERO, std::time::Duration::ZERO);
    let (mut dark, mut squares, mut lost, mut extra) = ([0usize; 2], 0, 0, 0);
    for path in folders.split(':').filter(|f| !f.is_empty()).flat_map(|f| fs::read_dir(f).into_iter().flatten().flatten()).map(|entry| entry.path()) {
        if path.extension().is_none_or(|e| e != "note") {
            continue;
        }
        let folder = folder("real");
        // By a link in a folder of the test's own: the writing is kept next to what is opened.
        std::os::unix::fs::symlink(&path, folder.join("real.note")).unwrap();
        let (file, book, note) = load(folder.join("real.note")).unwrap();
        let note = note.unwrap();
        let clock = std::time::Instant::now();
        let mut taken = Book::from_text(&book.to_text()).unwrap();
        (0..taken.pages.len()).for_each(|index| crate::supernote::take(&mut taken.pages[index], &note, index));
        reading += clock.elapsed();
        let clock = std::time::Instant::now();
        let size = taken.to_text().len();
        writing = writing.max(clock.elapsed());
        (text, most) = (text + size, most.max(size));
        for (index, page) in taken.pages.iter().enumerate() {
            let mut ours = Canvas::new(PAGE.0, PAGE.1);
            let clock = std::time::Instant::now();
            let paper = crate::supernote::paper(&note, index, page.taken);
            wiping += clock.elapsed();
            paint(&mut ours, page, paper.as_deref(), View { turns: 1, shrink: 1, at: (0, 0) });
            let theirs = crate::supernote::paper(&note, index, false).unwrap();
            // How much ink there is in each picture; and, in squares of eight pixels, where
            // one has ink and the other has none in that square or the ones around it.
            let (across, down) = ((PAGE.0 + 7) / 8, PAGE.1 / 8);
            let mut inked = [vec![false; (across * down) as usize], vec![false; (across * down) as usize]];
            for (x, y) in (0..PAGE.1).flat_map(|y| (0..PAGE.0).map(move |x| (x, y))) {
                for (which, is) in [ours.get(x, y) < 0x80_8080, theirs[(y * PAGE.0 + x) as usize] < 0x80].into_iter().enumerate() {
                    dark[which] += is as usize;
                    inked[which][(y / 8 * across + x / 8) as usize] |= is;
                }
            }
            let near = |inked: &Vec<bool>, x: i32, y: i32| (-1..=1).any(|dy| (-1..=1).any(|dx| (0..across).contains(&(x + dx)) && (0..down).contains(&(y + dy)) && inked[((y + dy) * across + x + dx) as usize]));
            for (x, y) in (0..down).flat_map(|y| (0..across).map(move |x| (x, y))) {
                let (a, b) = (inked[0][(y * across + x) as usize], inked[1][(y * across + x) as usize]);
                squares += b as usize;
                lost += (b && !near(&inked[0], x, y)) as usize;
                extra += (a && !near(&inked[1], x, y)) as usize;
            }
            (pages, lines) = (pages + 1, lines + page.layers.iter().map(|layer| layer.strokes.len()).sum::<usize>());
        }
        let mut app = App::new(file, book, Some(note));
        app.turned(1);
        app.resize(PAGE.0, PAGE.1);
        app.act(Act::Go(app.book.pages.len() - 1));
        assert!(settled(&mut app));
        fs::remove_dir_all(folder).unwrap();
    }
    println!("{pages} pages, {lines} strokes of ours, {text} bytes as text with every page taken, the largest notebook {most} (made text in {writing:?})");
    println!("taking all pages took {reading:?}, their paper {wiping:?}");
    println!("dark pixels: ours {}, the tablet's {}; of {squares} squares with ink {lost} are lost and {extra} are new", dark[0], dark[1]);
    assert!(lost * 200 <= squares && extra * 200 <= squares);
}

#[test]
fn keywords_text_and_search() {
    let folder = folder("typing");
    fs::write(folder.join("other.notes"), "notes 3\npage id=1\npage id=2\nkeyword 1,2 30,40 Rent due\ntext 2 5,5 60,60 pay the rent\n").unwrap();
    fs::write(folder.join("rental.notes"), "notes 3\npage id=1\n").unwrap();
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    tap(&mut app, LASSO);
    pen(&mut app, &around((150, 350), (650, 450)));
    // A keyword for what the lasso holds: typed with pen and fingers, the keys under the page.
    press(&mut app, "Keyword");
    // A screen of its own: what is asked for in the bar, a line to type into, the keys.
    assert!(has(&mut app, "Keyword") && has(&mut app, "Cancel") && has(&mut app, "Done") && labels(&mut app).is_empty());
    let (line, keys) = app.typing();
    assert!((line.y, keys.y, keys.h) == (BAR + 40, 1248, 624) && settled(&mut app));
    typed(&mut app, "rent");
    assert!(settled(&mut app));
    shot(&mut app, "keyword");
    // Two fingers that overlap type two letters; a pen that hovers over the keys types none.
    let place = |app: &App, key| (keys.y..keys.y + keys.h).step_by(20).flat_map(|y| (0..keys.w).step_by(20).map(move |x| (x, y))).find(|&at| app.keyboard.clone().touch(keys, at) == Some(key)).unwrap();
    let (a, l) = (place(&app, Key::Char('a')), place(&app, Key::Char('l')));
    app.touch_down(1, a);
    app.touch_down(2, l);
    app.touch_up(1);
    app.touch_up(2);
    app.frame();
    let before = app.canvas.pixels.clone();
    app.pen_near(true);
    app.pen_move(a, a);
    app.pen_near(false);
    assert!(app.frame().is_none() && app.canvas.pixels == before && settled(&mut app));
    app.now += 1000;
    // A tap on the line puts the cursor there: the "x" goes in after "re".
    tap(&mut app, (line.x + 28 + ui::BODY.width("re") + 3, line.y + 50));
    typed(&mut app, "x");
    key(&mut app, Key::Backspace);
    assert!(settled(&mut app));
    key(&mut app, Key::Enter);
    let area = (198, 398, 603, 403);
    assert_eq!(app.book.open().marks, [Mark { area, what: What::Keyword("rental".into()) }]);
    assert!(labels(&mut app).is_empty() && fs::read_to_string(&app.file).unwrap().contains("keyword 198,398 603,403 rental\n"));
    // Typed text: where the next tap is, in lines that end before the edge of the page.
    tap(&mut app, MENU);
    press(&mut app, "Add text");
    let words = "the rent is due on the first of every month and not a day later";
    typed(&mut app, words);
    key(&mut app, Key::Enter);
    assert!(has(&mut app, "Tap where the text goes") && has(&mut app, "Cancel"));
    shot(&mut app, "text-place");
    tap(&mut app, (500, 800));
    // In the tablet's typeface, the second of its six sizes; the area is what the lines take.
    let lines = |app: &App| match &app.book.open().marks[1].what {
        What::Text(scale, text) => (*scale, text.split('\n').map(str::to_string).collect::<Vec<_>>()),
        _ => panic!(),
    };
    let room = |at: Point, scale: i32, lines: &[String]| (at.0, at.1, at.0 + lines.iter().map(|line| letters(scale).width(line)).max().unwrap(), at.1 + lines.len() as i32 * letters(scale).line());
    let (scale, set) = lines(&app);
    assert!(scale == 2 && set.len() == 2 && set.join(" ") == words && set.iter().all(|line| letters(2).width(line) <= PAGE.0 - 40 - 500), "{set:?}");
    assert_eq!(app.book.open().marks[1].area, room((500, 800), 2, &set));
    // Its first letter is on the page, in the picture.
    assert!((800..800 + letters(2).line()).any(|y| (500..530).any(|x| black(&app, (x, y)))) && settled(&mut app));
    shot(&mut app, "text");
    // The lasso on it: edit, move, size, delete.
    tap(&mut app, (600, 850));
    assert_eq!(labels(&mut app), ["Edit", "Move", "Larger", "Smaller", "Delete"]);
    shot(&mut app, "text-tools");
    press(&mut app, "Smaller");
    let (scale, smaller) = lines(&app);
    assert!(scale == 1 && smaller.len() == 2 && smaller[0].len() > set[0].len() && app.book.open().marks[1].area == room((500, 800), 1, &smaller));
    press(&mut app, "Move");
    tap(&mut app, (100, 1000));
    let (_, moved) = lines(&app);
    assert_eq!((moved.len(), app.book.open().marks[1].area), (1, room((100, 1000), 1, &moved)));
    tap(&mut app, (200, 1010));
    press(&mut app, "Edit");
    assert!(has(&mut app, "Edit text"));
    (0..59).for_each(|_| key(&mut app, Key::Backspace));
    key(&mut app, Key::Enter);
    assert_eq!(app.book.open().marks[1], Mark { area: room((100, 1000), 1, &["the".to_string()]), what: What::Text(1, "the".into()) });
    tap(&mut app, UNDO);
    assert_eq!(app.book.open().marks[1].area, room((100, 1000), 1, &moved));
    // The list of keywords; a search looks at keywords and text here, and at the other
    // notebooks of the folder and their names.
    tap(&mut app, PEN[1]);
    tap(&mut app, MENU);
    press(&mut app, "Keywords");
    assert!(has(&mut app, "Keywords") && labels(&mut app) == ["rental"]);
    shot(&mut app, "keywords");
    press(&mut app, "Back");
    tap(&mut app, MENU);
    press(&mut app, "Search");
    typed(&mut app, "rent");
    key(&mut app, Key::Enter);
    assert_eq!(labels(&mut app), ["rental", words, "Rent due", "pay the rent", "rental"]);
    shot(&mut app, "found");
    press(&mut app, "Rent due");
    assert_eq!((app.file.clone(), app.book.page), (folder.join("other.notes"), 1));
    tap(&mut app, MENU);
    press(&mut app, "Back to the link");
    assert_eq!((app.file.clone(), app.book.page), (folder.join("test.notes"), 0));
    tap(&mut app, MENU);
    press(&mut app, "Search");
    typed(&mut app, "zebra");
    key(&mut app, Key::Enter);
    assert_eq!(labels(&mut app), ["Nothing found for “zebra”"]);
    shot(&mut app, "found-nothing");
    press(&mut app, "Back");
    // To a page by its number.
    on(&mut app);
    on(&mut app);
    tap(&mut app, MENU);
    press(&mut app, "Go to page");
    // Its keyboard has digits alone: the 4 is under the 1.
    let keys = app.typing().1;
    assert_eq!(app.keyboard.clone().touch(keys, (keys.x + 20, keys.y + keys.h * 3 / 8)), Some(Key::Char('4')));
    typed(&mut app, "7");
    key(&mut app, Key::Enter);
    assert_eq!((labels(&mut app), app.book.page), (vec!["This notebook has pages 1 to 2.".to_string()], 1));
    shot(&mut app, "go-to-page");
    key(&mut app, Key::Backspace);
    typed(&mut app, "1");
    key(&mut app, Key::Enter);
    assert_eq!((labels(&mut app).len(), app.book.page), (0, 0));
    // A link to the web is kept; a tap on it says that nothing here can show it.
    tap(&mut app, LASSO);
    pen(&mut app, &around((150, 350), (650, 450)));
    press(&mut app, "Link");
    press(&mut app, "To the web");
    typed(&mut app, "example.org");
    key(&mut app, Key::Enter);
    assert!(app.book.open().marks.contains(&Mark { area, what: What::Link(Target::Web("example.org".into())) }));
    app.touch_down(1, (400, 395));
    app.touch_up(1);
    assert_eq!(labels(&mut app), ["Web pages cannot be opened on this tablet yet: example.org"]);
    // All of it reads back from the file.
    assert_eq!(load(app.file.clone()).unwrap().1.pages, app.book.pages);
    // With the screen on its side the keys are along its long edge, and type as well.
    app.turned(0);
    app.resize(PANEL.0, PANEL.1);
    app.act(Act::Ask(crate::app::Ask::Search));
    app.frame();
    assert_eq!(app.typing().1, ui::Rect::new(0, 780, 1872, 624));
    typed(&mut app, "rental");
    shot(&mut app, "keys-side");
    assert!(settled(&mut app));
    key(&mut app, Key::Enter);
    assert_eq!(labels(&mut app), ["rental", "rental"]);
    shot(&mut app, "side-found");
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_real_keyboard_types_turns_and_goes_back() {
    let folder = folder("real-keys");
    (0..40).for_each(|n| fs::write(folder.join(format!("n{n:02}.notes")), "notes 3\npage\n").unwrap());
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    // The pages, and no further than one new one; nothing while the pen is at a line.
    for (on, back) in [(Key::PageDown, Key::PageUp), (Key::Right, Key::Left), (Key::Down, Key::Up)] {
        [on, on].into_iter().for_each(|key| app.key(key));
        assert!(app.book.page == 1 && settled(&mut app), "{on:?}");
        [back, back, Key::Enter, Key::Char('x')].into_iter().for_each(|key| app.key(key));
        assert!(app.book.page == 0 && settled(&mut app), "{back:?}");
    }
    app.pen_near(true);
    app.pen_move((300, 900), (300, 900));
    app.pen_down(false);
    app.key(Key::PageDown);
    app.key(Key::Escape);
    assert!(app.book.page == 0 && !app.quit);
    lift(&mut app);
    // A line to type into: only it is drawn anew, and looks as it does when everything is.
    tap(&mut app, MENU);
    press(&mut app, "Add text");
    let line = app.typing().0;
    for key in "bőűx".chars().map(Key::Char).chain([Key::Backspace, Key::Home, Key::Delete, Key::End]) {
        app.key(key);
        assert_eq!(app.frame(), Some((line.x, line.y, line.x + line.w, line.y + line.h)), "{key:?}");
        assert!(settled(&mut app));
    }
    app.key(Key::PageDown);
    assert!(app.frame().is_none());
    app.key(Key::Enter);
    assert!(has(&mut app, "Tap where the text goes") && app.book.page == 0);
    // Esc: not after all; a list; what the lasso holds; a question; in the end the notebook.
    app.key(Key::Escape);
    assert!(!has(&mut app, "Tap where the text goes") && settled(&mut app));
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    [Key::PageDown, Key::PageDown, Key::PageDown, Key::PageDown, Key::PageUp].into_iter().for_each(|key| app.key(key));
    assert!(labels(&mut app)[0] == "n24" && settled(&mut app));
    app.key(Key::Escape);
    tap(&mut app, LASSO);
    pen(&mut app, &around((150, 350), (650, 450)));
    assert!(has(&mut app, "Keyword"));
    app.key(Key::Escape);
    assert!(!has(&mut app, "Keyword") && settled(&mut app) && !app.quit);
    app.key(Key::Escape);
    assert!(app.quit);
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn text_that_is_too_long_is_cut() {
    let folder = folder("fit");
    fs::write(folder.join(format!("{}.notes", "long name ".repeat(12))), "notes 3\npage\n").unwrap();
    let mut app = app(&folder);
    app.act(Act::Show(Sheet::Files));
    assert!(settled(&mut app));
    shot(&mut app, "long-names");
    fs::remove_dir_all(folder).unwrap();
}

/// The bar over the page: ten buttons, each 140 pixels wide or more, side by side over its whole
/// length whichever way the screen is turned; and the places the tests tap are theirs.
#[test]
fn the_bar() {
    let folder = folder("bar");
    let mut app = app(&folder);
    let named = [(CLOSE, "Close"), (PEN[0], "Pen 1"), (PEN[1], "Pen 2"), (PEN[2], "Pen 3"), (ERASER, "Eraser"), (LASSO, "Lasso"), (UNDO, "Undo"), (REDO, "Redo"), (NUMBER, "Page number"), (MENU, "Menu")];
    for (at, name) in named {
        assert_eq!(find(&mut app, name), at, "{name}");
    }
    for (width, height, turns) in [(PAGE.0, PAGE.1, 1), (PANEL.0, PANEL.1, 0)] {
        app.turned(turns);
        app.resize(width, height);
        let spots = app.spots().to_vec();
        assert_eq!(spots.len(), named.len());
        for (n, spot) in spots.iter().enumerate() {
            assert!(spot.rect.w >= 140 && spot.rect.y == 0 && spot.rect.h == BAR - 2, "{spot:?}");
            assert_eq!(spot.rect.x, if n == 0 { 0 } else { spots[n - 1].rect.x + spots[n - 1].rect.w }, "{spot:?}");
        }
        assert_eq!(spots[9].rect.x + spots[9].rect.w, width);
        // Nothing of the bar is drawn below it, and the page begins there.
        assert!((0..width).all(|x| black(&app, (x, BAR - 1)) && !black(&app, (x, BAR))));
    }
    // The way out saves, also a notebook that was not written to, and asks for the window to close.
    assert!(!app.quit && !app.file.exists());
    press(&mut app, "Close");
    assert!(app.quit && app.file.exists());
    fs::remove_dir_all(folder).unwrap();
}

/// A notebook opens on the page it was left on, each notebook on its own; one that has lost
/// pages since opens on its last, and without a place to keep it nothing is kept.
#[test]
fn a_notebook_opens_where_it_was_left() {
    let folder = folder("pages-kept");
    let state = folder.join("state/notes.txt");
    let book = |name: &str, pages: usize| {
        let mut book = Book::new();
        (1..pages).for_each(|at| book.insert(at));
        book.save(&folder.join(name)).unwrap();
        folder.join(name)
    };
    let (plan, list) = (book("Garden plan.notes", 5), book("Shopping list.notes", 3));
    let open = |file: &PathBuf, state: Option<&PathBuf>| {
        let (file, book, note) = load(file.to_path_buf()).unwrap();
        let mut app = App::new(file, book, note);
        app.state = state.cloned();
        app.resume();
        app
    };
    // Never open before: the first page, and nothing is written for looking at it.
    let mut app = open(&plan, Some(&state));
    app.keep_page();
    assert_eq!(app.book.page, 0);
    app.book.page = 3;
    app.keep_page();
    assert_eq!(fs::read_to_string(folder.join("state/pages.txt")).unwrap(), format!("3\t{}\n", plan.display()));
    // The other notebook has its own page; the first keeps its line, once.
    let mut other = open(&list, Some(&state));
    assert_eq!(other.book.page, 0);
    other.book.page = 2;
    other.keep_page();
    app.book.page = 4;
    app.keep_page();
    assert_eq!(fs::read_to_string(folder.join("state/pages.txt")).unwrap(), format!("2\t{}\n4\t{}\n", list.display(), plan.display()));
    assert_eq!((open(&plan, Some(&state)).book.page, open(&list, Some(&state)).book.page), (4, 2));
    // Changing to it from inside the program opens it there too.
    let mut app = open(&list, Some(&state));
    app.open(plan.clone()).unwrap();
    assert_eq!((app.file.clone(), app.book.page), (plan.clone(), 4));
    // Pages were taken out elsewhere: the last one there is. Nonsense in the file: the first.
    fs::write(folder.join("state/pages.txt"), format!("40\t{}\nmany\t{}\n", plan.display(), list.display())).unwrap();
    assert_eq!((open(&plan, Some(&state)).book.page, open(&list, Some(&state)).book.page), (4, 0));
    // No place to keep it: nothing written, the first page.
    fs::remove_dir_all(folder.join("state")).unwrap();
    let mut app = open(&plan, None);
    app.book.page = 2;
    app.keep_page();
    assert!(!folder.join("state").exists() && open(&plan, None).book.page == 0);
    fs::remove_dir_all(folder).unwrap();
}

/// How the pens and the eraser are set is kept in a file of `key=value` lines and read back;
/// a file that is missing or makes no sense means the pens the program starts with.
#[test]
fn the_pens_are_remembered() {
    let folder = folder("pens-kept");
    let mut app = app(&folder);
    let fresh = (app.nibs, app.rubber);
    let state = folder.join("state/notes.txt");
    app.state = Some(state.clone());
    assert_eq!(app.pens_text(), "pen1=fine 3 0\npen2=fine 5 0\npen3=fine 9 0\neraser=strokes 20\nbar=top\n");
    // Set from the sheets: the file follows at once, its folder made if need be.
    tap(&mut app, PEN[1]);
    press(&mut app, "Ink");
    press(&mut app, "0.75");
    press(&mut app, "Light grey");
    tap(&mut app, PEN[2]);
    tap(&mut app, PEN[2]);
    press(&mut app, "Marker");
    tap(&mut app, ERASER);
    tap(&mut app, ERASER);
    press(&mut app, "Circle");
    press(&mut app, "Large");
    let kept = fs::read_to_string(&state).unwrap();
    assert_eq!(kept, "pen1=fine 3 0\npen2=ink 9 204\npen3=marker 9 0\neraser=circle 45\nbar=top\n");
    // The next run starts with them.
    let mut next = App::new(app.file.clone(), Book::new(), None);
    next.set_pens(&kept);
    assert_eq!((next.nibs, next.rubber, next.pens_text()), (app.nibs, Rubber::Circle, kept));
    assert_eq!(next.nibs[1], Nib { pen: Pen::Ink, width: 9, grey: 0xcc });
    // Nonsense changes nothing; a line that makes sense among it counts.
    for broken in ["", "\0\u{1}garbage", "pen1=", "pen1=ink", "pen1=ink 4 0", "pen1=ink 5 7", "pen1=quill 5 0", "pen4=ink 5 0", "pen2=ink 5 0 0", "eraser=circle 3", "eraser=all 20", "pen1 ink 5 0", "pen1=ink five 0"] {
        let mut next = App::new(app.file.clone(), Book::new(), None);
        next.set_pens(broken);
        assert_eq!((next.nibs, next.rubber), fresh, "{broken:?}");
    }
    let mut next = App::new(app.file.clone(), Book::new(), None);
    next.set_pens("pen1=nonsense\npen3=nib 23 255\n\neraser=part 8\n");
    assert_eq!((next.nibs[0], next.nibs[2], next.rubber), (fresh.0[0], Nib { pen: Pen::Nib, width: 23, grey: 255 }, Rubber::Part));
    // Without a place to keep them nothing is written.
    fs::remove_dir_all(folder.join("state")).unwrap();
    app.state = None;
    app.act(Act::Width(5));
    assert!(!state.exists());
    fs::remove_dir_all(folder).unwrap();
}

/// A PPM file as its width, height and greys (the red of every pixel).
fn ppm(file: &[u8]) -> (usize, usize, Vec<u8>) {
    let ends: Vec<usize> = file.iter().enumerate().filter(|(_, &byte)| byte == b'\n').map(|(at, _)| at).take(3).collect();
    let text = std::str::from_utf8(&file[..ends[2]]).unwrap();
    let (kind, rest) = text.split_once('\n').unwrap();
    let numbers: Vec<usize> = rest.split_whitespace().map(|number| number.parse().unwrap()).collect();
    let pixels = &file[ends[2] + 1..];
    assert!(kind == "P6" && numbers[2] == 255 && pixels.len() == numbers[0] * numbers[1] * 3);
    assert!(pixels.chunks(3).all(|pixel| pixel[0] == pixel[1] && pixel[1] == pixel[2]));
    (numbers[0], numbers[1], pixels.chunks(3).map(|pixel| pixel[0]).collect())
}

/// `notes thumb FILE OUT WIDTH HEIGHT`: the first page as a small picture, without a window.
#[test]
fn thumb() {
    let folder = folder("thumb");
    let mut app = app(&folder);
    // A heavy line across the first page, at a quarter of its height; another on page two.
    app.act(Act::Width(23));
    pen(&mut app, &[(200, 468), (1200, 468)]);
    on(&mut app);
    pen(&mut app, &[(200, 1400), (1200, 1400)]);
    let args = |file: &str, out: &str, width: &str, height: &str| [folder.join(file).into_os_string(), folder.join(out).into_os_string(), width.into(), height.into()];
    // As large as fits the box, in the page's proportions: by the width, or by the height.
    for (width, height, wide, high) in [("300", "1000", 300, 400), ("1000", "200", 150, 200), ("351", "468", 351, 468), ("5000", "5000", 1404, 1872), ("1", "1", 1, 1)] {
        crate::thumb(&args("test.notes", "out.ppm", width, height)).unwrap();
        let (w, h, greys) = ppm(&fs::read(folder.join("out.ppm")).unwrap());
        assert_eq!((w, h), (wide, high));
        if h >= 200 {
            // The first page's line, and nothing where the second page's is.
            let at = |x: usize, y: usize| greys[y * h / 1872 * w + x * w / 1404];
            assert!(at(700, 468) < 128 && at(700, 300) == 255 && at(700, 1400) == 255 && at(100, 468) == 255, "{w} x {h}");
        }
    }
    assert!(!folder.join("out.ppm.part").exists());
    // A Supernote notebook: its own page, and with it what was written on it here.
    fs::write(folder.join("plan.note"), supernote("N6", false)).unwrap();
    crate::thumb(&args("plan.note", "plan.ppm", "702", "936")).unwrap();
    let (w, _, greys) = ppm(&fs::read(folder.join("plan.ppm")).unwrap());
    assert!(greys[151 * w + 200] < 128 && greys[300 * w + 200] == 255 && !folder.join("plan.notes").exists());
    fs::copy(folder.join("test.notes"), folder.join("plan.notes")).unwrap();
    crate::thumb(&args("plan.note", "plan.ppm", "702", "936")).unwrap();
    let (w, _, greys) = ppm(&fs::read(folder.join("plan.ppm")).unwrap());
    assert!(greys[151 * w + 200] < 128 && greys[234 * w + 350] < 128);
    // Anything else fails and writes nothing: no such file, not a notebook, sizes that are
    // none, too few or too many words.
    fs::write(folder.join("bad.notes"), "something else").unwrap();
    fs::write(folder.join("picture.png"), "").unwrap();
    for (file, width, height) in [("none.notes", "300", "400"), ("bad.notes", "300", "400"), ("picture.png", "300", "400"), ("test.notes", "0", "400"), ("test.notes", "300", "x"), ("test.notes", "-3", "400"), ("Templates", "300", "400")] {
        assert!(crate::thumb(&args(file, "no.ppm", width, height)).is_err(), "{file} {width} {height}");
    }
    assert!(crate::thumb(&args("test.notes", "no.ppm", "300", "400")[..3]).is_err());
    assert!(crate::thumb(&[args("test.notes", "no.ppm", "300", "400").to_vec(), vec!["5".into()]].concat()).is_err());
    assert!(crate::thumb(&args("test.notes", "no-such-folder/no.ppm", "300", "400")).is_err());
    assert!(!folder.join("no.ppm").exists() && !folder.join("none.notes").exists() && !folder.join("no.ppm.part").exists());
    fs::remove_dir_all(folder).unwrap();
}

/// Every screen and panel, upright and lying, with a long name and with nothing in a list:
/// each is drawn (an icon that does not exist would stop it here), stays inside the picture,
/// and what answers a touch is large enough to be touched. The pictures are for looking at.
#[test]
fn every_screen() {
    let folder = folder("screens");
    let long = "Minutes of the allotment society's annual general meeting, second draft";
    fs::create_dir_all(folder.join("Seed lists and sowing calendars for the cold frame")).unwrap();
    for name in ["Diary", "Recipes", long] {
        fs::write(folder.join(format!("{name}.notes")), "notes 3\npage\n").unwrap();
    }
    for (side, width, height, turns) in [("upright-", PAGE.0, PAGE.1, 1), ("lying-", PANEL.0, PANEL.1, 0)] {
        // (A notebook of its own each time: `app` opens the one that is there.)
        let _ = (fs::remove_file(folder.join("test.notes")), fs::remove_dir_all(folder.join("Export")));
        let mut app = app(&folder);
        app.turned(turns);
        app.resize(width, height);
        // Something on the pages: handwriting-like lines, a title, a keyword, a star, text.
        for (slot, kind, grey) in [(0, Pen::Fine, 0), (1, Pen::Ink, 0), (2, Pen::Marker, 0xcc)] {
            app.nibs[slot] = Nib { pen: kind, grey, ..app.nibs[slot] };
        }
        for line in 0..6 {
            let wave: Vec<Point> = (0..60).map(|i| (160 + 16 * i, 420 + 130 * line + ((i * 7 + line * 3) % 11 - 5) * 4)).collect();
            app.pen_pressure(30000);
            pen(&mut app, &wave);
        }
        app.tool = Tool::Lasso;
        pen(&mut app, &around((140, 380), (1140, 460)));
        app.act(Act::Title(Some(0)));
        pen(&mut app, &around((140, 510), (1140, 590)));
        app.act(Act::Ask(crate::app::Ask::Keyword));
        typed(&mut app, "allotment");
        key(&mut app, Key::Enter);
        app.act(Act::Ask(crate::app::Ask::Text(None)));
        typed(&mut app, "typed text sits on the page in the same typeface as the rest of the tablet.");
        key(&mut app, Key::Enter);
        let at = window(&app, (160, 1300));
        tap(&mut app, at);
        (0..13).for_each(|_| app.act(Act::Insert(true)));
        app.act(Act::Go(0));
        app.tool = Tool::Pen(1);
        let look = |app: &mut App, name: &str| {
            assert!(settled(app));
            for spot in app.spots().to_vec().iter().filter(|spot| spot.act != Act::None) {
                let Spot { rect, label, .. } = spot;
                assert!(rect.x >= 0 && rect.y >= 0 && rect.x + rect.w <= width && rect.y + rect.h <= height, "{side}{name}: {label:?} at {rect:?} is off the screen");
                assert!(rect.w >= 104 && rect.h >= 112, "{side}{name}: {label:?} at {rect:?} is too small to touch");
            }
            // With the bar at another edge than the top: no panel, strip or notice is on it.
            let bar = edge(app.side, width, height);
            for spot in app.spots().to_vec().iter().filter(|spot| app.side != Side::Top && !matches!(spot.act, Act::Bar(_))) {
                assert!(!overlap(Rect::new(spot.rect.x, spot.rect.y, spot.rect.w.max(1), spot.rect.h.max(1)), bar), "{side}{name}: {:?} at {:?} is on the bar", spot.label, spot.rect);
            }
            shot(app, &format!("{side}{name}"));
        };
        look(&mut app, "page");
        for (name, sheet) in [("pen", Sheet::Pen), ("eraser", Sheet::Eraser), ("lasso-paste", Sheet::Lasso), ("menu", Sheet::Menu), ("layers", Sheet::Layers), ("paper", Sheet::Paper), ("export", Sheet::Export), ("titles", Sheet::Titles), ("notebooks", Sheet::Files)] {
            app.act(Act::Show(sheet));
            look(&mut app, name);
        }
        app.act(Act::More(folder.join(format!("{long}.notes"))));
        look(&mut app, "notebook-more");
        app.act(Act::Remove(folder.join(format!("{long}.notes"))));
        look(&mut app, "notebook-delete");
        app.act(Act::Close);
        app.act(Act::Hold(Some(folder.join("Diary.notes"))));
        look(&mut app, "notebook-move");
        app.act(Act::Ask(crate::app::Ask::Rename(folder.join(format!("{long}.notes")))));
        look(&mut app, "rename");
        app.act(Act::Close);
        app.act(Act::Close);
        app.act(Act::Go(0));
        app.act(Act::Keywords);
        look(&mut app, "keywords");
        app.act(Act::Ask(crate::app::Ask::Search));
        typed(&mut app, "e");
        look(&mut app, "search");
        key(&mut app, Key::Enter);
        look(&mut app, "found");
        for (name, starred) in [("overview", false), ("starred-none", true)] {
            app.act(Act::Overview(starred));
            look(&mut app, name);
        }
        app.act(Act::Overview(false));
        app.act(Act::Select(true));
        app.act(Act::Mark(1));
        app.act(Act::Mark(2));
        look(&mut app, "overview-select");
        app.act(Act::DeletePage);
        look(&mut app, "delete-pages");
        app.act(Act::Close);
        app.act(Act::Select(false));
        app.act(Act::Close);
        // What the lasso holds, and what can be made of it.
        app.tool = Tool::Lasso;
        pen(&mut app, &around((140, 640), (1140, 720)));
        look(&mut app, "lasso");
        for (name, sheet) in [("title-looks", Sheet::Style), ("link", Sheet::Link)] {
            app.act(Act::Show(sheet));
            look(&mut app, name);
        }
        app.act(Act::LinkPage);
        look(&mut app, "link-page");
        app.act(Act::Close);
        app.act(Act::Export(crate::app::Out::Page));
        look(&mut app, "said");
        // The bar at the other edges: the page, the sheets next to it, what the lasso holds
        // and what is said clear of it.
        let free = window(&app, (700, 1350));
        tap(&mut app, free);
        for (place, word, _) in SIDES.into_iter().skip(1) {
            app.tool = Tool::Pen(1);
            app.act(Act::Side(place));
            look(&mut app, &format!("{word}-page"));
            for (name, sheet) in [("pen", Sheet::Pen), ("eraser", Sheet::Eraser), ("menu", Sheet::Menu), ("layers", Sheet::Layers), ("paper", Sheet::Paper), ("export", Sheet::Export), ("toolbar", Sheet::Bar)] {
                app.act(Act::Show(sheet));
                look(&mut app, &format!("{word}-{name}"));
            }
            app.act(Act::Close);
            app.tool = Tool::Lasso;
            pen(&mut app, &around((140, 640), (1140, 720)));
            app.act(Act::Export(crate::app::Out::Page));
            assert!(!app.said.is_empty() && has(&mut app, "Copy"));
            look(&mut app, &format!("{word}-lasso"));
            app.act(Act::Show(Sheet::Link));
            look(&mut app, &format!("{word}-link"));
            app.act(Act::Close);
            tap(&mut app, free);
            assert!(!has(&mut app, "Copy"));
        }
    }
    fs::remove_dir_all(folder).unwrap();
}

/// Where the bar of tools is on a screen of this size.
fn edge(side: Side, width: i32, height: i32) -> Rect {
    match side {
        Side::Top => Rect::new(0, 0, width, BAR),
        Side::Bottom => Rect::new(0, height - BAR, width, BAR),
        Side::Left => Rect::new(0, 0, BAR, height),
        Side::Right => Rect::new(width - BAR, 0, BAR, height),
    }
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// The bar of tools at each edge of the screen, upright and lying: set from the menu and kept;
/// the same buttons along it; the page, and what the screen driver may ink, is what it leaves;
/// the pen writes there and nowhere else, and changes nothing while it hovers.
#[test]
fn the_bar_at_every_edge() {
    let folder = folder("edges");
    let state = folder.join("state/notes.txt");
    for (width, height, turns) in [(PAGE.0, PAGE.1, 1), (PANEL.0, PANEL.1, 0)] {
        let _ = fs::remove_file(folder.join("test.notes"));
        let mut app = app(&folder);
        app.turned(turns);
        app.resize(width, height);
        app.state = Some(state.clone());
        // From the menu. Where "Redo" is at each edge: bar there, page with the bar elsewhere.
        let mut probes = Vec::new();
        for (side, word, shown) in SIDES {
            press(&mut app, "Menu");
            press(&mut app, "Toolbar");
            assert!(SIDES.iter().all(|(.., shown)| has(&mut app, shown)) && app.ink_request()[4] == 0);
            press(&mut app, shown);
            // It is there at once, the sheet is gone, and the file says so.
            assert!(app.side == side && app.spots().len() == 10 && app.ink_request()[4] > 0);
            assert!(fs::read_to_string(&state).unwrap().ends_with(&format!("\nbar={word}\n")));
            probes.push(find(&mut app, "Redo"));
        }
        for (n, (side, ..)) in SIDES.into_iter().enumerate() {
            app.act(Act::Side(side));
            let (area, bar, spots) = (app.area(), edge(side, width, height), app.spots().to_vec());
            let column = matches!(side, Side::Left | Side::Right);
            // The page is what the bar leaves: together they are the screen, and share nothing.
            assert!(area.w * area.h + bar.w * bar.h == width * height && !overlap(area, bar), "{side:?}");
            assert!(area.x >= 0 && area.y >= 0 && area.x + area.w <= width && area.y + area.h <= height);
            // The same buttons in the same order along the bar, each large enough to touch,
            // none on another, none on the page.
            assert_eq!(spots.iter().map(|spot| &spot.label[..]).collect::<Vec<_>>(), ["Close", "Pen 1", "Pen 2", "Pen 3", "Eraser", "Lasso", "Undo", "Redo", "Page number", "Menu"]);
            for (i, Spot { rect, label, .. }) in spots.iter().enumerate() {
                assert!(rect.w >= 130 && rect.h >= 130, "{side:?} {label}: {rect:?}");
                assert!(rect.x >= bar.x && rect.y >= bar.y && rect.x + rect.w <= bar.x + bar.w && rect.y + rect.h <= bar.y + bar.h && !overlap(*rect, area), "{side:?} {label}: {rect:?}");
                let last = spots[i.saturating_sub(1)].rect;
                assert!(i == 0 || if column { last.y + last.h <= rect.y && last.x == rect.x } else { last.x + last.w <= rect.x && last.y == rect.y }, "{side:?} {label}");
            }
            // Its line to the page is drawn where it ends, and the page begins white beside it.
            assert!(settled(&mut app));
            let (rule, beside): (Vec<Point>, Vec<Point>) = match side {
                Side::Top => (0..width).map(|x| ((x, BAR - 1), (x, BAR))).unzip(),
                Side::Bottom => (0..width).map(|x| ((x, height - BAR), (x, height - BAR - 1))).unzip(),
                Side::Left => (0..height).map(|y| ((BAR - 1, y), (BAR, y))).unzip(),
                Side::Right => (0..height).map(|y| ((width - BAR, y), (width - BAR - 1, y))).unzip(),
            };
            assert!(rule.iter().all(|&at| black(&app, at)) && beside.iter().filter(|&&at| black(&app, at)).count() < 40, "{side:?}");
            // What the screen driver is asked to ink is the page and nothing of the bar.
            let asked = |app: &App, at: Point| {
                let (request, at) = (app.ink_request().map(i32::from), turn(at, (width, height), turns));
                (request[0]..request[2]).contains(&at.0) && (request[1]..request[3]).contains(&at.1)
            };
            let request = app.ink_request().map(i32::from);
            assert!((request[2] - request[0]) * (request[3] - request[1]) == area.w * area.h && request[4] > 0, "{side:?}: {request:?}");
            assert!([(area.x, area.y), (area.x + area.w - 1, area.y), (area.x, area.y + area.h - 1), (area.x + area.w - 1, area.y + area.h - 1)].iter().all(|&at| asked(&app, at)));
            assert!(rule.iter().all(|&at| !asked(&app, at)) && spots.iter().all(|spot| !asked(&app, (spot.rect.x + spot.rect.w / 2, spot.rect.y + spot.rect.h / 2))));
            if turns == 0 {
                // Lying, the window is the panel.
                assert_eq!(request[..4], [area.x, area.y, area.x + area.w, area.y + area.h]);
            }
            // A hovering pen changes nothing, over the page or over the bar.
            let before = app.canvas.pixels.clone();
            app.ink_due = false;
            app.pen_near(true);
            for &at in probes.iter().chain(&[(width / 2, height / 2)]) {
                app.now += 5;
                app.pen_pressure(0);
                app.pen_move(at, turn(at, (width, height), turns + 3));
                assert_eq!(app.frame(), None);
            }
            app.pen_up();
            app.pen_near(false);
            assert!(app.frame().is_none() && app.canvas.pixels == before && !app.ink_due, "{side:?}");
            // Pressed where "Redo" is at this edge it writes nothing; where "Redo" is at
            // another edge there is page now, and it writes.
            for (m, &at) in probes.iter().enumerate() {
                let count = strokes(&app).len();
                app.pen_near(true);
                app.pen_pressure(30000);
                app.pen_move(at, turn(at, (width, height), turns + 3));
                app.pen_down(false);
                assert_eq!((app.writing(), asked(&app, at)), (m != n, m != n), "{side:?} at {at:?}");
                app.now += 5;
                app.pen_move((at.0 + 30, at.1 + 30), turn((at.0 + 30, at.1 + 30), (width, height), turns + 3));
                lift(&mut app);
                assert_eq!((strokes(&app).len(), black(&app, (at.0 + 15, at.1 + 15))), (count + (m != n) as usize, m != n), "{side:?} at {at:?}");
                assert!(settled(&mut app));
            }
            // A line from the page into the bar: while it is drawn nothing of the bar changes,
            // as with the driver's ink; and it is kept whole.
            let (from, to) = ((area.x + area.w / 2, area.y + area.h / 2), (bar.x + bar.w / 2, bar.y + bar.h / 2));
            let on_bar = |app: &App| (bar.y..bar.y + bar.h).flat_map(|y| (bar.x..bar.x + bar.w).map(move |x| app.canvas.get(x, y))).collect::<Vec<_>>();
            let (before, count) = (on_bar(&app), strokes(&app).len());
            app.pen_near(true);
            app.pen_move(from, turn(from, (width, height), turns + 3));
            app.pen_down(false);
            for step in 1..=10 {
                app.now += 5;
                let at = (from.0 + (to.0 - from.0) * step / 10, from.1 + (to.1 - from.1) * step / 10);
                app.pen_move(at, turn(at, (width, height), turns + 3));
                app.frame();
            }
            assert!(app.writing() && on_bar(&app) == before && black(&app, ((from.0 * 9 + to.0) / 10, (from.1 * 9 + to.1) / 10)), "{side:?}");
            lift(&mut app);
            assert!(strokes(&app).len() == count + 1 && strokes(&app)[count].points.last() == Some(&turn(to, (width, height), turns + 3)) && on_bar(&app) == before);
            assert!(settled(&mut app));
        }
    }
    // The next run has the bar where it was; a line that makes no sense means the top.
    let kept = fs::read_to_string(&state).unwrap();
    let mut next = App::new(folder.join("test.notes"), Book::new(), None);
    next.set_pens(&kept);
    assert!(kept.ends_with("bar=right\n") && next.side == Side::Right && next.pens_text() == kept);
    // So is the wish for smaller pictures, switched in the list of what can be exported.
    next.act(Act::Small);
    let mut third = App::new(folder.join("third.notes"), Book::new(), None);
    third.set_pens(&next.pens_text());
    assert!(next.small && third.small && next.pens_text().contains("pictures=small\n") && !kept.contains("pictures"));
    for broken in ["", "bar", "bar=", "bar=middle", "bar=left right", "bar=LEFT", "bar=\0", "bar left", "toolbar=left"] {
        let mut next = App::new(folder.join("test.notes"), Book::new(), None);
        next.set_pens(broken);
        assert_eq!(next.side, Side::Top, "{broken:?}");
    }
    next.set_pens("bar=nowhere\npen1=nib 23 255\nbar=bottom\n");
    assert!(next.side == Side::Bottom && next.nibs[0].pen == Pen::Nib);
    fs::remove_dir_all(folder).unwrap();
}

/// A notebook of ours has a Supernote copy next to it once it is left, written anew only
/// when the notebook changed; opened by the copy's name it is still ours. A copy that was
/// changed elsewhere is the notebook from then on: what is written on it then goes into it
/// as into any Supernote notebook.
#[test]
fn a_notebook_of_ours_has_a_supernote_copy() {
    let folder = folder("copy");
    let (ours, copy) = (folder.join("test.notes"), folder.join("test.note"));
    let mut first = app(&folder);
    pen(&mut first, &[(300, 300), (500, 800)]);
    tap(&mut first, CLOSE);
    let written = fs::read(&copy).unwrap();
    let read = snformat::Notebook::read(&written).unwrap();
    assert_eq!((read.pages.len(), read.pages[0].strokes().unwrap().len()), (1, 1));

    // By the copy's name (the lists show that one): our notebook, no paper. Left as it is,
    // the copy stays the file it was.
    let (file, book, note) = load(copy.clone()).unwrap();
    assert!(file == ours && book.paper.is_none() && note.is_none() && book.pages == first.book.pages);
    let mut again = App::new(file, book, note);
    again.turned(1);
    again.resize(PAGE.0, PAGE.1);
    tap(&mut again, CLOSE);
    assert!(fs::read(&copy).unwrap() == written);
    // Written on, it is a new copy with both lines.
    again.quit = false;
    pen(&mut again, &[(600, 300), (800, 800)]);
    tap(&mut again, CLOSE);
    let written = fs::read(&copy).unwrap();
    assert_eq!(snformat::Notebook::read(&written).unwrap().pages[0].strokes().unwrap().len(), 2);

    // A tablet adds a page to the copy: now that is the notebook, ours lies under its pages
    // as any Supernote one, what we had is put aside, and a line written on it is the third
    // of its first page when it is left.
    let mut theirs = snformat::Notebook::read(&written).unwrap();
    let blank = theirs.blank();
    theirs.pages.push(blank);
    let changed = theirs.write();
    assert!(changed != written);
    fs::write(&copy, &changed).unwrap();
    let (file, book, note) = load(copy.clone()).unwrap();
    assert!(file == ours && book.paper.is_some() && book.copy.is_none() && note.is_some_and(|note| note.pages.len() == 2));
    assert_eq!((book.pages.len(), book.pages.iter().all(|page| page.is_empty())), (2, true));
    assert!(folder.join(".test.notes.old").exists() && !ours.exists());
    let (file, book, note) = load(copy.clone()).unwrap();
    let mut on_theirs = App::new(file, book, note);
    on_theirs.turned(1);
    on_theirs.resize(PAGE.0, PAGE.1);
    pen(&mut on_theirs, &[(300, 1000), (500, 1200)]);
    tap(&mut on_theirs, CLOSE);
    let merged = snformat::Notebook::read(&fs::read(&copy).unwrap()).unwrap();
    assert_eq!((ours.exists(), merged.pages.len(), merged.pages[0].strokes().unwrap().len()), (false, 2, 3));
    assert!(fs::read(folder.join(".test.note.old")).unwrap() == changed);
    fs::remove_dir_all(folder).unwrap();
}

/// A notebook that a Nomad's own notes app wrote on, rubbed out in and moved a star in
/// (tried 2026-12-26, see `supernote`): two pages, the first with a line of each pen that
/// the tablet's eraser cut into pieces, the eraser's own path, a line of the tablet's pen, a
/// star, a hidden second layer with a line, a title, a keyword and two links.
const STOCK: &[u8] = include_bytes!("../fixtures/stock-edited-test.note");

/// The program with the Supernote notebook `name`.note of `folder` open, the screen upright.
fn on_note(folder: &PathBuf, name: &str) -> App {
    let (file, book, note) = load(folder.join(format!("{name}.note"))).unwrap();
    let mut app = App::new(file, book, note);
    app.now = 10_000;
    app.turned(1);
    app.resize(PAGE.0, PAGE.1);
    app.frame();
    app
}

/// The page as the window shows it, without the bar.
fn page_shown(app: &mut App) -> Vec<u32> {
    app.frame();
    app.canvas.pixels[(BAR * PAGE.0) as usize..].to_vec()
}

/// The names of what is in `folder`, in their order.
fn names(folder: &PathBuf) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// What is written on a Supernote notebook is in that notebook once it is left: as a stroke
/// a tablet can take up again and in the picture, with all else in the file as it was. The
/// notebook opens again as the paper, with nothing of ours on it and looking as it did.
#[test]
fn writing_goes_into_the_supernote_notebook() {
    let folder = folder("into");
    let path = folder.join("stock.note");
    fs::write(&path, STOCK).unwrap();
    let theirs = snformat::Notebook::read(STOCK).unwrap();
    // Opened and left: nothing is written, not even a file of ours.
    let mut app = on_note(&folder, "stock");
    // The tablet's ink has smoothed edges in the file and hard ones here: greys are left to pens.
    // (Below 0x10 is black on the panel, from 0xf0 on white.)
    let soft = |greys: &[u8]| greys.iter().filter(|grey| (0x10..0xf0).contains(*grey) && ![0x9d, 0xc9].contains(*grey)).count();
    let shown: Vec<u8> = page_shown(&mut app).iter().map(|&pixel| pixel as u8).collect();
    assert!(soft(&theirs.picture(0).unwrap()) > 1000 && soft(&shown) == 0, "{} of {}", soft(&shown), soft(&theirs.picture(0).unwrap()));
    tap(&mut app, CLOSE);
    assert!(fs::read(&path).unwrap() == STOCK && names(&folder) == ["stock.note"]);
    // Leafed through to the end and one on, which is a new page here; written on and taken
    // back: ours has a file now, the notebook is the file it was.
    app.quit = false;
    on(&mut app);
    on(&mut app);
    assert_eq!((app.book.page, app.book.pages.len()), (2, 3));
    app.act(Act::Go(0));
    pen(&mut app, &[(300, 1700), (700, 1700)]);
    tap(&mut app, UNDO);
    tap(&mut app, CLOSE);
    assert!(fs::read(&path).unwrap() == STOCK && names(&folder) == ["stock.note", "stock.notes"]);

    // A line on the first page.
    app.quit = false;
    pen(&mut app, &[(300, 1700), (700, 1700)]);
    let shown = page_shown(&mut app);
    tap(&mut app, CLOSE);
    let written = fs::read(&path).unwrap();
    let note = snformat::Notebook::read(&written).unwrap();
    // The other page, the header, the lists and the papers are what they were.
    assert!(note.pages.len() == 2 && note.pages[1] == theirs.pages[1]);
    assert!((&note.header, &note.footer, &note.items, &note.styles, &note.cover) == (&theirs.header, &theirs.footer, &theirs.items, &theirs.styles, &theirs.cover));
    // The first page has every record it had, byte for byte and in their order: the pieces
    // the tablet's eraser left, the eraser's path, the tablet's own line, the star. Ours is
    // one more, numbered after the highest, on the layer that was written on there.
    let (before, after) = (theirs.pages[0].block("TOTALPATH").unwrap(), note.pages[0].block("TOTALPATH").unwrap());
    assert!(after[4..].starts_with(&before[4..]));
    let (were, lines) = (theirs.pages[0].strokes().unwrap(), note.pages[0].strokes().unwrap());
    let ours = lines.last().unwrap();
    assert_eq!((lines.len(), ours.number, ours.page, ours.layer, ours.pen, ours.colour, ours.shown()), (were.len() + 1, 40, 1, 0, 10, 0, true));
    assert_eq!(lines.iter().filter(|line| line.colour == 255 || line.points.is_empty()).count(), 30);
    let ends = ours.pixels((1404, 1872));
    assert!((ends[0].0 - 300.0).abs() < 0.2 && (ends[0].1 - 1700.0).abs() < 0.2 && (ends[ends.len() - 1].0 - 700.0).abs() < 0.2);
    // Its fields, the other layer and the paper's lines are what they were, and its picture
    // is another only where the line is.
    assert!(note.pages[0].fields == theirs.pages[0].fields && note.pages[0].layers[1..] == theirs.pages[0].layers[1..] && note.pages[0].blocks.len() == 1);
    let (was, is) = (theirs.picture(0).unwrap(), note.picture(0).unwrap());
    let other: Vec<(usize, usize)> = (0..was.len()).filter(|&i| was[i] != is[i]).map(|i| (i % 1404, i / 1404)).collect();
    assert!(other.len() > 1500 && other.iter().all(|&(x, y)| (297..704).contains(&x) && (1697..1704).contains(&y) && is[y * 1404 + x] == 0), "{}", other.len());
    // The notebook as it was is kept, out of sight, and so is what we had written.
    assert_eq!(names(&folder), [".stock.note.old", ".stock.notes.old", "stock.note"]);
    assert!(fs::read(folder.join(".stock.note.old")).unwrap() == STOCK);

    // The program goes on with the notebook as the paper: nothing of ours on the pages, the
    // same picture. So it opens again; left as it is, it stays the file it is.
    assert!(app.book.pages.len() == 2 && app.book.pages.iter().all(|page| page.layers.iter().all(|layer| layer.strokes.is_empty()) && !page.taken));
    assert!(app.book.laid == Some(crate::book::print(&written)) && page_shown(&mut app) == shown);
    let mut again = on_note(&folder, "stock");
    assert!(again.book.pages == app.book.pages && again.book.to_text() == app.book.to_text() && again.file == app.file);
    assert!(again.book.pages[0].marks.len() == 4 && page_shown(&mut again) == shown);
    tap(&mut again, CLOSE);
    assert!(fs::read(&path).unwrap() == written && !folder.join("stock.notes").exists());
    // The line can be taken up here like any of the tablet's: rubbed out, it is gone from
    // the notebook, and the tablet's own records are still the bytes they were.
    again.quit = false;
    tap(&mut again, ERASER);
    pen(&mut again, &[(500, 1680), (500, 1720)]);
    assert!(again.book.open().taken && !black(&again, (500, 1700)));
    tap(&mut again, CLOSE);
    let note = snformat::Notebook::read(&fs::read(&path).unwrap()).unwrap();
    assert!(note.pages[0].block("TOTALPATH") == Some(before) && note.picture(0).unwrap() == was);
    assert!(fs::read(folder.join(".stock.note.old")).unwrap() == written);
    fs::remove_dir_all(folder).unwrap();
}

/// A Supernote notebook is not written when it is no longer the one that was opened, or
/// when something done here cannot be written into it as it is: then the writing stays in
/// our file next to it, as it was.
#[test]
fn a_supernote_notebook_that_cannot_take_the_writing_stays_as_it_is() {
    let folder = folder("stays");
    let (path, ours) = (folder.join("stock.note"), folder.join("stock.notes"));
    fs::write(&path, STOCK).unwrap();
    // While it is written on here, the cloud brings another one, with a page more.
    let mut app = on_note(&folder, "stock");
    pen(&mut app, &[(300, 1700), (700, 1700)]);
    let mut other = snformat::Notebook::read(STOCK).unwrap();
    let blank = other.blank();
    other.pages.push(blank);
    let changed = other.write();
    fs::write(&path, &changed).unwrap();
    tap(&mut app, CLOSE);
    assert!(fs::read(&path).unwrap() == changed && names(&folder) == ["stock.note", "stock.notes"] && strokes(&app).len() == 1);
    // Nor the next time: the pages were laid on the one before.
    let mut app = on_note(&folder, "stock");
    assert_eq!(strokes(&app).len(), 1);
    pen(&mut app, &[(300, 1750), (700, 1750)]);
    tap(&mut app, CLOSE);
    assert!(fs::read(&path).unwrap() == changed && Book::from_text(&fs::read_to_string(&ours).unwrap()).unwrap().pages[0].strokes().len() == 2);
    // Nor with a file of ours from before it said what the pages were laid on.
    fs::write(&path, STOCK).unwrap();
    fs::write(&ours, format!("notes 3\npaper {}\npage id=1 paper=0\nstroke 5 300,1700 700,1700\npage id=2 paper=1\n", path.display())).unwrap();
    let mut app = on_note(&folder, "stock");
    tap(&mut app, CLOSE);
    assert!(fs::read(&path).unwrap() == STOCK && ours.exists());
    // But one that holds only what opening the notebook laid is as good as laid now.
    fs::remove_file(&ours).unwrap();
    let app = on_note(&folder, "stock");
    app.book.save(&ours).unwrap();
    let before = fs::read_to_string(&ours).unwrap();
    let older: String = before.lines().filter(|line| !line.starts_with("laid ")).map(|line| format!("{line}\n")).collect();
    assert!(older.len() < before.len());
    fs::write(&ours, older).unwrap();
    let mut app = on_note(&folder, "stock");
    pen(&mut app, &[(300, 1700), (700, 1700)]);
    tap(&mut app, CLOSE);
    assert!(fs::read(&path).unwrap() != STOCK && names(&folder) == [".stock.note.old", ".stock.notes.old", "stock.note"]);
    fs::write(&path, STOCK).unwrap();
    [".stock.note.old", ".stock.notes.old"].iter().for_each(|old| fs::remove_file(folder.join(old)).unwrap());

    // A layer added here to a page of the tablet's is more than we write into it: the line
    // on it, and all else that was done, stays ours.
    let mut app = on_note(&folder, "stock");
    on(&mut app);
    pen(&mut app, &[(300, 1700), (700, 1700)]);
    back(&mut app);
    tap(&mut app, MENU);
    press(&mut app, "Layers");
    tap(&mut app, AWAY);
    app.act(Act::AddLayer);
    pen(&mut app, &[(300, 1750), (700, 1750)]);
    assert_eq!(app.book.open().layers.len(), 3);
    tap(&mut app, CLOSE);
    let kept = Book::from_text(&fs::read_to_string(&ours).unwrap()).unwrap();
    assert!(fs::read(&path).unwrap() == STOCK && names(&folder) == ["stock.note", "stock.notes"]);
    assert!(kept.pages[0].taken && kept.pages[0].layers[2].strokes.len() == 1 && kept.pages[1].strokes().len() == 1);
    // A Manta's larger page, and a page written on its side, are not written on either.
    for (name, equipment, side) in [("manta", "N5", false), ("side", "N6", true)] {
        let written = supernote(equipment, side);
        fs::write(folder.join(format!("{name}.note")), &written).unwrap();
        let mut app = on_note(&folder, name);
        pen(&mut app, &[(300, 1700), (700, 1700)]);
        tap(&mut app, CLOSE);
        assert!(fs::read(folder.join(format!("{name}.note"))).unwrap() == written && folder.join(format!("{name}.notes")).exists(), "{name}");
    }
    fs::remove_dir_all(folder).unwrap();
}

/// A Supernote notebook of four pages for a Nomad, each with a level line of its own and
/// the stroke for it: a title on the second, a link from the first to the third, a keyword
/// on the fourth.
fn four_pages() -> snformat::Notebook {
    use snformat::{get, rle, stroke, Item, Notebook, Stroke};
    let mut notebook = Notebook::new("N6");
    for number in 0..4 {
        let mut page = notebook.blank();
        let y = 300 + 100 * number;
        let mut ink = vec![rle::CLEAR; 1404 * 1872];
        (y - 2..y + 3).for_each(|y| ink[y * 1404 + 200..y * 1404 + 601].fill(rle::BLACK));
        page.layers[0].bitmap = Some(rle::encode(&ink));
        let mut line = Stroke::ink((1404, 1872), stroke::pen::NEEDLE, stroke::colour::BLACK, 500, &[(200.0, y as f32, 2000), (600.0, y as f32, 2000)]);
        line.page = number as u32 + 1;
        page.set_strokes(&[line]);
        notebook.pages.push(page);
    }
    let (file, third) = (get(&notebook.header, "FILE_ID").unwrap().to_string(), get(&notebook.pages[2].fields, "PAGEID").unwrap().to_string());
    notebook.items.push(Item::title(2, [190, 380, 420, 40], 1000000, rle::encode(&[rle::CLEAR; 420 * 40])));
    notebook.items.push(Item::keyword(4, [190, 580, 420, 40], "four"));
    notebook.items.push(Item::link(1, [190, 280, 420, 40], 0, "/storage/emulated/0/Note/pages.note", &file, &third, rle::encode(&[rle::CLEAR; 420 * 40])));
    notebook
}

/// Pages added, deleted, moved and copied here are that in the Supernote notebook: its own
/// pages keep their ids and all they hold, and its titles, keywords and links follow them.
#[test]
fn pages_of_a_supernote_notebook_added_removed_and_moved() {
    use snformat::get;
    let folder = folder("leaves");
    let path = folder.join("pages.note");
    let theirs = four_pages();
    fs::write(&path, theirs.write()).unwrap();
    let id = |page: &snformat::Page| get(&page.fields, "PAGEID").unwrap().to_string();
    let mut app = on_note(&folder, "pages");
    assert_eq!(app.book.pages[0].marks, [Mark { area: (190, 280, 610, 320), what: What::Link(Target::Page(3)) }]);
    // The second page goes; the third (now the second) to the front; a new page after it
    // with a line; a copy of the last page at the end.
    app.act(Act::Go(1));
    app.act(Act::DeletePage);
    app.act(Act::Yes);
    assert!(app.book.page == 1 && app.book.pages.len() == 3);
    app.act(Act::Shift(false));
    app.act(Act::Insert(true));
    pen(&mut app, &[(300, 1000), (700, 1000)]);
    app.act(Act::Go(3));
    app.act(Act::CopyPage);
    app.act(Act::PastePage);
    assert_eq!(app.book.pages.iter().map(|page| (page.id, page.paper)).collect::<Vec<_>>(), [(3, Some(2)), (5, None), (1, Some(0)), (4, Some(3)), (6, Some(3))]);
    tap(&mut app, CLOSE);

    let note = snformat::Notebook::read(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(note.pages.len(), 5);
    // The tablet's own pages as they were, in our order; the copy is the page with an id of
    // its own.
    assert!(note.pages[0] == theirs.pages[2] && note.pages[2] == theirs.pages[0] && note.pages[3] == theirs.pages[3]);
    let mut copy = note.pages[4].clone();
    assert!(id(&copy) != id(&theirs.pages[3]) && !note.pages[..4].iter().any(|page| id(page) == id(&copy)));
    snformat::set(&mut copy.fields, "PAGEID", id(&theirs.pages[3]));
    assert!(copy == theirs.pages[3]);
    // The new page: white paper, our line as a stroke of page 2 and in the picture.
    let new = &note.pages[1];
    let line = &new.strokes().unwrap()[0];
    assert_eq!((get(&new.fields, "PAGESTYLE"), line.page, line.number, new.strokes().unwrap().len()), (Some("style_white"), 2, 1, 1));
    assert!(!theirs.pages.iter().any(|page| id(page) == id(new)) && note.picture(1).unwrap()[1000 * 1404 + 500] == 0 && note.styles == theirs.styles);
    // The title went with its page; the link is on page 3 now and leads where it led; the
    // keyword is on page 4, and once more on the copy.
    assert_eq!(note.items.iter().map(|item| &item.key[..]).collect::<Vec<_>>(), ["KEYWORD_00040580", "KEYWORD_00050580", "LINKO_00030280019000400420"]);
    assert_eq!((get(&note.items[2].fields, "PAGEID"), get(&note.items[0].fields, "KEYWORDPAGE"), note.items[1].word().as_deref()), (Some(&id(&theirs.pages[2])[..]), Some("4"), Some("four")));
    assert!(note.items[2].fields == theirs.items[2].fields && note.items[2].data == theirs.items[2].data);
    // Opened again: five pages of paper, the link to what is now the first.
    let again = on_note(&folder, "pages");
    assert_eq!(again.book.pages.iter().map(|page| (page.paper, page.is_empty() || !page.marks.is_empty())).collect::<Vec<_>>(), (0..5).map(|index| (Some(index), true)).collect::<Vec<_>>());
    assert_eq!(again.book.pages[2].marks, [Mark { area: (190, 280, 610, 320), what: What::Link(Target::Page(again.book.pages[0].id)) }]);
    assert!(black(&again, (400, 500)) && fs::read(folder.join(".pages.note.old")).unwrap() == theirs.write());
    fs::remove_dir_all(folder).unwrap();
}

/// On a page whose strokes were taken (the eraser or the lasso came to it), the Supernote
/// notebook follows: a line rubbed out here is gone from its strokes and its picture, one
/// moved here is written anew, and what was not touched stays the tablet's own record and
/// ink, as does what cannot be taken at all.
#[test]
fn rubbed_out_and_moved_in_the_supernote_notebook() {
    let folder = folder("taken");
    let path = folder.join("stock.note");
    fs::write(&path, STOCK).unwrap();
    let theirs = snformat::Notebook::read(STOCK).unwrap();
    let were = theirs.pages[0].strokes().unwrap();
    let mut app = on_note(&folder, "stock");
    // The lasso comes to the page and lets go again: its strokes are ours now, and none is
    // another than it was, so the notebook stays the file it is.
    tap(&mut app, LASSO);
    pen(&mut app, &around((370, 1240), (830, 1640)));
    tap(&mut app, AWAY);
    assert!(app.book.open().taken && strokes(&app).len() == 2);
    on(&mut app);
    back(&mut app);
    tap(&mut app, CLOSE);
    assert!(fs::read(&path).unwrap() == STOCK && fs::read_to_string(folder.join("stock.notes")).unwrap().contains("page id=1 paper=0 taken\n"));
    // The tablet's own line (its number 7, down the right of the page) is rubbed out; its
    // star (39) is moved 150 pixels down with the lasso.
    app.quit = false;
    tap(&mut app, ERASER);
    pen(&mut app, &[(1100, 1126), (1180, 1126)]);
    assert!(strokes(&app).len() == 1 && !black(&app, (1140, 1126)));
    tap(&mut app, LASSO);
    pen(&mut app, &around((370, 1240), (830, 1640)));
    pen(&mut app, &[(600, 1450), (600, 1525), (600, 1600)]);
    let star = strokes(&app)[0].clone();
    assert!(star.star && star.points[0].1 > 1400);
    tap(&mut app, AWAY);
    let shown = page_shown(&mut app);
    tap(&mut app, CLOSE);

    let note = snformat::Notebook::read(&fs::read(&path).unwrap()).unwrap();
    let lines = note.pages[0].strokes().unwrap();
    // All the tablet's records but the two, as they were and in their order; then our star.
    let stay: Vec<&snformat::Stroke> = were.iter().filter(|line| ![7, 39].contains(&line.number)).collect();
    assert!(lines.len() == stay.len() + 1 && lines.iter().zip(&stay).all(|(line, stay)| line == *stay));
    let new = lines.last().unwrap();
    assert_eq!((new.number, &new.kind[..], new.layer, new.shown()), (40, "fiveStarsSignal", 0, true));
    let corner = new.pixels((1404, 1872))[0];
    assert!((corner.0 - star.points[0].0 as f32).abs() < 0.2 && (corner.1 - star.points[0].1 as f32).abs() < 0.2);
    // One star is named, the new one; the hidden layer, the lists and the other page stay.
    assert!(note.pages[0].stars().len() == 1 && note.pages[0].stars() != theirs.pages[0].stars());
    assert!(note.pages[0].layers[1..] == theirs.pages[0].layers[1..] && note.items == theirs.items && note.pages[1] == theirs.pages[1]);
    assert_eq!(snformat::get(&note.pages[0].fields, "LAYERINFO"), snformat::get(&theirs.pages[0].fields, "LAYERINFO"));
    // The picture: the line is gone, the star is where it went, and the pieces the tablet's
    // eraser left are what they were, pixel for pixel.
    let (was, is) = (theirs.picture(0).unwrap(), note.picture(0).unwrap());
    let at = |picture: &[u8], x: usize, y: usize| picture[y * 1404 + x];
    assert!(at(&was, 1140, 1126) < 100 && !(1100..1180).any(|x| at(&is, x, 1126) < 200));
    assert!((180..760).all(|x| (380..760).all(|y| at(&was, x, y) == at(&is, x, y))));
    let dark = |picture: &[u8], rows: std::ops::Range<usize>| rows.flat_map(|y| (370..830).map(move |x| (x, y))).filter(|&(x, y)| at(picture, x, y) < 100).count();
    // (The tablet's lasso left this star as wide as we had drawn it and says it is two pixels
    // wide: of the ink outside that some stays, here as there.)
    assert!(dark(&was, 1240..1400) > 1500 && dark(&is, 1240..1400) < 400 && dark(&is, 1400..1790) > 1500);
    // Opened again it looks as it did when it was left, but for the smoothed edges of the
    // tablet's ink, which our strokes of it did not have; and the star counts as one.
    let mut again = on_note(&folder, "stock");
    let unlike = page_shown(&mut again).iter().zip(&shown).filter(|(a, b)| (**a as u8).abs_diff(**b as u8) > 0x60).count();
    assert!(unlike < 400 && !again.book.open().taken, "{unlike} pixels differ");
    tap(&mut again, MENU);
    press(&mut again, "Starred pages");
    assert_eq!(labels(&mut again)[0], "Page 1");
    fs::remove_dir_all(folder).unwrap();
}

/// Two lines that cross: with one rubbed out here, the other is whole in the Supernote
/// notebook's picture, and still the record it was.
#[test]
fn a_line_rubbed_out_leaves_the_one_it_crossed() {
    let folder = folder("cross");
    let mut first = app(&folder);
    pen(&mut first, &[(300, 600), (900, 600)]);
    pen(&mut first, &[(600, 300), (600, 900)]);
    tap(&mut first, CLOSE);
    // The Supernote copy of a notebook of ours stands in for one of a tablet's.
    let path = folder.join("cross.note");
    fs::rename(folder.join("test.note"), &path).unwrap();
    let theirs = snformat::Notebook::read(&fs::read(&path).unwrap()).unwrap();
    let mut app = on_note(&folder, "cross");
    tap(&mut app, ERASER);
    pen(&mut app, &[(580, 400), (620, 400)]);
    assert_eq!(strokes(&app).len(), 1);
    tap(&mut app, CLOSE);
    let note = snformat::Notebook::read(&fs::read(&path).unwrap()).unwrap();
    assert!(note.pages[0].strokes().unwrap() == theirs.pages[0].strokes().unwrap()[..1]);
    let (was, is) = (theirs.picture(0).unwrap(), note.picture(0).unwrap());
    // The level line is what it was, where the other crossed it too; the other is gone.
    assert!((0..1404).all(|x| (598..603).all(|y| was[y * 1404 + x] == is[y * 1404 + x])) && is[600 * 1404 + 600] == 0);
    assert!(was[400 * 1404 + 600] == 0 && is.iter().enumerate().all(|(i, &grey)| grey == 255 || (598..603).contains(&(i / 1404))));
    fs::remove_dir_all(folder).unwrap();
}

/// Titles, keywords and links made here are in the Supernote notebook's lists, next to the
/// tablet's own, which stay as they are unless they were taken off here; typed text and how
/// a title is set off are in its picture; a star drawn here is a star there.
#[test]
fn marks_go_into_the_supernote_notebook() {
    use snformat::get;
    let folder = folder("marks");
    let path = folder.join("stock.note");
    fs::write(&path, STOCK).unwrap();
    let theirs = snformat::Notebook::read(STOCK).unwrap();
    let mut app = on_note(&folder, "stock");
    on(&mut app);
    // On the second page: a line with a title, white on black; a line with a keyword; a
    // line with a link to the first page; a star; typed text.
    for y in [600, 800, 1000] {
        pen(&mut app, &[(300, y), (700, y)]);
    }
    pen(&mut app, &[(700, 1200), (850, 1600), (480, 1340), (920, 1340), (550, 1600), (700, 1200)]);
    tap(&mut app, LASSO);
    for (y, act) in [(600, Act::Title(Some(2))), (800, Act::Ask(crate::app::Ask::Keyword)), (1000, Act::LinkPage)] {
        pen(&mut app, &around((250, y - 40), (750, y + 40)));
        app.act(act.clone());
        match act {
            Act::LinkPage => press(&mut app, "Page 1"),
            Act::Ask(_) => {
                typed(&mut app, "word");
                key(&mut app, Key::Enter);
            }
            _ => {}
        }
    }
    tap(&mut app, MENU);
    press(&mut app, "Add text");
    typed(&mut app, "typed");
    key(&mut app, Key::Enter);
    tap(&mut app, (300, 400));
    let made = app.book.open().marks.clone();
    assert_eq!((made.len(), app.book.open().taken, strokes(&app).len()), (4, true, 5));
    // On the first page the tablet's keyword is taken off, and a line is written.
    back(&mut app);
    app.book.edit(false).marks.remove(1);
    tap(&mut app, PEN[1]);
    pen(&mut app, &[(300, 1700), (700, 1700)]);
    assert!(!app.book.open().taken && strokes(&app).len() == 1);
    let shown = page_shown(&mut app);
    tap(&mut app, CLOSE);

    let written = fs::read(&path).unwrap();
    let note = snformat::Notebook::read(&written).unwrap();
    // The tablet's title and links as they were, its keyword gone; ours after them, each
    // sort by its place.
    let keys: Vec<&str> = note.items.iter().map(|item| &item.key[..]).collect();
    assert_eq!(keys, ["TITLE_000103990199", "TITLE_000205980298", "KEYWORD_00020798", "LINKO_00010587018700670427", "LINKO_00010700020000410401", "LINKO_00020998029800050405"]);
    assert!(note.items[0] == theirs.items[0] && note.items[3..5] == theirs.items[2..]);
    let link = &note.items[5];
    assert_eq!((get(&note.items[1].fields, "TITLESTYLE"), note.items[2].word().as_deref(), get(&link.fields, "LINKTYPE")), (Some("1000254"), Some("word"), Some("0")));
    assert_eq!((get(&link.fields, "PAGEID"), get(&link.fields, "LINKFILEID")), (get(&note.pages[0].fields, "PAGEID"), get(&theirs.header, "FILE_ID")));
    // The second page: the tablet's line and four of ours as strokes, and a star that is
    // named; in the picture the title is white on black and the text is there, while the
    // keyword has no frame and the link no line under it, which are drawn from the lists.
    let lines = note.pages[1].strokes().unwrap();
    assert_eq!((lines.len(), &lines[1].kind[..], note.pages[1].stars().len(), lines[0] == theirs.pages[1].strokes().unwrap()[0]), (5, "fiveStarsSignal", 1, true));
    let picture = note.picture(1).unwrap();
    let at = |x: usize, y: usize| picture[y * 1404 + x];
    assert!(at(500, 600) > 250 && at(500, 590) == 0 && at(500, 800) == 0 && at(500, 1000) == 0);
    assert!(!(790..797).chain(804..812).any(|y| at(654, y) < 250) && !(1003..1010).any(|y| at(654, y) < 250));
    let (left, top, right, bottom) = made[3].area;
    assert!((top..bottom).flat_map(|y| (left..right).map(move |x| (x as usize, y as usize))).filter(|&(x, y)| at(x, y) < 100).count() > 200);

    // Opened again: the marks are the lists', the title looks as it did, the text is picture.
    let mut again = on_note(&folder, "stock");
    assert_eq!(again.book.pages[0].marks.len(), 3);
    let marks = &again.book.pages[1].marks;
    assert_eq!(marks.iter().map(|mark| mark.area).collect::<Vec<_>>(), made[..3].iter().map(|mark| mark.area).collect::<Vec<_>>());
    assert_eq!((&marks[0].what, &marks[1].what, &marks[2].what), (&What::Title(4), &What::Keyword("word".into()), &What::Link(Target::Page(again.book.pages[0].id))));
    assert!(page_shown(&mut again) == shown);
    on(&mut again);
    assert!(settled(&mut again));
    assert_eq!([(500, 590), (500, 600), (654, 794), (654, 1004)].map(|at| black(&again, at)), [true, false, true, true]);
    // Left again, with the marks in a file of ours now: they are the lists', nothing is new.
    tap(&mut again, CLOSE);
    assert!(folder.join("stock.notes").exists() && fs::read(&path).unwrap() == written);
    fs::remove_dir_all(folder).unwrap();
}

/// The owner's notebooks, if SUPERNOTE_FIXTURES names folders of them (see
/// `real_supernote_notebooks_open`), each as a copy in a folder of the test's own: one that
/// nothing was done to is the notebook it was; a line written on its first and its last page
/// is in the file once it is left, with every other page, and all else on those two, what
/// it was. Prints counts and times with `--nocapture`, and nothing of what is in them.
#[test]
fn real_supernote_notebooks_are_written_on() {
    let folders = env::var("SUPERNOTE_FIXTURES").unwrap_or_default();
    let mut paths: Vec<PathBuf> = folders.split(':').filter(|f| !f.is_empty()).flat_map(|f| fs::read_dir(f).into_iter().flatten().flatten()).map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|e| e == "note")).collect();
    paths.sort();
    let (mut notebooks, mut same, mut merged, mut kept, mut pages, mut untouched, mut records, mut rubbed) = (0, 0, 0, 0, 0, 0, 0, 0);
    // The copy goes when the test is done with it, however it ends.
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    for path in paths {
        let folder = folder("written");
        let _gone = Gone(folder.clone());
        let (copy, bytes) = (folder.join("real.note"), fs::read(&path).unwrap());
        fs::write(&copy, &bytes).unwrap();
        let clock = std::time::Instant::now();
        let mut app = on_note(&folder, "real");
        let opening = clock.elapsed();
        let theirs = snformat::Notebook::read(&bytes).unwrap();
        // Nothing done: the notebook it was, to the last field.
        let book = load(copy.clone()).unwrap().1;
        let merge = |pages: &[crate::book::Page]| crate::supernote::merge(pages, &theirs, "real", &folder, |_| None);
        assert!(merge(&book.pages).is_ok_and(|merged| merged == theirs), "notebook {notebooks}");
        // Nor with every page taken, as the eraser or the lasso take one, and kept as text.
        let mut taken = Book::from_text(&book.to_text()).unwrap();
        (0..taken.pages.len()).for_each(|index| crate::supernote::take(&mut taken.pages[index], &theirs, index));
        let taken = Book::from_text(&taken.to_text()).unwrap();
        assert!(merge(&taken.pages).is_ok_and(|merged| merged == theirs), "notebook {notebooks}");
        same += 1;
        // With the first line of every page rubbed out: that record is gone from the page,
        // and no other record is another than it was.
        let mut fewer = taken.pages.clone();
        fewer.iter_mut().filter_map(|page| page.layers.iter_mut().find(|layer| !layer.strokes.is_empty())).for_each(|layer| drop(layer.strokes.remove(0)));
        for (index, (page, was)) in merge(&fewer).unwrap().pages.iter().zip(&theirs.pages).enumerate() {
            let (before, after) = (was.strokes().unwrap_or_default(), page.strokes().unwrap_or_default());
            if taken.pages[index].layers.iter().all(|layer| layer.strokes.is_empty()) {
                assert!(page == was, "notebook {notebooks} page {index}");
                continue;
            }
            let mut rest = before.iter();
            assert!(after.len() + 1 == before.len() && after.iter().all(|line| rest.any(|was| was == line)), "notebook {notebooks} page {index}");
            assert!(page.blocks.len() == was.blocks.len() && page.fields.len() <= was.fields.len() && page.layers.len() == was.layers.len(), "notebook {notebooks} page {index}");
            rubbed += 1;
        }
        let last = theirs.pages.len() - 1;
        let touched = if last == 0 { vec![0] } else { vec![0, last] };
        for &page in &touched {
            app.act(Act::Go(page));
            pen(&mut app, &[(300, 1700), (700, 1700)]);
        }
        let shown = page_shown(&mut app);
        let clock = std::time::Instant::now();
        app.copy();
        let leaving = clock.elapsed();
        let written = fs::read(&copy).unwrap();
        println!("notebook {notebooks}: {} pages, {:.1} MB; opened in {opening:.0?}, written back in {leaving:.0?}{}", last + 1, bytes.len() as f64 / 1e6, if written == bytes { " (left as it was)" } else { "" });
        notebooks += 1;
        if written == bytes {
            // Not written: the lines are still ours.
            assert!(folder.join("real.notes").exists() && !folder.join(".real.note.old").exists());
            kept += 1;
            continue;
        }
        let note = snformat::Notebook::read(&written).unwrap();
        assert!(note.pages.len() == last + 1 && (&note.header, &note.footer, &note.items, &note.styles, &note.cover) == (&theirs.header, &theirs.footer, &theirs.items, &theirs.styles, &theirs.cover), "notebook {notebooks}");
        for (index, (page, was)) in note.pages.iter().zip(&theirs.pages).enumerate() {
            pages += 1;
            if !touched.contains(&index) {
                assert!(page == was, "notebook {notebooks} page {index}");
                untouched += 1;
                continue;
            }
            // The fields, the recognised text, the other layers: what they were. The strokes:
            // the ones before, byte for byte, and ours. The picture: another where the line is.
            let rest = |page: &snformat::Page| page.blocks.iter().filter(|(key, _)| key != "TOTALPATH").cloned().collect::<Vec<_>>();
            assert!(page.fields == was.fields && page.layers[1..] == was.layers[1..] && rest(page) == rest(was), "notebook {notebooks} page {index}");
            let (before, after) = (was.block("TOTALPATH").map_or(vec![0; 4], <[u8]>::to_vec), page.block("TOTALPATH").unwrap());
            let count = u32::from_le_bytes(before[..4].try_into().unwrap());
            assert!(after[4..].starts_with(&before[4..]) && after[..4] == (count + 1).to_le_bytes() && page.strokes().is_some(), "notebook {notebooks} page {index}");
            records += count;
            let (a, b) = (theirs.picture(index).unwrap(), note.picture(index).unwrap());
            assert!((0..a.len()).all(|i| a[i] == b[i] || (297..704).contains(&(i % 1404)) && (1697..1704).contains(&(i / 1404))) && b[1700 * 1404 + 500] == 0, "notebook {notebooks} page {index}");
        }
        // The notebook before is kept; opened again it is the paper, and looks as it did.
        assert!(fs::read(folder.join(".real.note.old")).unwrap() == bytes && !folder.join("real.notes").exists());
        assert!(app.book.pages.iter().all(|page| page.is_empty() || !page.marks.is_empty()) && page_shown(&mut app) == shown, "notebook {notebooks}");
        merged += 1;
    }
    println!("{notebooks} notebooks: {same} the same when nothing was done, taken or not; a line rubbed out of {rubbed} pages left their other records as they were; {merged} written on and read back, {kept} left as they were; of {pages} pages {untouched} are the model they were, and the {records} records of the others stayed byte for byte");
}
/// The password that is right in these tests; nothing in the program knows one.
fn sesame(typed: &str) -> bool {
    typed == "sesame"
}

/// A folder with a notebook of ours (`test`, by `app`) and what the Supernote software has
/// locked, as `ui::lock` is told of it: a Supernote notebook `diary` with a line on its page
/// and a keyword written on it here, a notebook of ours `mine` with its Supernote copy, and
/// `other`, writing of ours that lies on `diary` from under another name.
fn locked_things(test: &str) -> PathBuf {
    let folder = folder(test);
    fs::write(folder.join("diary.note"), supernote("N6", false)).unwrap();
    let mut on_it = Book::new();
    on_it.pages[0].marks.push(Mark { area: (100, 100, 300, 160), what: What::Keyword("hidden".into()) });
    on_it.save(&folder.join("diary.notes")).unwrap();
    let mut other = Book::new();
    other.paper = Some(folder.join("diary.note").to_string_lossy().into_owned());
    other.lay_paper(1);
    other.save(&folder.join("other.notes")).unwrap();
    fs::write(folder.join("mine.notes"), "notes 2\npage\nstroke 5 1,2 3,4\n").unwrap();
    fs::write(folder.join(ui::lock::LIST), "diary.note\nmine.note\n").unwrap();
    folder
}

/// Every file in `folder`, and in the folders in it.
fn all_files(folder: &std::path::Path) -> Vec<PathBuf> {
    let inside = fs::read_dir(folder).unwrap().flatten().map(|entry| entry.path());
    inside.flat_map(|path| if path.is_dir() { all_files(&path) } else { vec![path] }).collect()
}

#[test]
fn a_locked_notebook_stays_shut_where_no_password_can_be_checked() {
    let folder = locked_things("locked-shut");
    let before: Vec<(PathBuf, Vec<u8>)> = all_files(&folder).into_iter().filter(|file| !file.ends_with(ui::lock::LIST)).map(|file| (file.clone(), fs::read(file).unwrap())).collect();
    assert_eq!(before.len(), 4);
    // By its own name, by the name of what was written on it, and from under another name.
    for name in ["diary.note", "diary.notes", "other.notes", "mine.notes", "mine.note"] {
        assert_eq!(load(folder.join(name)).err().as_deref(), Some(crate::app::LOCKED), "{name}");
    }
    // No small picture of it, and no Supernote copy; the notebook beside it gets its copy.
    let args = |file: &str, out: &str| [folder.join(file).into_os_string(), folder.join(out).into_os_string(), "258".into(), "344".into()];
    for name in ["diary.note", "diary.notes", "other.notes", "mine.notes"] {
        assert!(crate::thumb(&args(name, "small.ppm")).is_err() && !folder.join("small.ppm").exists() && !folder.join("small.ppm.part").exists(), "{name}");
    }
    fs::write(folder.join("plain.notes"), "notes 2\npage\nstroke 5 1,2 3,4\n").unwrap();
    crate::copy(&[folder.join("mine.notes").into_os_string(), folder.join("plain.notes").into_os_string()]).unwrap();
    assert!(folder.join("plain.note").exists() && !folder.join("mine.note").exists());

    // In the program: as the program is built, nothing checks a password.
    let mut app = app(&folder);
    assert!(app.check.is_none());
    pen(&mut app, &[(200, 900), (600, 900)]);
    let shut = |app: &mut App, name: &str| {
        assert_eq!((app.said.clone(), app.file.clone(), app.book.paper.clone()), (ui::lock::shut(name), folder.join("test.notes"), None), "{name}");
        assert!(labels(app).contains(&app.said) && !has(app, "Locked notebook") && !black(app, (400, 300)) && strokes(app).len() == 1);
    };
    // From the list of notebooks, where it has a lock for a picture.
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    assert_eq!(labels(&mut app), ["diary", "More for diary", "mine", "More for mine", "other", "More for other", "plain", "More for plain", "test", "More for test"]);
    shot(&mut app, "locked-list");
    for name in ["diary", "mine", "other"] {
        press(&mut app, name);
        shut(&mut app, name);
    }
    shot(&mut app, "locked-shut");
    // Not renamed, moved, copied or deleted from here: there is no menu for it.
    for name in ["diary", "mine"] {
        press(&mut app, &format!("More for {name}"));
        assert!(app.said == ui::lock::kept(name) && !has(&mut app, "Copy") && !has(&mut app, "Rename"), "{name}");
    }
    press(&mut app, "Back");
    // By a link from another notebook.
    app.book.pages[0].marks.push(Mark { area: (150, 350, 650, 450), what: What::Link(Target::File(folder.join("diary.note").to_string_lossy().into_owned())) });
    app.touch_down(1, (400, 395));
    app.touch_up(1);
    app.frame();
    shut(&mut app, "diary");
    // A search finds its name, which the list shows anyway, and nothing of what is in it.
    for (words, found) in [("hidden", "Nothing found for “hidden”"), ("diar", "diary")] {
        tap(&mut app, MENU);
        press(&mut app, "Search");
        typed(&mut app, words);
        key(&mut app, Key::Enter);
        assert_eq!(labels(&mut app), [found], "{words}");
        if found == "diary" {
            press(&mut app, "diary");
            shut(&mut app, "diary");
        }
        press(&mut app, "Back");
    }
    // A locked folder does not show what is in it.
    fs::create_dir_all(folder.join("Private")).unwrap();
    fs::write(folder.join("Private/inside.notes"), "notes 2\npage\n").unwrap();
    fs::write(folder.join(ui::lock::LIST), "diary.note\nmine.note\nPrivate\n").unwrap();
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    press(&mut app, "Private");
    assert!(app.said == ui::lock::shut("Private") && !has(&mut app, "inside") && has(&mut app, "diary"));
    press(&mut app, "More for Private");
    assert!(app.said == ui::lock::kept("Private") && !has(&mut app, "Rename"));
    press(&mut app, "Back");
    tap(&mut app, CLOSE);
    // Nothing that was locked was changed, renamed or added to.
    for (file, bytes) in before {
        assert!(fs::read(&file).unwrap() == bytes, "{}", file.display());
    }
    assert!(!folder.join("mine.note").exists());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_locked_notebook_asks_for_its_password_at_every_way_in() {
    let folder = locked_things("locked-asks");
    let mut app = app(&folder);
    app.check = Some(sesame);
    pen(&mut app, &[(200, 900), (600, 900)]);
    // Nothing of the notebook is there while its password is asked for: the one that was
    // open is still the program's.
    let asks = |app: &mut App| {
        assert!(has(app, "Locked notebook") && has(app, "Cancel") && has(app, "Open") && !has(app, "Done"));
        assert!(app.file == folder.join("test.notes") && app.book.paper.is_none() && strokes(app).len() == 1);
    };
    let give = |app: &mut App, word: &str| {
        typed(app, word);
        press(app, "Open");
    };
    // From the list. The letters are dots: another word as long looks the same.
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    press(&mut app, "diary");
    asks(&mut app);
    assert!(has(&mut app, "“diary” is locked. Type the password that locks files in the Supernote software."));
    typed(&mut app, "abcdef");
    app.frame();
    let dots = app.canvas.pixels.clone();
    shot(&mut app, "locked-password");
    // Cancel: back in the list, and what was typed is gone.
    press(&mut app, "Cancel");
    assert!(has(&mut app, "Notebooks") && app.file == folder.join("test.notes"));
    press(&mut app, "diary");
    typed(&mut app, "sesame");
    app.frame();
    assert!(app.canvas.pixels == dots);
    press(&mut app, "Cancel");
    // A wrong one is said so, plainly, and wiped: the right one typed in two halves is two wrong ones.
    press(&mut app, "diary");
    for half in ["ses", "ame", ""] {
        give(&mut app, half);
        assert_eq!(app.said, "Wrong password. Try again.");
        asks(&mut app);
    }
    shot(&mut app, "locked-wrong");
    // The right one opens it: the tablet's line, and the keyword written on it here.
    give(&mut app, "sesame");
    assert!(app.file == folder.join("diary.notes") && app.book.paper.is_some() && black(&app, (400, 300)) && app.said.is_empty() && labels(&mut app).is_empty());
    assert_eq!(app.book.open().marks.len(), 1);
    // Only until it is closed: from another notebook it asks again. Enter is Open.
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    press(&mut app, "test");
    assert_eq!(app.file, folder.join("test.notes"));
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    for name in ["other", "mine"] {
        press(&mut app, name);
        asks(&mut app);
        press(&mut app, "Cancel");
    }
    // Writing of ours that lies on it from under another name: the same password.
    press(&mut app, "other");
    typed(&mut app, "sesame");
    key(&mut app, Key::Enter);
    assert!(app.file == folder.join("other.notes") && black(&app, (400, 300)));
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    press(&mut app, "test");

    // By a link: asked, and then the way back is there as after any link.
    app.book.pages[0].marks.push(Mark { area: (150, 350, 650, 450), what: What::Link(Target::File(folder.join("diary.note").to_string_lossy().into_owned())) });
    let link = |app: &mut App| {
        app.touch_down(1, (400, 395));
        app.touch_up(1);
        app.frame();
    };
    link(&mut app);
    asks(&mut app);
    press(&mut app, "Cancel");
    assert!(app.file == folder.join("test.notes") && labels(&mut app).is_empty());
    link(&mut app);
    give(&mut app, "sesame");
    assert_eq!(app.file, folder.join("diary.notes"));
    tap(&mut app, MENU);
    press(&mut app, "Back to the link");
    assert_eq!(app.file, folder.join("test.notes"));
    // And the way back into a locked one asks too.
    link(&mut app);
    give(&mut app, "sesame");
    tap(&mut app, MENU);
    press(&mut app, "Notebooks");
    press(&mut app, "test");
    assert_eq!(app.file, folder.join("test.notes"));
    // From a search, by its name.
    tap(&mut app, MENU);
    press(&mut app, "Search");
    typed(&mut app, "diar");
    key(&mut app, Key::Enter);
    press(&mut app, "diary");
    asks(&mut app);
    give(&mut app, "sesame");
    assert_eq!(app.file, folder.join("diary.notes"));
    tap(&mut app, CLOSE);

    // Started with it, as the home screen does: the question and nothing else. Cancel ends
    // the program; nothing was read, made or saved.
    let start = |path: &str| {
        let mut app = App::locked(folder.join(path), sesame);
        app.now = 10_000;
        app.turned(1);
        app.resize(PAGE.0, PAGE.1);
        app.frame();
        assert!(has(&mut app, "Locked notebook") && has(&mut app, "Open") && app.file == PathBuf::new() && app.book.pages.len() == 1 && app.book.open().is_empty() && !app.quit);
        app
    };
    let files = all_files(&folder).len();
    let mut cancelled = start("diary.note");
    give(&mut cancelled, "sesam");
    assert!(cancelled.said == "Wrong password. Try again." && !cancelled.quit);
    press(&mut cancelled, "Cancel");
    assert!(cancelled.quit && cancelled.file == PathBuf::new() && all_files(&folder).len() == files);
    let mut opened = start("diary.note");
    give(&mut opened, "sesame");
    assert!(opened.file == folder.join("diary.notes") && black(&opened, (400, 300)) && !opened.quit);
    // Its list of notebooks is the folder it is in.
    tap(&mut opened, MENU);
    press(&mut opened, "Notebooks");
    assert!(has(&mut opened, "test") && has(&mut opened, "diary"));

    // The password is in no file.
    for file in all_files(&folder) {
        let bytes = fs::read(&file).unwrap();
        assert!(!bytes.windows(6).any(|window| window == b"sesame"), "{}", file.display());
    }
    fs::remove_dir_all(folder).unwrap();
}

/// The shutter over the notebook.
mod shutter;

#[test]
fn what_was_written_into_a_supernote_notebook_stays_when_more_is_written() {
    let folder = folder("twice");
    let path = folder.join("stock.note");
    fs::write(&path, STOCK).unwrap();
    let lines = |page: usize| snformat::Notebook::read(&fs::read(&path).unwrap()).unwrap().pages[page].strokes().unwrap().len();
    let had = lines(1);
    // One sitting: three lines on the second page.
    let mut app = on_note(&folder, "stock");
    on(&mut app);
    for y in [900, 1000, 1100] {
        pen(&mut app, &[(300, y), (1000, y + 50)]);
    }
    tap(&mut app, CLOSE);
    assert_eq!(lines(1), had + 3);
    // The next sitting, in a program started anew: one more line.
    let mut again = on_note(&folder, "stock");
    on(&mut again);
    pen(&mut again, &[(200, 1600), (1100, 1640)]);
    tap(&mut again, CLOSE);
    assert_eq!(lines(1), had + 4);
}

#[test]
fn handwriting_is_kept_and_found() {
    use crate::words::{self, Ink, Line};
    let folder = folder("words");
    let kept = folder.join("state/words");
    fs::create_dir_all(folder.join("deep/er")).unwrap();
    let line = |y: i32| format!("stroke 3 100,{y} 500,{y}\n");
    let two = format!("notes 3\npage id=1\n{}page id=2\n{}page id=3\n", line(300), line(400));
    for name in ["test.notes", "deep/er/far.notes", "shut.notes"] {
        fs::write(folder.join(name), &two).unwrap();
    }
    assert_eq!(load(folder.join("test.notes")).unwrap().1.pages[1].strokes().len(), 1);
    fs::write(folder.join(".locked"), "shut.notes\n").unwrap();
    let all = words::notebooks(&folder);
    assert_eq!(all.iter().map(|path| path.strip_prefix(&folder).unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["deep/er/far.notes", "shut.notes", "test.notes"]);
    // A reader that is sure of nothing: the height of a line is its text.
    let mut read = Vec::new();
    let mut reader = |ink: &[Ink]| -> Result<Vec<Line>, String> {
        let y = ink[0][0].1 as i32;
        read.push(y);
        let word = |text: &str| text.split('|').map(str::to_string).collect::<Vec<_>>();
        Ok(vec![["Buy", "some", "more", "clan|clean", "Tükör|Tükor", &format!("n{y}")].map(word).to_vec()])
    };
    words::update(&kept, &all, &mut reader).unwrap();
    words::update(&kept, &all, &mut reader).unwrap();
    // Each page once; nothing of a locked notebook; an empty page is not read.
    assert_eq!(std::mem::take(&mut read), [300, 400, 300, 400]);
    let mode = |path: &Path| std::os::unix::fs::PermissionsExt::mode(&fs::metadata(path).unwrap().permissions()) & 0o777;
    let files: Vec<PathBuf> = fs::read_dir(&kept).unwrap().map(|entry| entry.unwrap().path()).filter(|path| !path.ends_with("lock")).collect();
    assert!(files.len() == 2 && files.iter().all(|file| mode(file) == 0o600) && mode(&kept) == 0o700);
    assert!(words::kept(&kept, &folder.join("shut.notes")).is_empty());
    // Only what changed is read again; a page that went to another place is known by its ink.
    fs::write(folder.join("test.notes"), format!("notes 3\npage id=2\n{}page id=1\n{}", line(400), line(500))).unwrap();
    let mut read = Vec::new();
    words::update(&kept, &all, &mut |ink| { read.push(ink[0][0].1 as i32); Ok(vec![vec![vec!["five".into(), "fire".into()]]]) }).unwrap();
    assert_eq!(read, [500]);
    let pages = words::kept(&kept, &folder.join("test.notes"));
    assert_eq!(pages.iter().map(|page| words::text(&page.read)).collect::<Vec<_>>(), ["Buy some more clan Tükör n400", "five"]);
    // Every word has to be there, as any of its readings, without case and accents.
    let find = |wanted: &str| words::find(&pages[0], &words::fold(wanted));
    assert_eq!(find("CLEAN buy").unwrap(), "Buy some more clean Tükör n400");
    assert_eq!(find("tukor").unwrap(), "… some more clan Tükör n400");
    assert!(find("clean five").is_none() && find("").is_none() && find(" ").is_none());
    // The search: this notebook, those in folders too, and what is typed beside it.
    let mut app = app(&folder);
    app.state = Some(folder.join("state/notes.txt"));
    app.reads = true;
    tap(&mut app, MENU);
    press(&mut app, "Search");
    assert_eq!(app.job.take(), Some(crate::app::Job::Words));
    typed(&mut app, "clean");
    key(&mut app, Key::Enter);
    let found = labels(&mut app);
    assert!(found.iter().all(|label| label.starts_with("Buy some more clean")), "{found:?}");
    assert_eq!(app.found.iter().map(|(_, at, _)| at.as_str()).collect::<Vec<_>>(), ["Page 1", "far, page 1", "far, page 2"]);
    shot(&mut app, "found-handwriting");
    // Once all is read the list is made again, where it stands.
    let before = app.canvas.pixels.clone();
    app.looked();
    app.frame();
    assert!(app.canvas.pixels != before && app.found.len() == 3 && settled(&mut app));
    // What was read of a notebook goes with it.
    fs::remove_file(folder.join("deep/er/far.notes")).unwrap();
    words::update(&kept, &[], &mut |_| Err("nothing to read".into())).unwrap();
    assert!(words::kept(&kept, &folder.join("deep/er/far.notes")).is_empty() && !words::kept(&kept, &folder.join("test.notes")).is_empty());
    // What a Supernote has read on a page counts, and that page is not read here, until
    // something is written on it.
    let mut theirs = four_pages();
    theirs.pages[2].blocks.push(("RECOGNTEXT".into(), b"eyJlbGVtZW50cyI6W3sidHlwZSI6IlRleHQiLCJsYWJlbCI6IlRoZWlyIG93biB3XHUwMGY2cmRzIn1dfQ==".to_vec()));
    let stock = folder.join("stock.note");
    fs::write(&stock, theirs.write()).unwrap();
    let mut index = || {
        let mut read = Vec::new();
        words::update(&kept, &[stock.clone()], &mut |ink| { read.push((ink.len(), ink[0][0].1 as i32)); Ok(vec![vec![vec!["ours".into()]]]) }).unwrap();
        (read, words::kept(&kept, &stock).iter().map(|page| (words::text(&page.told), words::text(&page.read))).collect::<Vec<_>>())
    };
    let (ours, keyword) = ((String::new(), "ours".to_string()), ("four".to_string(), "ours".to_string()));
    assert_eq!(index(), (vec![(1, 300), (1, 400), (1, 600)], vec![ours.clone(), ours.clone(), ("Their own wörds".into(), String::new()), keyword.clone()]));
    let (file, mut book, _) = load(stock.clone()).unwrap();
    book.page = 2;
    book.edit(false).layers[0].strokes.push(std::rc::Rc::new(Stroke { points: vec![(300, 900), (500, 900)], width: 3, ..Stroke::default() }));
    book.save(&file).unwrap();
    assert_eq!(index(), (vec![(2, 500)], vec![ours.clone(), ours.clone(), ours, keyword]));
    // As a text file: a page after the other, with what is typed on them.
    fs::write(folder.join("test.notes"), format!("notes 3\npage id=2\n{}text 2 5,5 60,60 typed here\npage id=3\npage id=1\n{}", line(400), line(600))).unwrap();
    let whole = words::whole(&kept, &folder.join("test.notes"), &mut |_| Ok(vec![vec![vec!["new".into()], vec!["ink".into()]]])).unwrap();
    assert_eq!(whole, "Buy some more clan Tükör n400\ntyped here\n\nnew ink\n");
    assert!(words::whole(&kept, &folder.join("shut.notes"), &mut |_| Ok(Vec::new())).is_err());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn what_the_lasso_holds_becomes_text() {
    use crate::{app::Job, words};
    let folder = folder("convert");
    let mut app = app(&folder);
    pen(&mut app, &[(200, 400), (600, 400)]);
    pen(&mut app, &[(200, 900), (600, 900)]);
    let circle = |app: &mut App| pen(app, &around((150, 350), (650, 450)));
    tap(&mut app, LASSO);
    // Without a reader there is nothing to press, and a keyword is typed as before.
    circle(&mut app);
    assert!(!labels(&mut app).iter().any(|label| label == "To text"));
    app.reads = true;
    tap(&mut app, AWAY);
    circle(&mut app);
    shot(&mut app, "lasso-to-text");
    // Twelve tools: two rows of six upright, one row on its side.
    let rows = |app: &mut App| app.spots().iter().filter(|spot| ["Copy", "To text", "Digest"].contains(&&*spot.label)).map(|spot| spot.rect.y).collect::<Vec<_>>();
    assert!(matches!(rows(&mut app)[..], [copy, text, digest] if copy < text && text == digest), "{:?}", rows(&mut app));
    press(&mut app, "To text");
    let Some(Job::Read(strokes)) = app.job.take() else { panic!() };
    let ink = words::unspell(&strokes);
    assert!(ink.len() == 1 && ink[0][0] == (200.0, 400.0) && *ink[0].last().unwrap() == (600.0, 400.0), "{strokes}");
    assert!(app.said.starts_with("Reading"));
    shot(&mut app, "reading");
    // The text can be put right before it goes in the place of the ink; one undo brings that back.
    app.heard(Some("Buy  mlk\nand bread\n".into()));
    assert!(has(&mut app, "Convert to text") && app.said.is_empty());
    shot(&mut app, "convert");
    let before = app.book.open().clone();
    typed(&mut app, "s");
    key(&mut app, Key::Enter);
    let page = app.book.open();
    assert!(page.strokes().len() == 1 && page.strokes()[0].points[0].1 == 900 && page.marks.len() == 1);
    assert!(matches!(&page.marks[0], Mark { area, what: What::Text(_, text) } if text.replace('\n', " ") == "Buy mlk and breads" && (area.0, area.1) == (198, 398)), "{:?}", page.marks);
    assert!(load(app.file.clone()).unwrap().1.pages == app.book.pages && settled(&mut app));
    tap(&mut app, UNDO);
    assert!(*app.book.open() == before);
    // A keyword begins with what was read; and nothing comes of it after a tap.
    circle(&mut app);
    press(&mut app, "Keyword");
    assert!(matches!(app.job.take(), Some(Job::Read(_))));
    app.heard(Some("Milk".into()));
    key(&mut app, Key::Enter);
    assert!(matches!(&app.book.open().marks[..], [Mark { what: What::Keyword(word), .. }] if word == "Milk"));
    circle(&mut app);
    press(&mut app, "To text");
    tap(&mut app, AWAY);
    app.heard(Some("too late".into()));
    assert!(!has(&mut app, "Convert to text"));
    // Nothing read: said, and the ink stays.
    circle(&mut app);
    press(&mut app, "To text");
    app.heard(None);
    assert!(app.said.starts_with("No words") && app.book.open().strokes().len() == 2);
    // The whole notebook as a text file.
    tap(&mut app, AWAY);
    tap(&mut app, AWAY);
    tap(&mut app, MENU);
    press(&mut app, "Export");
    shot(&mut app, "export-text");
    press(&mut app, "Handwriting as text");
    assert!(app.job.take() == Some(Job::Text(folder.join("Export/test.txt"))) && app.said.contains("“test.txt”"));
    fs::remove_dir_all(folder).unwrap();
}

/// With the model (`NOMAD_READER`), and the line that the crate `recognise` is tested with.
#[test]
fn a_line_is_read() {
    use crate::words;
    if !words::able() {
        return eprintln!("no model: not tested");
    }
    let ink = words::unspell(include_str!("../../recognise/tests/line.txt"));
    let lines = words::read(&words::reader(4).unwrap(), &ink).unwrap();
    assert!(!ink.is_empty() && !words::text(&lines).is_empty());
}
