// SPDX-License-Identifier: Apache-2.0
//! How long the drawing code takes on the tablet itself:   bench
use std::time::Instant;
use ui::kit::{self, Row, Tail, BAR, ROW};
use ui::{Image, Keyboard, Rect, BLACK, BODY};

fn main() {
    let start = Instant::now();
    ui::text::warm();
    let mut image = Image::new(1404, 1872);
    image.canvas().text("A", 0, 0, BODY, BLACK);
    println!("first letter (reads its font file): {:?}", start.elapsed());
    image.canvas().icon(Rect::new(0, 0, 100, 100), "gear", kit::ICON, BLACK);
    println!("first icon, from the start: {:?}", start.elapsed());
    let screen = |image: &mut Image| {
        let mut canvas = image.canvas();
        canvas.fill(Rect::new(0, 0, 1404, 1872), ui::WHITE);
        kit::bar(&mut canvas, "Wi-Fi", "caret-left", &["arrows-clockwise", "list"]);
        for n in 0..8 {
            kit::row(&mut canvas, Rect::new(0, BAR + n * ROW, 1404, ROW), &Row { icon: "wifi-high", label: "Árvíztűrő tükörfúrógép", value: "Connected", tail: Tail::Go, ..Row::default() });
        }
        Keyboard::new().draw(&mut canvas, Rect::new(0, 1252, 1404, 620));
    };
    let start = Instant::now();
    screen(&mut image);
    println!("a screen of rows and the keyboard, first time: {:?}", start.elapsed());
    let start = Instant::now();
    (0..20).for_each(|_| screen(&mut image));
    println!("the same again: {:?} each", start.elapsed() / 20);
    let mut shown = Image::new(1404, 1872);
    let start = Instant::now();
    (0..20).for_each(|_| shown.canvas().update(image.pixels()));
    println!("handing a whole screen over (update): {:?} each", start.elapsed() / 20);
}
