// SPDX-License-Identifier: Apache-2.0
//! Supernote Cloud, as far as a file sync needs it: logging in, and files and folders both ways.
//!
//! It speaks HTTPS by itself (ureq on rustls, with ring for the cryptography) and brings the
//! certificates to trust along (webpki-roots): the tablet's system has no store of them. The
//! key goes to the cloud only, never to the store that holds the files' content.
//!
//! Ratta publishes no description of the cloud. The steps here follow open-source clients, and
//! may stop working whenever the cloud changes:
//! - supernote-cloud by rnbennett (github.com/rnbennett/supernote-cloud, Apache-2.0), which
//!   continues sncloud by Julian Prester (github.com/julianprester/sncloud, Apache-2.0): the
//!   login with its e-mailed code, and every call on files and folders;
//! - sncloud-go by ALTESSA SOLUTIONS (github.com/altessa-s/sncloud-go, MIT): the fields that
//!   count pages, the codes for a key that ran out, that a delete goes to the recycle bin;
//! - send-to-supernote by j-raghavan (github.com/j-raghavan/send-to-supernote, MIT): the code
//!   E0401, and that the cloud takes no files in its top folder.
//!
//! Nothing is copied from them: the names of calls and fields are the cloud's own.

use md5::{Digest as _, Md5};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use std::{fmt, fs, io};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const API: &str = "https://cloud.supernote.com/api";
/// The cloud serves browsers: the reference presents itself as one, and so does this.
const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
/// How many entries of a folder are asked for at a time.
const PAGE: usize = 100;
/// What the cloud answers when it no longer takes the key.
const KEY_RAN_OUT: [&str; 3] = ["E0401", "E0712", "E0085"];
/// What it answers to an e-mailed code that is wrong or too old: it then sends a new one.
const CODE_AGAIN: [&str; 3] = ["E1756", "E0101", "E1760"];

/// How far an error reaches.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Kind {
    /// The command was not understood.
    Usage,
    /// The cloud wants a new login: nothing works until then.
    Login,
    /// The cloud cannot be reached, or does not answer as a cloud: this run is over.
    Net,
    /// One file or one step failed: the rest goes on.
    Other,
}

