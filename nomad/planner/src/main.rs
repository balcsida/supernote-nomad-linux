// SPDX-License-Identifier: Apache-2.0
//! To-dos, a calendar and digests (excerpts from notebooks and documents), for fingers and the
//! pen's tip. A full-screen Wayland program, and a few commands for the other programs:
//!
//!     planner [todos|calendar|digests]       the program, at that page
//!     planner add todo|digest text|picture FILE PLACE SOURCE    keeps what was marked on a page:
//!                 its words or a plain picture (PGM, PPM) are read from the input. FILE and PLACE
//!                 are what `notes` or `reader` is started with to come back to it; SOURCE says the
//!                 same to a person ("Garden plan, page 3"). `ui::plan` is this, for a program
//!     planner import FILE                    takes in the events and to-dos of a calendar file
//!     planner subscribe [NAME]               subscribes to the https address read from the input
//!                                            (an argument could be seen by every program)
//!     planner update                         fetches every subscription
//!
//!     $NOMAD_STATE/planner/    everything it keeps, as iCalendar files (see `store`)
//!     $NOMAD_STATE/settings.txt    `timezone=NAME`, `week_start=monday|sunday|saturday`
//!     $NOMAD_FILES             where notebooks and documents are; digests go to EXPORT in it
//!     notes FILE PLACE, reader FILE PLACE    to go back to where something is from
//!
//! shortcut: nothing reminds of an event or a to-do; have `sleepd` wake the tablet for one if
//! that is wanted. English only.

mod app;
mod cal;
mod feed;
mod pad;
mod picture;
mod store;
#[cfg(test)]
mod tests;

use app::{Page, Planner};
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use store::{Store, What};

/// What `notes read` reads in handwriting (`Pad::ink`): that program has the reader and its
/// model. Nothing where it is not there or has no model.
fn read(ink: &str) -> Option<String> {
    let mut notes = Command::new("notes").arg("read").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    notes.stdin.take()?.write_all(ink.replace(':', ",").replace('/', "\n").as_bytes()).ok()?;
    let said = notes.wait_with_output().ok().filter(|said| said.status.success())?;
    // One line to show and to type into, as everywhere.
    Some(String::from_utf8_lossy(&said.stdout).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|text| !text.is_empty())
}

/// Starts another program on the screen: through the compositor, as the home screen does, so
/// that it is no child of this one.
fn start(program: &str, arguments: &[&str]) -> io::Result<()> {
    if std::env::var_os("SWAYSOCK").is_none() {
        let mut child = Command::new(program).args(arguments).spawn()?;
        std::thread::spawn(move || child.wait());
        return Ok(());
    }
    let words = arguments.iter().map(|word| format!(" '{}'", word.replace('\'', "'\\''"))).collect::<String>();
    let asked = Command::new("swaymsg").args(["exec", "--", &format!("{program}{words}")]).stdout(Stdio::null()).status()?;
    if asked.success() { Ok(()) } else { Err(io::Error::other(format!("swaymsg: {asked}"))) }
}

/// What the input gives, up to a size that no writing on a page has.
fn input() -> io::Result<Vec<u8>> {
    let mut all = Vec::new();
    io::stdin().take(64 << 20).read_to_end(&mut all)?;
    Ok(all)
}

/// The commands. What it gives is written out; what is wrong ends it.
fn command(store: &mut Store, arguments: &[&str]) -> Result<String, String> {
    match arguments {
        ["add", kind @ ("todo" | "digest"), form @ ("text" | "picture"), file, place, source] => {
            // What is locked does not leave its notebook, however this is asked.
            if ui::lock::locked(Path::new(file)) {
                return Err("the notebook or document is locked".into());
            }
            let marked = input().map_err(|problem| problem.to_string())?;
            let what = match *form {
                "text" => What::Text(String::from_utf8_lossy(&marked).trim().to_string()),
                _ => {
                    // After the picture: how the pen went in it, if the program knows (`ui::plan`).
                    let (png, ink) = picture::split(&marked)?;
                    What::Picture(png, std::str::from_utf8(ink).ok().filter(|ink| !ink.is_empty() && ink.bytes().all(|byte| byte.is_ascii_digit() || b" :/-".contains(&byte))).map(String::from))
                }
            };
            if matches!(&what, What::Text(text) if text.is_empty()) {
                return Err("nothing was marked".into());
            }
            store.keep(*kind == "digest", &what, Path::new(file), place, source).map_err(|problem| problem.to_string())?;
            Ok(String::new())
        }
        ["import", file] => {
            let (events, todos) = store::bytes(Path::new(file)).and_then(|bytes| store.import(&bytes)).map_err(|problem| problem.to_string())?;
            Ok(format!("events={events}\ntodos={todos}\n"))
        }
        ["subscribe", name @ ..] if name.len() < 2 => {
            let address = feed::address(&String::from_utf8_lossy(&input().map_err(|problem| problem.to_string())?))?;
            store.subscribe(name.first().unwrap_or(&""), &address).map_err(|problem| problem.to_string())?;
            Ok(String::new())
        }
        ["update"] => {
            store.read_events();
            let went: Vec<String> = store.feeds.iter().filter_map(|feed| feed::update(&store.root.join("subscriptions").join(&feed.id), true).err().map(|problem| format!("{}: {problem}", feed.name))).collect();
            if went.is_empty() { Ok(String::new()) } else { Err(went.join("\n")) }
        }
        _ => Err("usage: planner [todos|calendar|digests] | planner add todo|digest text|picture FILE PLACE SOURCE | planner import FILE | planner subscribe [NAME] | planner update".into()),
    }
}

fn main() {
    let folder = |name: &str, usual: &str| PathBuf::from(std::env::var_os(name).unwrap_or(usual.into()));
    let mut store = Store::open(&folder("NOMAD_STATE", "/cache/mainline/settings"), &folder("NOMAD_FILES", "/cache/mainline/files"));
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let page = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] | ["todos"] => Page::Todos,
        ["calendar"] => Page::Calendar,
        ["digests"] => Page::Digests,
        ref other => match command(&mut store, other) {
            Ok(said) => return print!("{said}"),
            Err(problem) => {
                eprintln!("planner: {problem}");
                std::process::exit(1);
            }
        },
    };
    ui::text::warm(); // the fonts are read on threads while the first page is made
    if let Err(problem) = ui::window::run(Planner::new(store, page), "Planner", "planner") {
        eprintln!("planner: {problem}");
        std::process::exit(1);
    }
}
