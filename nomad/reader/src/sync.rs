// SPDX-License-Identifier: Apache-2.0
//! Keeps the place in a document in step with KOReader on other devices, through the server that its
//! "Progress sync" uses: the public one, or one's own. The server keeps one place for each document
//! and account: the last one it was sent, by whichever device.
//!
//!     GET /users/auth                 is this the right name and key?
//!     GET /syncs/progress/DOCUMENT    {progress, percentage, device, device_id, timestamp}
//!     PUT /syncs/progress             the same, with document
//!
//! A document is known by its contents (`digest`), so it has to be the same file on all devices, and
//! KOReader's "Document matching method" has to be "Binary", which it is unless it was changed.
//!
//! Every time the server is asked first, and what another device left there that was not seen here
//! is never written over: the person is asked. So nothing depends on the clocks of the devices.
//!
//! `$NOMAD_STATE/kosync.txt`, for its owner's eyes only: server=, user=, key= (the password's MD5, which
//! is what the server takes for one) and device=, a number that tells this tablet from others.

use md5::{Digest, Md5};
use serde_json::{json, Value};
use std::{fs, io::{Read, Seek, SeekFrom, Write}, os::unix::fs::OpenOptionsExt, path::{Path, PathBuf}, sync::{mpsc, Arc}, time::Duration};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// KOReader's own server.
const PUBLIC: &str = "https://sync.koreader.rocks";
const DEVICE: &str = "Supernote Nomad";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What KOReader knows a file by: the MD5 of its first 1024 bytes and of as many at 1024, 4096 and so on,
/// each four times as far in. (Its code seems to begin at 256; LuaJIT's `lshift(1024, -2)` is 0.)
pub fn digest(file: &Path) -> std::io::Result<String> {
    let (mut file, mut sum) = (fs::File::open(file)?, Md5::new());
    for at in [0].into_iter().chain((0..=10).map(|n| 1024u64 << (2 * n))) {
        let mut piece = Vec::new();
        file.seek(SeekFrom::Start(at))?;
        Read::by_ref(&mut file).take(1024).read_to_end(&mut piece)?;
        sum.update(piece);
    }
    Ok(hex(&sum.finalize()))
}

/// A place in a document as the server has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// A PDF's page (from 1), or a place in a book (see `pointer`).
    pub progress: String,
    /// How much of the document that is, from 0 to 1.
    pub percentage: f64,
}

/// Where another device was in the document, not seen here before.
#[derive(Clone, Debug, PartialEq)]
pub struct Elsewhere {
    pub there: Progress,
    pub device: String,
    /// Tells this message from every other: to be handed to `Account::step` once it was seen.
    pub mark: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    server: String,
    user: String,
    key: String,
    device: String,
}

fn file(state: &Path) -> PathBuf {
    state.join("kosync.txt")
}

impl Account {
    /// The account that was logged in to, if any.
    pub fn load(state: &Path) -> Option<Self> {
        let text = fs::read_to_string(file(state)).ok()?;
        let get = |wanted: &str| text.lines().find_map(|line| line.strip_prefix(wanted)?.strip_prefix('=')).map(str::to_string).filter(|value| !value.is_empty());
        Some(Self { server: get("server")?, user: get("user")?, key: get("key")?, device: get("device")? })
    }

    /// Asks the server whether it knows the name and the password, and keeps them if so. `Err` is what to say.
    pub fn login(state: &Path, server: &str, user: &str, password: &str) -> Result<(), String> {
        let (server, user) = (server.trim().trim_end_matches('/'), user.trim());
        if user.is_empty() || password.is_empty() {
            return Err("Type the name and the password.".into());
        }
        let server = match server {
            "" => PUBLIC.to_string(),
            server if server.contains("://") => server.to_string(),
            server => format!("https://{server}"),
        };
        let mut device = [0; 16];
        fs::File::open("/dev/urandom").and_then(|mut random| random.read_exact(&mut device)).map_err(|e| format!("No random numbers: {e}"))?;
        // The tablet stays the same one to the server when the password is typed again.
        let device = Self::load(state).map_or(hex(&device), |old| old.device);
        let account = Self { server, user: user.to_string(), key: hex(&Md5::digest(password)), device };
        match account.call("GET", "/users/auth", None)? {
            (200, _) => {}
            (401 | 403, _) => return Err("The name or the password is wrong.".into()),
            (500.., _) => return Err("The server is out of order. Try again later.".into()),
            (code, _) => return Err(format!("This server does not sync KOReader's progress (answer {code}).")),
        }
        account.save(state).map_err(|e| format!("The account could not be kept: {e}"))
    }

    fn save(&self, state: &Path) -> std::io::Result<()> {
        fs::create_dir_all(state)?;
        let new = file(state).with_extension("new");
        let _ = fs::remove_file(&new); // its mode would stay what it was
        let text = format!("server={}\nuser={}\nkey={}\ndevice={}\n", self.server, self.user, self.key, self.device);
        fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?.write_all(text.as_bytes())?;
        fs::rename(new, file(state))
    }

    pub fn logout(state: &Path) -> std::io::Result<()> {
        fs::remove_file(file(state)).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    }