#[derive(Debug)]
pub struct Error {
    pub kind: Kind,
    pub text: String,
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn error<T>(kind: Kind, text: impl Into<String>) -> Result<T> {
    Err(Error { kind, text: text.into() })
}

impl fmt::Display for Error {
    fn fmt(&self, to: &mut fmt::Formatter) -> fmt::Result {
        to.write_str(&self.text)
    }
}

impl From<io::Error> for Error {
    fn from(from: io::Error) -> Error {
        Error { kind: Kind::Other, text: from.to_string() }
    }
}

impl From<&str> for Error {
    fn from(text: &str) -> Error {
        Error { kind: Kind::Other, text: text.to_string() }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn md5(data: &[u8]) -> String {
    hex(&Md5::digest(data))
}

fn sha256(text: &str) -> String {
    hex(&Sha256::digest(text))
}

/// The checksum the cloud keeps of a file, without holding the file in memory.
pub fn md5_of(file: &Path) -> io::Result<String> {
    let (mut file, mut sum, mut block) = (fs::File::open(file)?, Md5::new(), vec![0; 1 << 16]);
    loop {
        match file.read(&mut block)? {
            0 => return Ok(hex(&sum.finalize())),
            read => sum.update(&block[..read]),
        }
    }
}

/// What the cloud takes in place of the password: mixed with a code it hands out for this login.
fn secret(password: &str, code: &str) -> String {
    sha256(&(md5(password.as_bytes()) + code))
}

/// The key inside the token that comes before an e-mailed code: its last digit says which part.
fn key(token: &str) -> Option<&str> {
    token.split('-').nth(token.chars().last()?.to_digit(10)? as usize)
}

/// Whether a name from the cloud can be a file of its own in a folder here, and nowhere else.
pub fn plain(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains(['/', '\0'])
}

/// What the cloud says went wrong.
fn refused(answer: &Value) -> String {
    let text = |field| answer[field].as_str().unwrap_or_default();
    format!("{} {} {}", text("errorCode"), text("errorMsg"), text("error")).trim().to_string()
}

/// A number that the cloud may also send as text.
fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

/// A request that got no answer.
fn lost<T>(wrong: ureq::Error) -> Result<T> {
    // Not the address itself: it may carry a signature.
    let text = if let ureq::Error::BadUri(_) = wrong { "an address that cannot be used".to_string() } else { wrong.to_string() };
    error(Kind::Net, text)
}

fn headed<Any>(request: ureq::RequestBuilder<Any>, headers: &[(&str, &str)]) -> ureq::RequestBuilder<Any> {
    headers.iter().filter(|(_, value)| !value.is_empty()).fold(request, |request, (name, value)| request.header(*name, *value))
}

/// A file or folder as the cloud lists it.
#[derive(Debug, Clone)]
pub struct Entry {
    /// The cloud's number for it, sent back exactly as it came.
    pub id: Value,
    /// The folder it is in.
    pub parent: Value,
    pub name: String,
    pub folder: bool,
    pub md5: String,
}

pub struct Cloud {
    agent: ureq::Agent,
    api: String,
    /// The key from a login.
    token: Option<String>,
    /// Proof that a request comes from this session; the cloud wants it with every request.
    session: String,
    /// What the cloud asked to be sent back with later requests.
    cookies: BTreeMap<String, String>,
    /// Nothing in the cloud may change: every call that would is refused here, whoever makes it.
    pub read_only: bool,
}

impl Cloud {
    /// The cloud's top folder.
    pub fn top() -> Value {
        json!(0)
    }

    pub fn new(api: &str, token: Option<String>) -> Cloud {
        let trust = TlsConfig::builder().provider(TlsProvider::Rustls).root_certs(RootCerts::WebPki);
        // rustls calls ring out of date because it has no post-quantum key exchange; it is the one the build can make.
        #[allow(deprecated)]
        let trust = trust.unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider())).build();
        // Refusals are read here, for what they say. A file may take as long as a slow line
        // needs, but not a line that went dead: the limits are on each step, not on the whole.
        let config = ureq::Agent::config_builder().user_agent(AGENT).tls_config(trust).http_status_as_error(false).max_redirects(0);
        let wait = Some(Duration::from_secs(120));
        let config = config.timeout_resolve(wait).timeout_connect(wait).timeout_per_read(wait).timeout_per_write(wait);
        Cloud { agent: config.build().into(), api: api.trim_end_matches('/').to_string(), token, session: String::new(), cookies: BTreeMap::new(), read_only: false }
    }

    /// One request to the cloud itself, a POST of `with` or a GET without it: the status, the
    /// proof of a session if one came, and what the cloud said.
    fn send(&mut self, what: &str, with: Option<&Value>) -> Result<(u16, Option<String>, Vec<u8>)> {
        let cookies = self.cookies.iter().map(|(name, value)| format!("{name}={value}")).collect::<Vec<_>>().join("; ");
        let (url, none) = (format!("{}{what}", self.api), String::new());
        let headers = [("X-XSRF-TOKEN", self.session.as_str()), ("x-access-token", self.token.as_ref().unwrap_or(&none)), ("Cookie", &cookies)];
        let response = match with {
            Some(with) => headed(self.agent.post(&url), &headers).header("Content-Type", "application/json").send(with.to_string()),
            None => headed(self.agent.get(&url), &headers).call(),
        };
        let mut response = response.or_else(lost)?;
        for cookie in response.headers().get_all("set-cookie").iter().filter_map(|cookie| cookie.to_str().ok()) {
            if let Some((name, value)) = cookie.split(';').next().unwrap_or_default().split_once('=') {
                self.cookies.insert(name.trim().to_string(), value.trim().to_string());
            }
        }
        let session = response.headers().get("x-xsrf-token").and_then(|session| session.to_str().ok()).map(String::from);
        let body = response.body_mut().with_config().limit(1 << 26).read_to_vec().or_else(lost)?;
        Ok((response.status().as_u16(), session, body))
    }

