// SPDX-License-Identifier: Apache-2.0
//! The one door to the tablet: every file the settings read or write outside their own state
//! folder, every program they run, and the two requests to the screen driver go through here.
//!
//! Tests point it at a folder of made-up files (`root`) and a folder of made-up programs
//! (`path`), so the pages can be proven on a PC without changing anything on it.

use std::{
    ffi::{c_int, c_ulong, OsString},
    fs,
    io::{self, Read as _, Write as _},
    os::{fd::AsRawFd, unix::process::CommandExt as _},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn kill(process: c_int, signal: c_int) -> c_int;
}

/// The screen driver's file for requests, and the two it is asked (see `ebc-rs/ebc_rs.rs`):
/// a flashing redraw of everything, `_IOWR('d', 0x40, bool)`, and the picture shown while the
/// tablet sleeps, `_IOW('d', 0x41, 16 bytes)`: an unused u64 and the address of one byte per
/// pixel of the panel, the grey in its low half.
const CARD: &str = "/dev/dri/by-path/platform-fdec0000.ebc-card";
const GLOBAL_REFRESH: c_ulong = 0xc001_6440;
const OFF_SCREEN: c_ulong = 0x4010_6441;
/// The panel as the driver sees it: on its side.
pub const PANEL: (usize, usize) = (1872, 1404);

/// How a program ended and all it said, errors too.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Output {
    pub ok: bool,
    pub text: String,
}

impl Output {
    /// The last thing it said, on one line: what went wrong, as a rule.
    pub fn last(&self) -> String {
        plain(&self.text).lines().map(str::trim).rfind(|line| !line.is_empty()).unwrap_or_default().to_string()
    }
}

/// `text` without the colour codes that programs made for terminals put in.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        if letter == '\u{1b}' {
            // "ESC [ numbers m": skip to the letter that ends it.
            letters.by_ref().skip(1).find(char::is_ascii_alphabetic);
        } else {
            out.push(letter);
        }
    }
    out
}

/// A program that is running.
pub struct Job {
    child: Child,
    input: Option<ChildStdin>,
    said: Arc<Mutex<(Vec<u8>, bool)>>,
    until: Instant,
}

impl Job {
    /// One more line for the program to read.
    pub fn send(&mut self, line: &str) -> bool {
        self.input.as_mut().is_some_and(|input| writeln!(input, "{line}").and_then(|()| input.flush()).is_ok())
    }

    /// What it has said up to now.
    pub fn so_far(&self) -> String {
        String::from_utf8_lossy(&self.said.lock().map(|said| said.0.clone()).unwrap_or_default()).into_owned()
    }

    /// Ends it now: nobody waits for what it would have said.
    pub fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Its end, once it has ended. A program that takes longer than it was given is stopped.
    pub fn done(&mut self) -> Option<Output> {
        let late = Instant::now() >= self.until;
        if late {
            let _ = self.child.kill();
        }
        let status = match self.child.try_wait() {
            Ok(Some(status)) => status,
            Ok(None) if !late => return None,
            _ => self.child.wait().ok()?,
        };
        // What it said arrives through a pipe: give the reader a moment to get to its end,
        // but do not wait for a child of the program that keeps the pipe open.
        for _ in 0..50 {
            if self.said.lock().is_ok_and(|said| said.1) {
                break;
            }
            thread::sleep(Duration::from_millis(4));
        }
        let mut text = String::from_utf8_lossy(&self.said.lock().map(|said| said.0.clone()).unwrap_or_default()).into_owned();
        if late {
            text += "\nstopped: it took too long";
        }
        Some(Output { ok: status.success() && !late, text })
    }
}

#[derive(Clone)]
pub struct System {
    /// Put before every path; "/" on the tablet.
    root: PathBuf,
    /// Where programs are looked for, if not where this program's own PATH says.
    path: Option<OsString>,
    /// The person's files: `Note`, `Document` and the other folders the cloud syncs.
    pub files: PathBuf,
}

impl System {
    /// The tablet itself; `NOMAD_ROOT` moves all of its files under another folder, and
    /// `NOMAD_FILES` says where the person's files are.
    pub fn new() -> Self {
        let root = std::env::var_os("NOMAD_ROOT").map_or("/".into(), PathBuf::from);
        let files = std::env::var_os("NOMAD_FILES").map_or(root.join("cache/mainline/files"), PathBuf::from);
        Self { root, path: None, files }
    }

    /// A made-up tablet: its files under `root`, its programs in `path` and nowhere else.
    pub fn at(root: impl Into<PathBuf>, path: impl Into<OsString>) -> Self {
        let root = root.into();
        Self { files: root.join("cache/mainline/files"), root, path: Some(path.into()) }
    }