    /// One question to the server: its answer's code, and what it says. `Err` is what to say.
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<(u16, Value), String> {
        let trust = TlsConfig::builder().provider(TlsProvider::Rustls).root_certs(RootCerts::WebPki);
        // As in sncloud: ring is the cryptography that the build can make for the tablet.
        #[allow(deprecated)]
        let trust = trust.unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider())).build();
        // No redirects: the key goes to the server that was named and nowhere else.
        let config = ureq::Agent::config_builder().user_agent("nomad-reader").tls_config(trust).http_status_as_error(false).max_redirects(0).timeout_global(Some(Duration::from_secs(20)));
        let agent: ureq::Agent = config.build().into();
        let request = ureq::http::Request::builder().method(method).uri(format!("{}{path}", self.server));
        let request = request.header("accept", "application/vnd.koreader.v1+json").header("content-type", "application/json").header("x-auth-user", &self.user).header("x-auth-key", &self.key);
        let request = request.body(body.map_or(String::new(), |body| body.to_string())).map_err(|_| "This address cannot be used.")?;
        let mut answer = agent.run(request).map_err(|problem| match problem {
            ureq::Error::BadUri(_) => "This address cannot be used.",
            ureq::Error::Rustls(_) | ureq::Error::Tls(_) => "No safe connection to this server. Check the date and time of the tablet.",
            _ => "No connection. Turn on Wi-Fi and try again.",
        })?;
        let said = answer.body_mut().with_config().limit(1 << 20).read_to_string().unwrap_or_default();
        Ok((answer.status().as_u16(), serde_json::from_str(&said).unwrap_or(Value::Null)))
    }

    /// Brings the server and this tablet together on the document with this `digest`, in which reading
    /// is at `here`. If another device was somewhere else and that was not `seen`, that is the answer and
    /// nothing is changed; otherwise the server knows about `here` afterwards.
    pub fn step(&self, digest: &str, here: &Progress, seen: &str) -> Result<Option<Elsewhere>, String> {
        let (code, theirs) = self.call("GET", &format!("/syncs/progress/{digest}"), None)?;
        if code != 200 {
            return Err(format!("the server's answer was {code}"));
        }
        let text = |name: &str| match &theirs[name] {
            Value::String(text) => text.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        if let Some(percentage) = theirs["percentage"].as_f64() {
            let there = Progress { progress: text("progress"), percentage };
            let mark = format!("{} {} {}", text("timestamp"), text("device_id"), there.progress).replace(['\n', '\r'], " ");
            if there.progress == here.progress {
                return Ok(None);
            }
            if text("device_id") != self.device && mark != seen {
                return Ok(Some(Elsewhere { there, device: text("device"), mark }));
            }
        }
        let ours = json!({ "document": digest, "progress": here.progress, "percentage": here.percentage, "device": DEVICE, "device_id": self.device });
        match self.call("PUT", "/syncs/progress", Some(ours))?.0 {
            200 | 202 => Ok(None),
            code => Err(format!("the server's answer was {code}")),
        }
    }
}

/// `Account::step` for one document, beside the program that shows it.
pub struct Sync {
    ask: mpsc::Sender<(Progress, String)>,
    heard: mpsc::Receiver<Result<Option<Elsewhere>, String>>,
    /// An answer is still to come.
    pub busy: bool,
}

impl Sync {
    pub fn new(account: Account, document: PathBuf) -> Self {
        let ((ask, asked), (say, heard)) = (mpsc::channel::<(Progress, String)>(), mpsc::channel());
        std::thread::spawn(move || {
            let digest = digest(&document).map_err(|e| e.to_string());
            for (here, seen) in asked {
                let step = digest.clone().and_then(|digest| account.step(&digest, &here, &seen));
                if say.send(step).is_err() {
                    break;
                }
            }
        });
        Self { ask, heard, busy: false }
    }

    pub fn step(&mut self, here: Progress, seen: String) {
        self.busy = self.ask.send((here, seen)).is_ok();
    }

    /// What came of the last step, once.
    pub fn heard(&mut self) -> Option<Result<Option<Elsewhere>, String>> {
        let heard = self.heard.try_recv().ok()?;
        self.busy = false;
        Some(heard)
    }
}

/// The last step for a document that is being closed, in a program of its own, so that nobody has
/// to wait for the network.
pub fn leave(document: &Path, here: &Progress, seen: &str) {
    let started = std::env::current_exe().and_then(|reader| {
        let mut reader = std::process::Command::new(reader);
        reader.args(["sync", "step"]).arg(document).args([&here.progress, &here.percentage.to_string(), seen]);
        reader.stdin(std::process::Stdio::null()).spawn()
    });
    if let Err(problem) = started {
        eprintln!("reader: could not send the place: {problem}");
    }
}

/// `reader sync ...`: `Err` is what to say.
pub fn main(state: &Path, arguments: &[&str]) -> Result<(), String> {
    match arguments {
        ["login", "--stdin"] => {
            let lines: Vec<String> = std::io::stdin().lines().take(3).map_while(Result::ok).collect();
            let line = |n: usize| lines.get(n).map_or("", String::as_str);
            Account::login(state, line(0), line(1), line(2))
        }
        ["logout"] => Account::logout(state).map_err(|e| e.to_string()),
        ["step", document, progress, percentage, seen] => {
            let Some(account) = Account::load(state) else { return Ok(()) };
            let here = Progress { progress: progress.to_string(), percentage: percentage.parse().map_err(|_| "a number from 0 to 1 is wanted")? };
            account.step(&digest(Path::new(document)).map_err(|e| e.to_string())?, &here, seen).map(drop)
        }
        _ => Err("usage: reader sync login --stdin | logout | step FILE PROGRESS PERCENTAGE SEEN".into()),
    }
}