    fn renew(&mut self) -> Result<()> {
        match self.send("/csrf", None)? {
            (200, Some(session), _) => self.session = session,
            (status, ..) => return error(Kind::Net, format!("the cloud gave no session ({status})")),
        }
        Ok(())
    }

    fn call(&mut self, what: &str, with: Value) -> Result<Value> {
        if self.session.is_empty() {
            self.renew()?;
        }
        // A session that ran out is renewed, once.
        for last in [false, true] {
            let (status, _, body) = self.send(what, Some(&with))?;
            // The cloud may hand out a new proof with any answer.
            if let Some(new) = self.cookies.get("XSRF-TOKEN") {
                self.session = new.clone();
            }
            if status == 403 && !last {
                self.renew()?;
                continue;
            }
            let answer: Value = serde_json::from_slice(&body).unwrap_or_default();
            let code = answer["errorCode"].as_str().unwrap_or_default();
            if self.token.is_some() && (status == 401 || KEY_RAN_OUT.contains(&code)) {
                return error(Kind::Login, "the cloud does not take the key any more: log in again");
            }
            if status == 429 || status >= 500 {
                return error(Kind::Net, format!("{what}: the cloud answers {status}"));
            }
            if !(200..300).contains(&status) {
                return error(Kind::Other, format!("{what}: {status} {}", refused(&answer)));
            }
            return Ok(answer);
        }
        unreachable!()
    }

    /// Like `call`, for answers that have to say that it worked.
    fn ask(&mut self, what: &str, with: Value) -> Result<Value> {
        let answer = self.call(what, with)?;
        match answer["success"] == true {
            true => Ok(answer),
            false => error(Kind::Other, format!("{what}: {}", refused(&answer))),
        }
    }

    /// Logs in and returns the key. `code` is asked for the code that the cloud e-mails to the
    /// account when it does not know this program yet; a code that is not taken is asked for
    /// again, after the cloud sent a new one.
    pub fn login(&mut self, account: &str, password: &str, mut code: impl FnMut() -> Result<String>) -> Result<String> {
        let start = self.ask("/official/user/query/random/code", json!({ "countryCode": "1", "account": account }))?;
        let (random, time) = (start["randomCode"].as_str().ok_or("no code to log in with")?, &start["timestamp"]);
        let with = json!({
            "countryCode": 1, "account": account, "password": secret(password, random), "browser": "Chrome107",
            "equipment": "1", "loginMethod": "1", "timestamp": time, "language": "en",
        });
        let answer = self.call("/official/user/account/login/new", with)?;
        if answer["success"] == true {
            return Ok(answer["token"].as_str().ok_or("logged in, but no key came back")?.to_string());
        }
        // E1760: the cloud does not know this program yet and e-mails a code to the account.
        if answer["errorCode"] != "E1760" {
            return error(Kind::Other, refused(&answer));
        }
        let time = number(time).ok_or("no time to log in with")?;
        for _ in 0..3 {
            let before = self.ask("/user/validcode/pre-auth", json!({ "account": account }))?;
            let token = before["token"].as_str().ok_or("no token before the code")?;
            let sign = sha256(&format!("{account}{}", key(token).ok_or("a token of an unknown form")?));
            let sent = self.ask("/user/mail/validcode/send", json!({ "email": account, "timestamp": time, "token": token, "sign": sign }))?;
            let with = json!({
                "email": account, "validCode": code()?, "validCodeKey": sent["validCodeKey"].as_str().unwrap_or_default(),
                "timestamp": time, "browser": "Chrome107", "equipment": "4",
            });
            let answer = self.call("/official/user/sms/login", with)?;
            if answer["success"] == true {
                // The code opened a session; the key is asked for within it.
                let answer = self.call("/user/query/token", json!({}))?;
                return Ok(answer["token"].as_str().ok_or("the code was taken, but no key came back")?.to_string());
            }
            if !CODE_AGAIN.contains(&answer["errorCode"].as_str().unwrap_or_default()) {
                return error(Kind::Other, refused(&answer));
            }
        }
        error(Kind::Other, "three codes were not taken")
    }

    /// Tells the cloud that the key is given up. It may not listen: the key is forgotten here anyway.
    pub fn logout(&mut self) {
        let _ = self.call("/user/logout", json!({}));
    }

