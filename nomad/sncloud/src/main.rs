// SPDX-License-Identifier: Apache-2.0
//! Keeps a folder of notebooks and documents in line with Supernote Cloud, in both directions.
//!
//!     sncloud login [--stdin]     asks for the account and keeps the key the cloud hands out
//!     sncloud logout              gives the key up
//!     sncloud sync [--dry-run] [--download-only] [--every MINUTES] [--allow-deletes] DIR [FOLDER...]
//!                                 brings DIR/FOLDER and the cloud's FOLDER in line, for each
//!                                 FOLDER (without any: Note Document EXPORT SCREENSHOT INBOX MyStyle);
//!                                 with --download-only nothing in the cloud is changed,
//!                                 and a file changed on both sides stays as it is here
//!     sncloud status              when it last synced, what it did, what went wrong
//!     sncloud marks DIR           for a file list, without asking the cloud: a line "MARK<tab>PATH" for each
//!                                 file in the synced folders of DIR; MARK is synced, waiting (new or changed
//!                                 here) or local (a kind of file the cloud does not take)
//!     sncloud pull DIR [FOLDER]   only fetches: the cloud's FOLDER ("Note" if not given) into DIR
//!
//! It ends with 0 when all went well, 1 when something failed, 2 when the command was not
//! understood, 3 when the cloud wants a new login. PARITY.md says what the sync does and does not
//! do next to Supernote's own; `sync.rs` says how it decides, `cloud.rs` where the knowledge of
//! the cloud comes from.
//!
//! `login --stdin` is for a program with its own keyboard on the screen: it reads the account
//! and then the password as two lines of its input, and answers on its output with one line:
//! `ok`, `error` and what went wrong, or `code` when the cloud e-mailed a code to the account
//! and wants it as the next line of input (after which it answers again in the same way).
//! Only the key is ever written down, in ~/.config/sncloud/token, for the user's eyes only.
//!
//! `sync` writes what `status` shows to ~/.local/state/sncloud/status, as lines of name=value.
//! In DIR it keeps a folder .sncloud: what both sides agreed on last time (state.json), and
//! the files it removed because they were deleted in the cloud (trash).
//!
//! SNCLOUD_API names another server that speaks like https://cloud.supernote.com/api (the tests'
//! stand-in, perhaps a private cloud). The key is sent to whatever it names.

mod cloud;
mod sync;

use cloud::{error, md5_of, plain, Cloud, Kind, Result};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{self, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::{env, fs, thread, time::Duration};

/// The folders that every Supernote has at its top, and the cloud with it.
const FOLDERS: [&str; 6] = ["Note", "Document", "EXPORT", "SCREENSHOT", "INBOX", "MyStyle"];

fn usage<T>() -> Result<T> {
    error(Kind::Usage, "usage: sncloud login [--stdin] | logout | sync [--dry-run] [--download-only] [--every MINUTES] [--allow-deletes] DIR [FOLDER...] | status | marks DIR | pull DIR [FOLDER]")
}

fn api() -> String {
    env::var("SNCLOUD_API").unwrap_or_else(|_| cloud::API.to_string())
}

/// This program's folder among the user's settings (`kind` CONFIG) or records (`kind` STATE).
fn home(kind: &str, usual: &str) -> Result<PathBuf> {
    let set = env::var_os(format!("XDG_{kind}_HOME")).filter(|set| !set.is_empty()).map(PathBuf::from);
    let base = set.or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(usual)));
    Ok(base.ok_or("HOME is not set")?.join("sncloud"))
}

/// Where the key from a login is kept.
fn key_file() -> Result<PathBuf> {
    Ok(home("CONFIG", ".config")?.join("token"))
}

fn key() -> Result<String> {
    match fs::read_to_string(key_file()?) {
        Ok(key) => Ok(key.trim().to_string()),
        Err(_) => error(Kind::Login, "not logged in: run `sncloud login` first"),
    }
}

