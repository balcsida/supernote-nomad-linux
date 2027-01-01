// SPDX-License-Identifier: Apache-2.0
//! The power menu, `settings power`: shut down, restart, or neither. `sleepd` shows it when the
//! power key is held, over whatever program is in front.

use crate::system::System;
use ui::{kit, App, Canvas, Key, Rect, WHITE};

/// Restarts the tablet, or does what else `how` tells the script `restart`. Returns what to say.
pub fn go_down(sys: &System, how: &[&str]) -> &'static str {
    // In the middle of an update half of it would be left.
    if crate::upgrading(sys) {
        return "Updates are being installed. Try again in a moment.";
    }
    let out = sys.run("restart", how);
    if !out.ok {
        crate::log("no restart", &out);
    }
    match (how, out.ok) {
        (["off"], true) => "Shutting down…",
        (["off"], false) => "The tablet did not shut down. Try again.",
        (_, true) => "Restarting…",
        (_, false) => "The tablet did not restart. Try again.",
    }
}

pub struct Menu {
    sys: System,
    text: &'static str,
    buttons: Vec<Rect>,
    running: bool,
}

impl Menu {
    pub fn new(sys: System) -> Self {
        Self { sys, text: "Shut down or restart the tablet?", buttons: Vec::new(), running: true }
    }

    /// Back to the program in front: the menu has a workspace of its own (see `sleepd`).
    fn close(&mut self) {
        self.sys.run("swaymsg", &["workspace", "back_and_forth"]);
        self.running = false;
    }
}

impl App for Menu {
    fn draw(&mut self, canvas: &mut Canvas) {
        canvas.fill(Rect::new(0, 0, canvas.width(), canvas.height()), WHITE);
        self.buttons = kit::ask(canvas, "Power", self.text, &["Cancel", "Restart", "Shut down"]);
    }

    fn touch(&mut self, canvas: &mut Canvas, at: (i32, i32)) {
        match self.buttons.iter().position(|button| button.contains(at)) {
            Some(1) => self.text = go_down(&self.sys, &[]),
            Some(2) => self.text = go_down(&self.sys, &["off"]),
            // "Cancel", or beside the buttons.
            _ => return self.close(),
        }
        self.draw(canvas);
    }

    fn typed(&mut self, _canvas: &mut Canvas, key: Key) {
        if key == Key::Escape {
            self.close();
        }
    }

    fn running(&self) -> bool {
        self.running
    }
}