    /// The entries of the cloud's folder `id`: all of them, or an error.
    pub fn list(&mut self, id: &Value) -> Result<Vec<Entry>> {
        let mut all: Vec<Entry> = Vec::new();
        let mut total = None;
        for page in 1..=10_000 {
            let with = json!({ "directoryId": id, "pageNo": page, "pageSize": PAGE, "order": "time", "sequence": "desc" });
            let answer = self.ask("/file/list/query", with)?;
            let entries = answer["userFileVOList"].as_array().ok_or("a folder without a list")?;
            total = number(&answer["total"]);
            let before = all.len();
            for entry in entries {
                let name = entry["fileName"].as_str().ok_or("an entry without a name")?.to_string();
                let (id, folder) = (entry["id"].clone(), entry["isFolder"] == "Y" || entry["isFolder"] == true);
                if id.is_null() {
                    return error(Kind::Other, "an entry without a number");
                }
                // The same entry again would mean that the cloud does not count pages as we do.
                if !all.iter().any(|have| have.id == id) {
                    let md5 = entry["md5"].as_str().unwrap_or_default().to_lowercase();
                    all.push(Entry { id, parent: entry["directoryId"].clone(), name, folder, md5 });
                }
            }
            // The cloud's own count is only a lower bound: on 2026-12-25 it said 5 for a folder of which it
            // listed 6. So the pages are read until one comes short or brings nothing new, and longer while
            // the count says there is more.
            let short = total.is_some_and(|total| (all.len() as u64) < total);
            if all.len() == before || (entries.len() < PAGE && !short) {
                break;
            }
        }
        // Half a list would look like files deleted in the cloud. More than it counted is no loss.
        match total {
            Some(total) if (all.len() as u64) < total => error(Kind::Net, format!("the cloud listed {} of {total} entries of a folder", all.len())),
            _ => Ok(all),
        }
    }

    /// Fetches the file `id` into `to`. Whether it is the right file is for the caller to check.
    pub fn download(&mut self, id: &Value, to: &Path) -> Result<()> {
        let answer = self.ask("/file/download/url", json!({ "id": id, "type": 0 }))?;
        let url = answer["url"].as_str().ok_or("no address to fetch from")?;
        let mut response = self.agent.get(url).call().or_else(lost)?;
        if response.status() != 200 {
            return error(Kind::Other, format!("the cloud's store answers {}", response.status().as_u16()));
        }
        if let Err(cut) = io::copy(&mut response.body_mut().as_reader(), &mut fs::File::create(to)?) {
            let _ = fs::remove_file(to);
            return error(Kind::Net, format!("the file did not come whole: {cut}"));
        }
        Ok(())
    }

    /// Sends `file` into the cloud's folder `folder` under `name`. `still` is asked, once the
    /// content is over there, whether the file is still the one with this checksum.
    fn may_write(&self) -> Result<()> {
        if self.read_only { error(Kind::Other, "not sent: this run only downloads") } else { Ok(()) }
    }

    pub fn upload(&mut self, folder: &Value, name: &str, file: &Path, md5: &str, size: u64, still: impl Fn() -> bool) -> Result<()> {
        self.may_write()?;
        let slot = self.ask("/file/upload/apply", json!({ "directoryId": folder, "fileName": name, "md5": md5, "size": size }))?;
        let text = |field| slot[field].as_str().filter(|text| !text.is_empty());
        let (Some(url), Some(pass), Some(date)) = (text("url"), text("s3Authorization"), text("xamzDate")) else {
            return error(Kind::Other, "the cloud wants the file sent in a way that this program does not know");
        };
        // shortcut: one PUT whatever the size, as the Python clients do, split into parts if the cloud refuses big files (sncloud-go sends 8 MiB parts).
        let request = headed(self.agent.put(url), &[("Authorization", pass), ("x-amz-date", date), ("x-amz-content-sha256", "UNSIGNED-PAYLOAD")]);
        let response = request.send(fs::File::open(file)?).or_else(lost)?;
        if !response.status().is_success() {
            // The store says why in a short word of its own.
            let (status, said) = (response.status().as_u16(), response.into_body().read_to_string().unwrap_or_default());
            let why = said.split_once("<Code>").and_then(|(_, rest)| rest.split_once("</Code>")).map_or("", |(why, _)| why);
            return error(Kind::Other, format!("the cloud's store answers {status} {why}"));
        }
        if !still() {
            return error(Kind::Other, "it changed while it was sent; the next run sends it again");
        }
        let inner = url.split(['?', '#']).next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
        self.ask("/file/upload/finish", json!({ "directoryId": folder, "fileName": name, "fileSize": size, "innerName": inner, "md5": md5 }))?;
        Ok(())
    }

