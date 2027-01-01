// SPDX-License-Identifier: Apache-2.0
//! What a swipe along a side strip does, in each program: the person's choice, kept by the
//! settings program in `settings.txt` of the state folder as lines like
//! `strip_notes_left_down=undo`, and what holds while that file does not say.
//!
//! A window asks [`does`] at each swipe, so a new choice counts at once.

use crate::Strip;
use std::{env, fs, path::PathBuf, process::Command};

/// What a swipe can be made to do. Not every program can do each: see [`choices`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    Nothing,
    /// The whole panel is drawn anew, which clears the shadows e-ink collects.
    Refresh,
    Undo,
    Redo,
    Menu,
    Next,
    Previous,
}

impl Does {
    /// The word for it in the settings file.
    pub fn word(self) -> &'static str {
        match self {
            Does::Nothing => "nothing",
            Does::Refresh => "refresh",
            Does::Undo => "undo",
            Does::Redo => "redo",
            Does::Menu => "menu",
            Does::Next => "next",
            Does::Previous => "previous",
        }
    }
}

impl Strip {
    pub const ALL: [Strip; 4] = [Strip::LeftUp, Strip::LeftDown, Strip::RightUp, Strip::RightDown];

    /// The swipe's part of a setting's name.
    pub fn word(self) -> &'static str {
        match self {
            Strip::LeftUp => "left_up",
            Strip::LeftDown => "left_down",
            Strip::RightUp => "right_up",
            Strip::RightDown => "right_down",
        }
    }
}

/// The programs whose swipes can be chosen, by the name their window has for the compositor.
pub const PROGRAMS: [&str; 2] = ["notes", "reader"];

/// What a swipe can be made to do in `program`, in the order a list should offer it.
pub fn choices(program: &str) -> &'static [Does] {
    match program {
        "notes" => &[Does::Undo, Does::Redo, Does::Menu, Does::Next, Does::Previous, Does::Refresh, Does::Nothing],
        "reader" => &[Does::Next, Does::Previous, Does::Menu, Does::Refresh, Does::Nothing],
        _ => &[Does::Refresh, Does::Nothing],
    }
}

/// The name of the setting for `swipe` in `program`.
pub fn setting(program: &str, swipe: Strip) -> String {
    format!("strip_{program}_{}", swipe.word())
}

/// What `swipe` does in `program` until something else is chosen. Up the right strip is the
/// refresh everywhere; any other program than the two has only that.
pub fn usual(program: &str, swipe: Strip) -> Does {
    match (program, swipe) {
        (_, Strip::RightUp) => Does::Refresh,
        ("notes", Strip::LeftDown) => Does::Undo,
        ("notes", Strip::LeftUp) => Does::Redo,
        ("notes", Strip::RightDown) => Does::Menu,
        ("reader", Strip::LeftDown) => Does::Next,
        ("reader", Strip::LeftUp) => Does::Previous,
        // The bar holds the way out of a document, which a bare page does not show.
        ("reader", Strip::RightDown) => Does::Menu,
        _ => Does::Nothing,
    }
}

/// What a text of `name=value` lines (the kept settings, what a program says of itself) says
/// under `name`; the last such line counts.
pub fn kept<'a>(lines: &'a str, name: &str) -> Option<&'a str> {
    lines.lines().filter_map(|line| line.split_once('=')).filter(|(key, _)| key.trim() == name).map(|(_, value)| value.trim()).last()
}

/// What the settings text `settings` says `swipe` does in `program`: a word that is none of the
/// program's [`choices`], or no line at all, means the usual.
fn chosen(settings: &str, program: &str, swipe: Strip) -> Does {
    let said = kept(settings, &setting(program, swipe));
    choices(program).iter().copied().find(|does| PROGRAMS.contains(&program) && Some(does.word()) == said).unwrap_or(usual(program, swipe))
}

/// The kept settings as they are now; nothing if there are none yet.
pub(crate) fn settings() -> String {
    let folder = env::var_os("NOMAD_STATE").map_or(PathBuf::from("/cache/mainline/settings"), Into::into);
    fs::read_to_string(folder.join("settings.txt")).unwrap_or_default()
}

/// What `swipe` does in `program` now.
pub fn does(program: &str, swipe: Strip) -> Does {
    chosen(&settings(), program, swipe)
}

/// Has the whole panel drawn anew (the tablet's `ebc-refresh`), without waiting for it.
pub fn refresh() {
    if let Err(e) = Command::new("ebc-refresh").spawn() {
        eprintln!("ebc-refresh: {e}");
    }
}

#[test]
fn a_choice_counts_where_the_program_can_do_it() {
    let settings = "wifi=on\nstrip_notes_left_down = next \nstrip_reader_left_down=undo\nstrip_notes_right_up=nothing\nstrip_home_left_up=refresh\nstrip_notes_left_up=sing\n";
    assert_eq!(chosen(settings, "notes", Strip::LeftDown), Does::Next);
    assert_eq!(chosen(settings, "notes", Strip::RightUp), Does::Nothing);
    // The reader cannot undo, nobody can sing, and the home screen's swipes are not for choosing.
    assert_eq!(chosen(settings, "reader", Strip::LeftDown), Does::Next);
    assert_eq!(chosen(settings, "notes", Strip::LeftUp), Does::Redo);
    assert_eq!(chosen(settings, "home", Strip::LeftUp), Does::Nothing);
    // Nothing chosen: undo and redo on the left of a notebook, pages on the left of a book, the refresh up the right everywhere.
    let usual = |program| Strip::ALL.map(|swipe| chosen("", program, swipe));
    assert_eq!(usual("notes"), [Does::Redo, Does::Undo, Does::Refresh, Does::Menu]);
    assert_eq!(usual("reader"), [Does::Previous, Does::Next, Does::Refresh, Does::Menu]);
    assert_eq!(usual("settings"), [Does::Nothing, Does::Nothing, Does::Refresh, Does::Nothing]);
    // Each program's usual is among its choices.
    for program in PROGRAMS {
        assert!(Strip::ALL.iter().all(|&swipe| choices(program).contains(&self::usual(program, swipe))));
    }
}