    /// Where the file the tablet calls `path` is.
    pub fn file(&self, path: &str) -> PathBuf {
        self.root.join(path.trim_start_matches('/'))
    }

    /// What a small file says, without the line end.
    pub fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.file(path)).ok().map(|text| text.trim_end().to_string())
    }

    pub fn write(&self, path: &str, text: &str) -> io::Result<()> {
        fs::write(self.file(path), text)
    }

    pub fn exists(&self, path: &str) -> bool {
        self.file(path).exists()
    }

    pub fn remove(&self, path: &str) -> io::Result<()> {
        fs::remove_file(self.file(path))
    }

    /// The names in a folder, sorted; none if it is not there.
    pub fn names(&self, path: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.file(path)).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).collect();
        names.sort();
        names
    }

    /// Starts a program: `input` are the first lines it reads (more with `Job::send`), `env`
    /// is added to its surroundings, and after `limit` it is stopped.
    pub fn start(&self, program: &str, args: &[&str], env: &[(&str, &str)], input: &[&str], limit: Duration) -> io::Result<Job> {
        let (mut reader, writer) = io::pipe()?;
        let mut command = Command::new(program);
        command.args(args).envs(env.iter().copied()).stdin(Stdio::piped()).stdout(writer.try_clone()?).stderr(writer);
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        let mut child = command.spawn()?;
        // The command holds the other ends of the pipe until it is dropped.
        drop(command);
        let said = Arc::new(Mutex::new((Vec::new(), false)));
        let collect = said.clone();
        thread::spawn(move || {
            let mut part = [0u8; 4096];
            loop {
                let count = reader.read(&mut part).unwrap_or(0);
                let Ok(mut said) = collect.lock() else { return };
                // shortcut: keeps the first megabyte; none of the programs run here says more.
                if count == 0 || said.0.len() > 1 << 20 {
                    said.1 = true;
                    return;
                }
                said.0.extend_from_slice(&part[..count]);
            }
        });
        let mut job = Job { input: child.stdin.take(), child, said, until: Instant::now() + limit };
        if !input.iter().all(|line| job.send(line)) {
            let _ = job.child.kill();
        }
        Ok(job)
    }

    /// Starts a program that goes on by itself after this one has ended: nothing is typed to
    /// it and nothing it says is read.
    pub fn background(&self, program: &str, args: &[&str], env: &[(&str, &str)]) -> io::Result<Child> {
        let mut command = Command::new(program);
        // A group of its own: what ends this program's group does not end it.
        command.args(args).envs(env.iter().copied()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        command.spawn()
    }

    /// Asks the process of that number to end, if it still is a program called `name`: a
    /// number written down long ago may belong to another program by now.
    pub fn stop(&self, process: u32, name: &str) {
        let line = fs::read(format!("/proc/{process}/cmdline")).unwrap_or_default();
        if String::from_utf8_lossy(&line).contains(name) {
            // SAFETY: Sends a signal; no memory is handed over.
            unsafe { kill(process as c_int, 15) };
        }
    }

    /// Runs a program that answers at once, and waits for it: 4 seconds at most.
    pub fn run(&self, program: &str, args: &[&str]) -> Output {
        self.run_with(program, args, &[])
    }

    pub fn run_with(&self, program: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut job = match self.start(program, args, env, &[], Duration::from_secs(4)) {
            Ok(job) => job,
            Err(e) => return Output { ok: false, text: format!("{program}: {e}") },
        };
        // Nothing to type for it.
        job.input = None;
        loop {
            if let Some(output) = job.done() {
                return output;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Asks the screen driver to draw the whole screen anew, with the flash that clears shadows.
    pub fn refresh(&self) -> io::Result<()> {
        let card = fs::OpenOptions::new().read(true).write(true).open(self.file(CARD))?;
        let mut flash = 1u8;
        // SAFETY: The request reads and writes that one byte.
        match unsafe { ioctl(card.as_raw_fd(), GLOBAL_REFRESH, &mut flash as *mut u8) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// Hands the screen driver the picture to show while the tablet sleeps: a byte per pixel
    /// of the panel as it lies (1872 x 1404), 0 black to 15 white.
    pub fn sleep_picture(&self, grey: &[u8]) -> io::Result<()> {
        if grey.len() != PANEL.0 * PANEL.1 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a picture of the panel's size"));
        }
        let card = fs::OpenOptions::new().read(true).write(true).open(self.file(CARD))?;
        let request = [0u64, grey.as_ptr() as u64];
        // SAFETY: The request reads the two numbers and, at the second, as many bytes as the
        // panel has pixels, which `grey` has.
        match unsafe { ioctl(card.as_raw_fd(), OFF_SCREEN, request.as_ptr()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_run_fed_and_stopped() {
        let system = System::at("/nonexistent", "/bin:/usr/bin");
        let said = system.run("sh", &["-c", "echo out; echo err >&2; exit 3"]);
        assert_eq!((said.ok, said.text.as_str(), said.last().as_str()), (false, "out\nerr\n", "err"));
        assert!(system.run_with("sh", &["-c", "test \"$TZ\" = UTC0"], &[("TZ", "UTC0")]).ok);
        assert!(!system.run("no-such-program", &[]).ok);
        // Lines typed to it, the second one later.
        let mut job = system.start("sh", &["-c", "read a; read b; echo \"$a+$b\""], &[], &["one"], Duration::from_secs(5)).unwrap();
        assert!(job.done().is_none() && job.send("two"));
        let said = loop {
            match job.done() {
                Some(said) => break said,
                None => thread::sleep(Duration::from_millis(5)),
            }
        };
        assert_eq!((said.ok, said.text.as_str()), (true, "one+two\n"));
        // One that does not end is ended, and one that leaves a child behind is not waited for.
        let mut job = system.start("sleep", &["30"], &[], &[], Duration::from_millis(50)).unwrap();
        let begun = Instant::now();
        let said = loop {
            match job.done() {
                Some(said) => break said,
                None => thread::sleep(Duration::from_millis(5)),
            }
        };
        assert!(!said.ok && said.last() == "stopped: it took too long" && begun.elapsed() < Duration::from_secs(2));
        let begun = Instant::now();
        assert!(system.run("sh", &["-c", "sleep 3 & echo started"]).text.starts_with("started"));
        assert!(begun.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_program_in_the_background_is_stopped_by_its_number() {
        let system = System::at("/nonexistent", "/bin:/usr/bin");
        let mut child = system.background("sleep", &["30"], &[]).unwrap();
        // Not under another name: the number may be somebody else's by now.
        system.stop(child.id(), "sncloud");
        thread::sleep(Duration::from_millis(50));
        assert!(child.try_wait().unwrap().is_none());
        system.stop(child.id(), "sleep");
        assert!(!child.wait().unwrap().success());
        let mut job = system.start("sleep", &["30"], &[], &[], Duration::from_secs(60)).unwrap();
        assert!(job.done().is_none());
        let begun = Instant::now();
        job.stop();
        assert!(begun.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn only_the_given_programs_are_found() {
        // Nothing of the PC's own is reachable from a made-up tablet's empty folder of programs.
        let system = System::at("/nonexistent", "/nonexistent/bin");
        assert!(["iwctl", "date", "sh", "swaymsg"].iter().all(|program| !system.run(program, &[]).ok));
    }

    #[test]
    fn files_live_under_the_root() {
        let root = std::env::temp_dir().join(format!("settings-system-{}", std::process::id()));
        fs::create_dir_all(root.join("sys/x")).unwrap();
        let system = System::at(&root, "");
        system.write("/sys/x/delay", "234\n").unwrap();
        assert_eq!(fs::read_to_string(root.join("sys/x/delay")).unwrap(), "234\n");
        assert_eq!((system.read("/sys/x/delay").as_deref(), system.read("/sys/x/none"), system.exists("/sys/x")), (Some("234"), None, true));
        assert_eq!((system.names("/sys/x"), system.names("/sys/y")), (vec!["delay".to_string()], vec![]));
        system.remove("/sys/x/delay").unwrap();
        assert!(!system.exists("/sys/x/delay"));
        // No screen driver here: the requests say so instead of pretending.
        assert!(system.refresh().is_err() && system.sleep_picture(&vec![15; PANEL.0 * PANEL.1]).is_err());
        fs::create_dir_all(root.join("dev/dri/by-path")).unwrap();
        fs::write(system.file(CARD), "").unwrap();
        assert!(system.refresh().is_err() && system.sleep_picture(&[15; 4]).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn colour_codes_are_taken_out() {
        assert_eq!(plain("  \u{1b}[1;90m> \u{1b}[0mHome  ***\u{1b}[1;90m*\u{1b}[0m"), "  > Home  ****");
        assert_eq!(Output { ok: false, text: "\n\u{1b}[31mOperation failed\u{1b}[0m\n\n".into() }.last(), "Operation failed");
    }
}