    /// Makes the folder `name` in the cloud's folder `parent` and returns its number.
    pub fn mkdir(&mut self, parent: &Value, name: &str) -> Result<Value> {
        self.may_write()?;
        self.ask("/file/folder/add", json!({ "directoryId": parent, "fileName": name }))?;
        let made = self.list(parent)?.into_iter().find(|entry| entry.folder && entry.name == name);
        Ok(made.ok_or("the cloud made a folder and does not list it")?.id)
    }

    /// Puts `id` from the cloud's folder `parent` into the cloud's recycle bin.
    pub fn delete(&mut self, parent: &Value, id: &Value) -> Result<()> {
        self.may_write()?;
        self.ask("/file/delete", json!({ "directoryId": parent, "idList": [id] })).map(drop)
    }

    pub fn rename(&mut self, id: &Value, name: &str) -> Result<()> {
        self.may_write()?;
        self.ask("/file/rename", json!({ "id": id, "newName": name })).map(drop)
    }

    /// Moves `id` from the cloud's folder `from` into its folder `to`.
    pub fn relocate(&mut self, id: &Value, from: &Value, to: &Value) -> Result<()> {
        self.may_write()?;
        self.ask("/file/move", json!({ "directoryId": from, "goDirectoryId": to, "idList": [id] })).map(drop)
    }
}

#[test]
fn sums() {
    assert_eq!(md5(b"password"), "5f4dcc3b5aa765d61d8327deb882cf99");
    assert_eq!(secret("password", "abc123"), "f37aa2f465d76cb4d677caae18c3fe6e221f025b2b1ed43116f4620c58a94aaa");
    assert_eq!((key("aa-bb-cc-2"), key("aa-bb-0"), key("aa-bb-7"), key("aa-bb"), key("")), (Some("cc"), Some("aa"), None, None, None));
}

#[test]
fn names_from_the_cloud_stay_in_their_folder() {
    assert!(plain("Árvíztűrő 2026.note") && plain("..note") && plain("a\\b"));
    assert!(!plain("..") && !plain(".") && !plain("") && !plain("a/b") && !plain("/etc/passwd") && !plain("a\0"));
}

#[test]
fn what_the_cloud_says() {
    assert_eq!(refused(&json!({ "success": false, "errorCode": "E1760", "errorMsg": "verify" })), "E1760 verify");
    assert_eq!(refused(&json!({ "error": "CSRF token validation failed", "code": "X" })), "CSRF token validation failed");
    assert_eq!(refused(&Value::Null), "");
    assert_eq!((number(&json!(7)), number(&json!("7")), number(&json!("x")), number(&Value::Null)), (Some(7), Some(7), None, None));
}

#[test]
fn read_only_refuses_every_change_before_any_request() {
    // Nothing listens on that port: a call that got as far as the network would say so instead.
    let mut cloud = Cloud::new("http://127.0.0.1:1", None);
    cloud.read_only = true;
    let (a, b) = (json!(1), json!(2));
    let refused = [
        cloud.delete(&a, &b).unwrap_err(),
        cloud.rename(&a, "x").unwrap_err(),
        cloud.relocate(&a, &a, &b).unwrap_err(),
        cloud.mkdir(&a, "x").unwrap_err(),
        cloud.upload(&a, "x", Path::new("/nonexistent"), "", 0, || true).unwrap_err(),
    ];
    assert!(refused.iter().all(|error| error.text.contains("only downloads")), "{:?}", refused.iter().map(|e| &e.text).collect::<Vec<_>>());
}