/// What the last run of `sync` left for others to read.
fn status() -> BTreeMap<String, String> {
    let text = home("STATE", ".local/state").and_then(|home| Ok(fs::read_to_string(home.join("status"))?)).unwrap_or_default();
    text.lines().filter_map(|line| line.split_once('=')).map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

fn note(changes: &[(&str, String)]) -> Result<()> {
    let (mut status, home) = (status(), home("STATE", ".local/state")?);
    for (name, value) in changes {
        status.insert(name.to_string(), value.replace(['\n', '\r'], " "));
    }
    fs::create_dir_all(&home)?;
    Ok(sync::replace(&home.join("status"), &status.iter().map(|(name, value)| format!("{name}={value}\n")).collect::<String>())?)
}

/// A line typed by the user; a secret one is not shown while it is typed.
fn typed(question: &str, secret: bool) -> Result<String> {
    eprint!("{question}");
    io::stderr().flush()?;
    // Without a terminal there is nothing to hide, and stty's complaint says nothing to the user.
    let stty = |echo| Command::new("stty").arg(echo).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
    let hide = |hide: bool| secret && stty(if hide { "-echo" } else { "echo" });
    hide(true);
    let read = line();
    if hide(false) {
        eprintln!();
    }
    read
}

/// The next line of the input, without its end.
fn line() -> Result<String> {
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return error(Kind::Other, "the input ended before the login did");
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

/// One run of `sync`, with what came of it written down for `status`.
fn once(root: &Path, folders: &[String], dry: bool, allow_deletes: bool, read_only: bool) -> Result<()> {
    let mut counts = sync::Counts::default();
    let run = |counts: &mut sync::Counts| {
        let key = key()?;
        if !dry {
            note(&[("state", "syncing".into()), ("started", sync::now().to_string()), ("folder", root.display().to_string())])?;
        }
        let mut cloud = Cloud::new(&api(), Some(key));
        cloud.read_only = read_only;
        sync::run(&mut cloud, root, folders, dry, allow_deletes, counts)
    };
    let result = match run(&mut counts) {
        Ok(()) if counts.failed > 0 => error(Kind::Other, format!("{} steps failed, as said above", counts.failed)),
        other => other,
    };
    if dry {
        return result;
    }
    let (state, said) = match &result {
        Ok(()) => ("ok", String::new()),
        Err(wrong) => (if wrong.kind == Kind::Login { "login-needed" } else { "failed" }, wrong.text.clone()),
    };
    let mut changes = vec![("state", state.to_string()), ("error", said), ("finished", sync::now().to_string())];
    let counted = [
        ("downloaded", counts.downloaded), ("uploaded", counts.uploaded), ("deleted_here", counts.deleted_here), ("deleted_cloud", counts.deleted_cloud),
        ("moved", counts.moved), ("conflicts", counts.conflicts), ("waiting", counts.waiting), ("skipped", counts.skipped), ("failed", counts.failed),
    ];
    changes.extend(counted.map(|(name, count)| (name, count.to_string())));
    if result.is_ok() {
        changes.push(("last_ok", sync::now().to_string()));
    }
    let noted = note(&changes);
    result.and(noted)
}

/// Brings the folder `to` in line with the cloud's folder `id`; returns how many files came.
fn pull(cloud: &mut Cloud, id: &Value, to: &Path) -> Result<usize> {
    fs::create_dir_all(to)?;
    let mut came = 0;
    for entry in cloud.list(id)? {
        if !plain(&entry.name) {
            return error(Kind::Other, format!("a name that cannot be used: {:?}", entry.name));
        }
        let path = to.join(&entry.name);
        if entry.folder {
            came += pull(cloud, &entry.id, &path)?;
        } else if !md5_of(&path).is_ok_and(|have| have == entry.md5) {
            let part = path.with_extension("part");
            cloud.download(&entry.id, &part)?;
            // Only what the cloud says it has is kept: not half a file, not an error page.
            if md5_of(&part)? != entry.md5 {
                eprintln!("sncloud: {}: what came is not the file, left as it was", path.display());
                fs::remove_file(part)?;
                continue;
            }
            fs::rename(part, &path)?;
            println!("{}", path.display());
            came += 1;
        }
    }
    Ok(came)
}

fn command(arguments: &[&str]) -> Result<()> {
    match *arguments {
        ["login"] | ["login", "--stdin"] => {
            let piped = arguments.len() == 2;
            let code = || {
                if piped {
                    println!("code");
                    return line();
                }
                typed("The cloud sent a code to that address. Code: ", false)
            };
            let login = || -> Result<()> {
                let (account, password) = if piped { (line()?, line()?) } else { (typed("Supernote account (e-mail): ", false)?, typed("Password: ", true)?) };
                let key = Cloud::new(&api(), None).login(account.trim(), &password, code)?;
                let file = key_file()?;
                fs::create_dir_all(file.parent().ok_or("no folder for the key")?)?;
                // For the user's eyes only, also when the file was there already.
                fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&file)?.write_all(key.as_bytes())?;
                Ok(fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?)
            };
            let result = login();
            match &result {
                Ok(()) if piped => println!("ok"),
                Ok(()) => eprintln!("Logged in."),
                Err(wrong) if piped => println!("error {}", wrong.text.replace(['\n', '\r'], " ")),
                Err(_) => {}
            }
            result
        }
        ["logout"] => {
            let file = key_file()?;
            if let Ok(key) = fs::read_to_string(&file) {
                Cloud::new(&api(), Some(key.trim().to_string())).logout();
                fs::remove_file(file)?;
            }
            Ok(())
        }
        ["sync", ref rest @ ..] => {
            let (mut dry, mut allow_deletes, mut read_only, mut every, mut places) = (false, false, false, None, Vec::new());
            let mut rest = rest.iter();
            while let Some(&argument) = rest.next() {
                match argument {
                    "--dry-run" => dry = true,
                    "--allow-deletes" => allow_deletes = true,
                    "--download-only" => read_only = true,
                    "--every" => match rest.next().and_then(|minutes| minutes.parse::<u64>().ok()) {
                        Some(minutes) if minutes > 0 => every = Some(minutes),
                        _ => return usage(),
                    },
                    option if option.starts_with("--") => return usage(),
                    place => places.push(place.to_string()),
                }
            }
            let Some((root, folders)) = places.split_first() else { return usage() };
            let folders = if folders.is_empty() { FOLDERS.map(String::from).to_vec() } else { folders.to_vec() };
            if folders.iter().any(|folder| !plain(folder) || folder.starts_with('.')) {
                return error(Kind::Usage, "a FOLDER is the name of a folder at the top of the cloud, like Note");
            }
            let root = std::path::absolute(root)?;
            loop {
                let result = once(&root, &folders, dry, allow_deletes, read_only);
                let Some(minutes) = every else { return result };
                match result {
                    // Waiting does not bring a login.
                    Err(wrong) if wrong.kind == Kind::Login => return Err(wrong),
                    Err(wrong) => eprintln!("sncloud: {wrong}"),
                    Ok(()) => {}
                }
                thread::sleep(Duration::from_secs(minutes * 60));
            }
        }
        ["status"] => {
            let mut status = status();
            // A run that was killed could not say so: it is running only while it holds its lock.
            if status.get("state").is_some_and(|state| state == "syncing") {
                let lock = status.get("folder").map(|folder| Path::new(folder).join(".sncloud/lock"));
                if !lock.and_then(|lock| fs::File::open(lock).ok()).is_some_and(|lock| lock.try_lock().is_err()) {
                    status.insert("state".to_string(), "interrupted".to_string());
                }
            }
            println!("logged_in={}", if key_file()?.exists() { "yes" } else { "no" });
            if status.is_empty() {
                println!("state=never");
            }
            status.iter().for_each(|(name, value)| println!("{name}={value}"));
            Ok(())
        }
        ["marks", dir] => {
            sync::marks(Path::new(dir)).iter().for_each(|(mark, path)| println!("{mark}\t{path}"));
            Ok(())
        }
        ["pull", to, ref folder @ ..] if folder.len() <= 1 => {
            let mut cloud = Cloud::new(&api(), Some(key()?));
            // From the top folder of the cloud down to the one that was asked for.
            let mut id = Cloud::top();
            for name in folder.first().copied().unwrap_or("Note").split('/').filter(|name| !name.is_empty()) {
                let found = cloud.list(&id)?.into_iter().find(|entry| entry.name == name && entry.folder);
                id = found.ok_or_else(|| cloud::Error { kind: Kind::Other, text: format!("the cloud has no folder {name}") })?.id;
            }
            eprintln!("{} files fetched", pull(&mut cloud, &id, Path::new(to))?);
            Ok(())
        }
        _ => usage(),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    match command(&arguments.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(wrong) => {
            eprintln!("sncloud: {wrong}");
            ExitCode::from(match wrong.kind {
                Kind::Usage => 2,
                Kind::Login => 3,
                _ => 1,
            })
        }
    }
}
