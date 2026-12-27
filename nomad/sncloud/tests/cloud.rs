// SPDX-License-Identifier: Apache-2.0
//! The whole program against a stand-in for Supernote Cloud.
//!
//! The stand-in is a small web server in this file. Its answers are written by hand after what
//! the open-source clients named in src/cloud.rs send and expect; nobody has compared them with
//! the real cloud. No test talks to Supernote, or to anything but this machine: the program is
//! started with nothing in its environment but the stand-in's address and folders of its own.

use md5::{Digest as _, Md5};
use serde_json::{json, Value};
use sha2::Sha256;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

const ACCOUNT: &str = "someone@example.com";
const PASSWORD: &str = "correct horse battery";
const KEY: &str = "KEY-1";
const TOP: [&str; 6] = ["Note", "Document", "EXPORT", "SCREENSHOT", "INBOX", "MyStyle"];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn md5(data: &[u8]) -> String {
    hex(&Md5::digest(data))
}

fn sha256(text: &str) -> String {
    hex(&Sha256::digest(text))
}

#[derive(Clone)]
struct Item {
    id: u64,
    parent: u64,
    name: String,
    folder: bool,
    data: Vec<u8>,
    /// In the recycle bin.
    binned: bool,
}

/// What the stand-in holds, and the ways in which a test can make it misbehave.
#[derive(Default)]
struct World {
    items: Vec<Item>,
    next: u64,
    /// What was sent to the store of contents, by the name the store gave it.
    objects: HashMap<String, Vec<u8>>,
    /// Every request: method, path, and what was sent if it was JSON.
    log: Vec<String>,
    /// What the stand-in found wrong with a request, apart from answering it with an error.
    faults: Vec<String>,
    session: u32,
    signed_in: bool,
    code: String,
    posts: usize,

    /// The cloud e-mails a code at login.
    wants_code: bool,
    /// The key ran out: answered with status 401 ("401") or with a code in the answer.
    key_dead: Option<&'static str>,
    /// The session's proof stops being valid at this many requests.
    session_ends_at: Option<usize>,
    /// This many downloads break off half way.
    cut_downloads: u32,
    /// A call that gets no answer.
    hang: Option<&'static str>,
    /// Lists say that there are more entries than they give.
    short_lists: bool,
    /// Lists do not say how many entries there are.
    no_totals: bool,
    /// Lists count one entry too few, as the real cloud was seen to.
    low_totals: bool,
    /// Every page of a list is the first one.
    same_page: bool,
    /// A name that the cloud takes no file under.
    unwelcome: Option<&'static str>,
    /// What was sent is taken and then not listed.
    forgetful: bool,
}

impl World {
    fn add(&mut self, parent: u64, name: &str, folder: bool, data: &[u8]) -> u64 {
        self.next += 1;
        // Numbers too long for a float, as text: the form that sncloud-go says the cloud uses.
        let id = 778_000_000_000_000_000 + self.next;
        self.items.push(Item { id, parent, name: name.to_string(), folder, data: data.to_vec(), binned: false });
        id
    }

    fn live(&self, parent: u64) -> Vec<&Item> {
        self.items.iter().filter(|item| item.parent == parent && !item.binned).collect()
    }

    /// The entries at `path`; more than one if the cloud holds two of a name.
    fn at(&self, path: &str) -> Vec<Item> {
        let mut found = vec![Item { id: 0, parent: 0, name: String::new(), folder: true, data: Vec::new(), binned: false }];
        for name in path.split('/') {
            found = found.iter().flat_map(|folder| self.live(folder.id)).filter(|item| item.name == name).cloned().collect();
        }
        found
    }

    fn bin(&mut self, id: u64) {
        let inside: Vec<u64> = self.live(id).iter().map(|item| item.id).collect();
        inside.into_iter().for_each(|id| self.bin(id));
        self.items.iter_mut().filter(|item| item.id == id).for_each(|item| item.binned = true);
    }
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// Only half of the body is sent before the line drops.
    cut: bool,
}

fn reply(status: u16, body: Value) -> Reply {
    Reply { status, headers: Vec::new(), body: body.to_string().into_bytes(), cut: false }
}

fn no(code: &str, message: &str) -> Reply {
    reply(200, json!({ "success": false, "errorCode": code, "errorMsg": message }))
}

fn yes(mut with: Value) -> Reply {
    with["success"] = json!(true);
    with["errorCode"] = Value::Null;
    with["errorMsg"] = Value::Null;
    reply(200, with)
}

/// A number that came as a number or as text.
fn number(value: &Value) -> u64 {
    value.as_u64().or_else(|| value.as_str()?.parse().ok()).unwrap_or(u64::MAX)
}

fn answer(world: &mut World, port: u16, method: &str, target: &str, headers: &HashMap<String, String>, body: &[u8]) -> Reply {
    let path = target.split('?').next().unwrap();
    let header = |name: &str| headers.get(name).map(String::as_str).unwrap_or_default();
    let json: Value = serde_json::from_slice(body).unwrap_or_default();
    world.log.push(format!("{method} {path} {}", if json.is_null() { format!("<{} bytes>", body.len()) } else { json.to_string() }));

    // The store of contents: it knows nothing of the account, and must not be handed its key.
    if let Some(name) = path.strip_prefix("/store/") {
        if !header("x-access-token").is_empty() || !header("cookie").is_empty() {
            world.faults.push(format!("the key or the session went to the store with {method} {path}"));
        }
        return match (method, name.split_once('/')) {
            ("GET", Some(("get", id))) => match world.items.iter().find(|item| item.id.to_string() == id) {
                Some(item) => {
                    let cut = world.cut_downloads > 0;
                    world.cut_downloads -= u32::from(cut);
                    Reply { status: 200, headers: Vec::new(), body: item.data.clone(), cut }
                }
                None => Reply { status: 404, headers: Vec::new(), body: b"<Error><Code>NoSuchKey</Code></Error>".to_vec(), cut: false },
            },
            ("PUT", Some(("put", inner))) => {
                let signed = header("authorization") == format!("AWS4-HMAC-SHA256 Signature={inner}") && header("x-amz-date") == "20261225T120000Z";
                if !signed || header("x-amz-content-sha256") != "UNSIGNED-PAYLOAD" || !headers.contains_key("content-length") {
                    return Reply { status: 403, headers: Vec::new(), body: b"<Error><Code>SignatureDoesNotMatch</Code></Error>".to_vec(), cut: false };
                }
                world.objects.insert(inner.to_string(), body.to_vec());
                Reply { status: 200, headers: Vec::new(), body: Vec::new(), cut: false }
            }
            _ => reply(404, json!({})),
        };
    }

    let Some(call) = path.strip_prefix("/api") else { return reply(404, json!({})) };
    let proof = format!("xsrf-{}", world.session);
    if (method, call) == ("GET", "/csrf") {
        world.session += 1;
        let proof = format!("xsrf-{}", world.session);
        let headers = vec![("X-XSRF-TOKEN".to_string(), proof.clone()), ("Set-Cookie".to_string(), format!("XSRF-TOKEN={proof}; Path=/; Secure"))];
        return Reply { status: 200, headers, body: Vec::new(), cut: false };
    }
    world.posts += 1;
    if world.session_ends_at == Some(world.posts) {
        world.session += 1;
    }
    if method != "POST" || header("x-xsrf-token") != format!("xsrf-{}", world.session) || !header("cookie").contains(&format!("XSRF-TOKEN={proof}")) {
        return reply(403, json!({ "error": "CSRF token validation failed" }));
    }
    if header("content-type") != "application/json" || !header("user-agent").starts_with("Mozilla/5.0") {
        return reply(415, json!({ "error": "not what a browser sends" }));
    }

    // Logging in.
    match call {
        "/official/user/query/random/code" => return yes(json!({ "randomCode": "RC123", "timestamp": "1700000000" })),
        "/official/user/account/login/new" => {
            if json["account"] != ACCOUNT || json["password"] != sha256(&(md5(PASSWORD.as_bytes()) + "RC123")) || json["timestamp"] != "1700000000" {
                return no("E0019", "The account or the password is wrong");
            }
            return if world.wants_code { no("E1760", "Please use the verification code to verify your identity") } else { yes(json!({ "token": KEY })) };
        }
        "/user/validcode/pre-auth" => return yes(json!({ "token": "aa-bb-cc-2" })),
        "/user/mail/validcode/send" => {
            if json["sign"] != sha256(&format!("{ACCOUNT}cc")) || json["token"] != "aa-bb-cc-2" || json["timestamp"] != 1_700_000_000u64 {
                return no("E0000", "bad signature");
            }
            world.code = format!("{:06}", 100_000 + world.posts);
            return yes(json!({ "validCodeKey": format!("key-for-{}", world.code) }));
        }
        "/official/user/sms/login" => {
            if json["validCode"] != world.code.as_str() || json["validCodeKey"] != format!("key-for-{}", world.code) {
                return no("E1756", "The verification code is wrong or has expired");
            }
            world.signed_in = true;
            return Reply { headers: vec![("Set-Cookie".to_string(), "SESSION=s1; Path=/; HttpOnly".to_string())], ..yes(json!({})) };
        }
        "/user/query/token" => return if world.signed_in && header("cookie").contains("SESSION=s1") { yes(json!({ "token": KEY })) } else { yes(json!({ "token": null })) },
        _ => {}
    }

    // Everything else needs the key.
    match world.key_dead {
        Some("401") => return reply(401, json!({ "success": false, "errorMsg": "Invalid token" })),
        Some(code) => return no(code, "The token has expired"),
        None if header("x-access-token") != KEY => return reply(401, json!({ "success": false, "errorMsg": "Invalid token" })),
        None => {}
    }
    let (folder, ids) = (number(&json["directoryId"]), json["idList"].as_array().cloned().unwrap_or_default());
    match call {
        "/user/logout" => yes(json!({})),
        "/file/list/query" => {
            let mut entries = world.live(folder);
            entries.sort_by_key(|item| std::cmp::Reverse(item.id));
            let (size, page) = (number(&json["pageSize"]) as usize, if world.same_page { 1 } else { number(&json["pageNo"]) as usize });
            let listed: Vec<Value> = entries.iter().skip((page - 1) * size).take(size).map(|item| {
                let md5 = if item.folder { String::new() } else { md5(&item.data) };
                json!({
                    "id": item.id.to_string(), "directoryId": item.parent.to_string(), "fileName": item.name, "size": item.data.len(), "md5": md5,
                    "isFolder": if item.folder { "Y" } else { "N" }, "createTime": 1_700_000_000_000u64, "updateTime": 1_700_000_000_000u64,
                })
            }).collect();
            let mut list = json!({ "userFileVOList": listed, "total": (entries.len() + 5 * usize::from(world.short_lists)).saturating_sub(usize::from(world.low_totals)), "pages": entries.len().div_ceil(size), "size": size, "pageNum": page });
            if world.no_totals {
                list = json!({ "userFileVOList": list["userFileVOList"] });
            }
            yes(list)
        }
        "/file/download/url" => yes(json!({ "url": format!("http://127.0.0.1:{port}/store/get/{}?X-Amz-Signature=abc", number(&json["id"])) })),
        "/file/upload/apply" => {
            if folder == 0 {
                world.faults.push("a file was offered to the cloud's top folder".to_string());
                return no("E0000", "The top folder takes no files");
            }
            if world.unwelcome.is_some_and(|name| json["fileName"] == name) {
                return no("E0000", "This name is not allowed");
            }
            // As the real cloud answered for kinds of file it does not know.
            if json["fileName"].as_str().is_some_and(|name| name.ends_with(".notes")) {
                return no("E0324", "This file cannot be uploaded");
            }
            world.next += 1;
            let inner = format!("object-{}", world.next);
            yes(json!({ "url": format!("http://127.0.0.1:{port}/store/put/{inner}?x-id=PutObject"), "s3Authorization": format!("AWS4-HMAC-SHA256 Signature={inner}"), "xamzDate": "20261225T120000Z" }))
        }
        "/file/upload/finish" => {
            let Some(data) = world.objects.get(json["innerName"].as_str().unwrap_or_default()).cloned() else { return no("E0000", "nothing was sent to the store under this name") };
            if json["md5"] != md5(&data) || json["fileSize"] != data.len() || !world.items.iter().any(|item| item.id == folder && item.folder) {
                return no("E0000", "what was sent is not what was announced");
            }
            // A second file of a name is kept beside the first: the worst the cloud could do.
            if !world.forgetful {
                world.add(folder, json["fileName"].as_str().unwrap(), false, &data);
            }
            yes(json!({}))
        }
        "/file/folder/add" => {
            let name = json["fileName"].as_str().unwrap();
            if world.live(folder).iter().any(|item| item.name == name) {
                return no("E0322", "A folder of this name exists already");
            }
            world.add(folder, name, true, b"");
            yes(json!({}))
        }
        "/file/delete" => {
            if ids.is_empty() || !ids.iter().all(|id| world.live(folder).iter().any(|item| item.id == number(id))) {
                return no("E0308", "The file does not exist");
            }
            ids.iter().for_each(|id| world.bin(number(id)));
            yes(json!({}))
        }
        "/file/move" => {
            let to = number(&json["goDirectoryId"]);
            if ids.is_empty() || !ids.iter().all(|id| world.live(folder).iter().any(|item| item.id == number(id))) || !world.items.iter().any(|item| item.id == to && item.folder) {
                return no("E0308", "The file does not exist");
            }
            world.items.iter_mut().filter(|item| ids.iter().any(|id| number(id) == item.id)).for_each(|item| item.parent = to);
            yes(json!({}))
        }
        "/file/rename" => match world.items.iter_mut().find(|item| item.id == number(&json["id"]) && !item.binned) {
            Some(item) => {
                item.name = json["newName"].as_str().unwrap().to_string();
                yes(json!({}))
            }
            None => no("E0308", "The file does not exist"),
        },
        _ => reply(404, json!({ "error": "no such call" })),
    }
}

/// Serves one connection, request after request, as a web server does.
fn serve(world: &Mutex<World>, port: u16, mut stream: TcpStream) {
    let mut raw: Vec<u8> = Vec::new();
    let mut block = vec![0; 1 << 16];
    let mut more = |raw: &mut Vec<u8>, stream: &mut TcpStream| match stream.read(&mut block) {
        Ok(read) if read > 0 => raw.extend(&block[..read]),
        _ => raw.clear(),
    };
    loop {
        let end = loop {
            if let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                break end;
            }
            more(&mut raw, &mut stream);
            if raw.is_empty() {
                return;
            }
        };
        let head = String::from_utf8_lossy(&raw[..end]).to_string();
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap().split(' ');
        let (method, target) = (first.next().unwrap().to_string(), first.next().unwrap().to_string());
        let headers: HashMap<String, String> = lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name.trim().to_lowercase(), value.trim().to_string())).collect();
        if headers.get("expect").is_some_and(|expect| expect.eq_ignore_ascii_case("100-continue")) {
            stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
        }
        let length: usize = headers.get("content-length").and_then(|length| length.parse().ok()).unwrap_or(0);
        raw.drain(..end + 4);
        while raw.len() < length {
            let before = raw.len();
            more(&mut raw, &mut stream);
            if raw.len() <= before {
                return;
            }
        }
        let body: Vec<u8> = raw.drain(..length).collect();
        // A call that hangs gets no answer, and does nothing, for as long as the test says.
        if world.lock().unwrap().hang.is_some_and(|hang| target.starts_with(hang)) {
            world.lock().unwrap().log.push(format!("{method} {target} <no answer>"));
            while world.lock().unwrap().hang.is_some() {
                thread::sleep(Duration::from_millis(20));
            }
            return;
        }
        let reply = answer(&mut world.lock().unwrap(), port, &method, &target, &headers, &body);
        let mut head = format!("HTTP/1.1 {} Whatever\r\nContent-Length: {}\r\n", reply.status, reply.body.len());
        reply.headers.iter().for_each(|(name, value)| head += &format!("{name}: {value}\r\n"));
        let mut sent = (head + "\r\n").into_bytes();
        sent.extend(if reply.cut { &reply.body[..reply.body.len() / 2] } else { &reply.body[..] });
        if stream.write_all(&sent).is_err() || reply.cut {
            return;
        }
    }
}

/// A stand-in cloud, a home folder for the program, and a folder to sync.
struct Bench {
    world: Arc<Mutex<World>>,
    port: u16,
    home: PathBuf,
    dir: PathBuf,
}

impl Bench {
    /// Logged in, with the six folders that every account has.
    fn new(name: &str) -> Bench {
        let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("config/sncloud")).unwrap();
        fs::write(home.join("config/sncloud/token"), KEY).unwrap();
        let world = Arc::new(Mutex::new(World::default()));
        TOP.iter().for_each(|top| _ = world.lock().unwrap().add(0, top, true, b""));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (port, shared) = (listener.local_addr().unwrap().port(), world.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let world = shared.clone();
                thread::spawn(move || serve(&world, port, stream));
            }
        });
        Bench { world, port, dir: home.join("sync"), home }
    }

    fn command(&self, arguments: &[&str]) -> Command {
        // SNCLOUD_UNDER_TEST="qemu-aarch64-static target/aarch64-unknown-linux-musl/release/sncloud" tests the tablet's build.
        let under_test = env::var("SNCLOUD_UNDER_TEST").unwrap_or_else(|_| env!("CARGO_BIN_EXE_sncloud").to_string());
        let mut words = under_test.split(' ');
        let mut command = Command::new(words.next().unwrap());
        command.args(words);
        // Nothing of the real user's reaches the program: no home, no proxy, no other cloud.
        command.env_clear().env("PATH", env::var_os("PATH").unwrap()).env("HOME", &self.home);
        command.env("XDG_CONFIG_HOME", self.home.join("config")).env("XDG_STATE_HOME", self.home.join("state"));
        command.env("SNCLOUD_API", format!("http://127.0.0.1:{}/api", self.port)).args(arguments);
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        command
    }

    /// Runs the program with `input` on its input: how it ended, what it wrote, what it complained of.
    fn run_with(&self, arguments: &[&str], input: &str) -> (i32, String, String) {
        let mut child = self.command(arguments).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        (output.status.code().unwrap_or(-1), String::from_utf8_lossy(&output.stdout).to_string(), String::from_utf8_lossy(&output.stderr).to_string())
    }

    fn run(&self, arguments: &[&str]) -> (i32, String, String) {
        self.run_with(arguments, "")
    }

    /// One sync of the whole folder; what it did, line by line, in a fixed order.
    fn sync(&self) -> (i32, Vec<String>, String) {
        let (code, out, complaints) = self.run(&["sync", self.dir.to_str().unwrap()]);
        let mut lines: Vec<String> = out.lines().map(String::from).collect();
        lines.sort();
        (code, lines, complaints)
    }

    /// A sync that has to go well.
    fn synced(&self) -> Vec<String> {
        let (code, lines, complaints) = self.sync();
        assert_eq!((code, complaints.as_str()), (0, ""), "{lines:?}");
        lines
    }

    fn here(&self, path: &str, data: &[u8]) {
        let file = self.dir.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, data).unwrap();
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        fs::read(self.dir.join(path)).ok()
    }

    /// Puts a file into the cloud as another device would: a new one, or new content for an old one.
    fn there(&self, path: &str, data: &[u8]) {
        let mut world = self.world.lock().unwrap();
        let (folders, name) = path.rsplit_once('/').unwrap();
        let mut parent = 0;
        for folder in folders.split('/') {
            let found = world.live(parent).iter().find(|item| item.name == folder).map(|item| item.id);
            parent = found.unwrap_or_else(|| world.add(parent, folder, true, b""));
        }
        match world.items.iter_mut().find(|item| item.parent == parent && item.name == name && !item.binned) {
            Some(item) => item.data = data.to_vec(),
            None => _ = world.add(parent, name, false, data),
        }
    }

    /// What the cloud holds at `path`; fails if it holds two things of that name.
    fn cloud(&self, path: &str) -> Option<Vec<u8>> {
        let found = self.world.lock().unwrap().at(path);
        assert!(found.len() <= 1, "the cloud has {} entries at {path}", found.len());
        found.first().map(|item| item.data.clone())
    }

    fn delete_there(&self, path: &str) {
        let mut world = self.world.lock().unwrap();
        let id = world.at(path)[0].id;
        world.bin(id);
    }

    /// Every file (with its checksum) and folder in the cloud's folders that are synced.
    fn cloud_tree(&self) -> BTreeMap<String, String> {
        fn walk(world: &World, id: u64, at: &str, tree: &mut BTreeMap<String, String>) {
            for item in world.live(id) {
                let path = format!("{at}{}", item.name);
                assert!(tree.insert(path.clone(), if item.folder { "folder".to_string() } else { md5(&item.data) }).is_none(), "the cloud has two entries at {path}");
                if item.folder {
                    walk(world, item.id, &format!("{path}/"), tree);
                }
            }
        }
        let (world, mut tree) = (self.world.lock().unwrap(), BTreeMap::new());
        walk(&world, 0, "", &mut tree);
        tree
    }

    /// The same of the folder here, without what the program keeps for itself.
    fn tree(&self) -> BTreeMap<String, String> {
        fn walk(folder: &Path, at: &str, tree: &mut BTreeMap<String, String>) {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let (name, path) = (entry.file_name().to_str().unwrap().to_string(), entry.path());
                if name == ".sncloud" {
                    continue;
                }
                if entry.file_type().unwrap().is_symlink() {
                    tree.insert(format!("{at}{name}"), "link".to_string());
                } else if entry.file_type().unwrap().is_dir() {
                    tree.insert(format!("{at}{name}"), "folder".to_string());
                    walk(&path, &format!("{at}{name}/"), tree);
                } else {
                    tree.insert(format!("{at}{name}"), md5(&fs::read(path).unwrap()));
                }
            }
        }
        let mut tree = BTreeMap::new();
        walk(&self.dir, "", &mut tree);
        tree
    }

    /// Both sides hold the same, and the stand-in saw nothing that must not happen.
    fn assert_in_line(&self) {
        assert_eq!(self.tree(), self.cloud_tree());
        assert_eq!(self.world.lock().unwrap().faults, [] as [String; 0]);
    }

    /// The requests since the last call of this, without the ones that only look.
    fn changes(&self) -> Vec<String> {
        let log = std::mem::take(&mut self.world.lock().unwrap().log);
        log.into_iter().filter(|line| !line.starts_with("GET /api/csrf") && !line.starts_with("POST /api/file/list/query")).map(|line| line.split(' ').take(2).collect::<Vec<_>>().join(" ")).collect()
    }

    fn status(&self) -> BTreeMap<String, String> {
        let text = fs::read_to_string(self.home.join("state/sncloud/status")).unwrap_or_default();
        text.lines().filter_map(|line| line.split_once('=')).map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    fn knob(&self, turn: impl FnOnce(&mut World)) {
        turn(&mut self.world.lock().unwrap());
    }
}

/// Waits until `done` says yes; fails after ten seconds.
fn wait(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "waited in vain for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn kill(mut child: Child) {
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn login_from_a_program_keeps_only_the_key() {
    let bench = Bench::new("login");
    fs::remove_file(bench.home.join("config/sncloud/token")).unwrap();
    assert_eq!(bench.run(&["status"]).1, "logged_in=no\nstate=never\n");
    assert_eq!(bench.sync().0, 3, "without a login there is nothing to sync");

    let (code, out, _) = bench.run_with(&["login", "--stdin"], &format!("  {ACCOUNT} \r\n{PASSWORD}\n"));
    assert_eq!((code, out.as_str()), (0, "ok\n"));
    let file = bench.home.join("config/sncloud/token");
    assert_eq!(fs::read_to_string(&file).unwrap(), KEY);
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(bench.run(&["status"]).1.starts_with("logged_in=yes\n"));
    // The password itself goes nowhere: not to the cloud, not to a file.
    let log = bench.world.lock().unwrap().log.join("\n");
    assert!(log.contains("/official/user/account/login/new") && !log.contains(PASSWORD));
    for file in [file, bench.home.join("state/sncloud/status")] {
        let kept = fs::read_to_string(file).unwrap_or_default();
        assert!(!kept.contains(PASSWORD) && !kept.contains(ACCOUNT));
    }

    assert_eq!(bench.run(&["logout"]).0, 0);
    assert_eq!(bench.run(&["status"]).1.lines().next(), Some("logged_in=no"));
    assert_eq!(bench.changes().last().map(String::as_str), Some("POST /api/user/logout"));
}

#[test]
fn login_is_refused_and_says_so() {
    let bench = Bench::new("login-refused");
    fs::remove_file(bench.home.join("config/sncloud/token")).unwrap();
    let (code, out, _) = bench.run_with(&["login", "--stdin"], &format!("{ACCOUNT}\nnot the password\n"));
    assert_eq!((code, out.as_str()), (1, "error E0019 The account or the password is wrong\n"));
    assert!(!bench.home.join("config/sncloud/token").exists());
    // Half an input is no login either.
    let (code, out, _) = bench.run_with(&["login", "--stdin"], ACCOUNT);
    assert_eq!((code, out.as_str()), (1, "error the input ended before the login did\n"));
}

#[test]
fn login_with_a_code_from_the_mail() {
    let bench = Bench::new("login-code");
    fs::remove_file(bench.home.join("config/sncloud/token")).unwrap();
    bench.knob(|world| world.wants_code = true);
    let mut child = bench.command(&["login", "--stdin"]).spawn().unwrap();
    let (mut input, mut output) = (child.stdin.take().unwrap(), std::io::BufReader::new(child.stdout.take().unwrap()));
    let mut line = || {
        let mut line = String::new();
        std::io::BufRead::read_line(&mut output, &mut line).unwrap();
        line
    };
    writeln!(input, "{ACCOUNT}\n{PASSWORD}").unwrap();
    // A wrong code: the cloud sends a new one, and the program asks again.
    assert_eq!(line(), "code\n");
    let first = bench.world.lock().unwrap().code.clone();
    writeln!(input, "000000").unwrap();
    assert_eq!(line(), "code\n");
    let second = bench.world.lock().unwrap().code.clone();
    assert_ne!(first, second);
    writeln!(input, "{second}").unwrap();
    assert_eq!(line(), "ok\n");
    assert!(child.wait().unwrap().success());
    assert_eq!(fs::read_to_string(bench.home.join("config/sncloud/token")).unwrap(), KEY);
}

#[test]
fn first_sync_goes_both_ways_and_stays_in_its_folders() {
    let bench = Bench::new("both-ways");
    bench.there("Note/a.note", b"from the cloud");
    bench.there("Document/Books/deep/b.pdf", b"a book");
    bench.there("Note/same.note", b"same on both sides");
    bench.there("Note/empty-there/keep/x", b"");
    bench.delete_there("Note/empty-there/keep/x");
    bench.here("Note/same.note", b"same on both sides");
    bench.here("Note/c.note", b"from here");
    bench.here("Note/New/Deeper/d.note", b"deeper");
    bench.here("EXPORT/empty.txt", b"");
    fs::create_dir_all(bench.dir.join("INBOX/empty-here")).unwrap();
    // Nothing of this may leave the machine: outside the synced folders, hidden, or a link.
    let private = bench.home.join("private.txt");
    fs::write(&private, b"PRIVATE").unwrap();
    bench.here("top-level.txt", b"PRIVATE");
    bench.here("Other/x.note", b"PRIVATE");
    bench.here("Note/.hidden", b"PRIVATE");
    std::os::unix::fs::symlink(&private, bench.dir.join("Note/link.note")).unwrap();
    std::os::unix::fs::symlink(&bench.home, bench.dir.join("Note/linked-folder")).unwrap();

    let (code, lines, complaints) = bench.sync();
    assert_eq!(code, 0, "{complaints}");
    assert_eq!(lines, [
        "download Document/Books/deep/b.pdf", "download Note/a.note", "mkdir-cloud INBOX/empty-here", "mkdir-cloud Note/New", "mkdir-cloud Note/New/Deeper",
        "mkdir-here Document", "mkdir-here Document/Books", "mkdir-here Document/Books/deep", "mkdir-here MyStyle", "mkdir-here Note/empty-there", "mkdir-here Note/empty-there/keep",
        "mkdir-here SCREENSHOT", "upload EXPORT/empty.txt", "upload Note/New/Deeper/d.note", "upload Note/c.note",
    ]);
    assert!(complaints.contains("Note/link.note: neither a file nor a folder here, left alone") && complaints.contains("Note/linked-folder: neither"));
    assert_eq!(bench.read("Note/a.note").unwrap(), b"from the cloud");
    assert_eq!(bench.cloud("Note/New/Deeper/d.note").unwrap(), b"deeper");
    assert_eq!(bench.cloud("EXPORT/empty.txt").unwrap(), b"");
    let world = bench.world.lock().unwrap();
    assert!(world.items.iter().all(|item| item.data != b"PRIVATE" && !["top-level.txt", "Other", ".hidden", "link.note", "linked-folder"].contains(&item.name.as_str())));
    assert!(world.objects.values().all(|data| data != b"PRIVATE") && world.objects.len() == 3);
    assert_eq!(world.faults, [] as [String; 0]);
    drop(world);

    // What is left alone here is the only difference; a second run finds nothing to do.
    let mut local = bench.tree();
    for path in ["top-level.txt", "Other", "Other/x.note", "Note/.hidden", "Note/link.note", "Note/linked-folder"] {
        assert!(local.remove(path).is_some(), "{path}");
    }
    assert_eq!(local, bench.cloud_tree());
    bench.changes();
    let (code, lines, _) = bench.sync();
    assert_eq!((code, lines, bench.changes()), (0, vec![], vec![]));
    let status = bench.status();
    assert_eq!((status["state"].as_str(), status["downloaded"].as_str(), status["uploaded"].as_str(), status["error"].as_str()), ("ok", "0", "0", ""));
    assert_eq!(status["folder"], bench.dir.to_str().unwrap());
    assert!(status["last_ok"].parse::<u64>().unwrap() >= status["started"].parse::<u64>().unwrap());
}

#[test]
fn a_change_on_one_side_reaches_the_other() {
    let bench = Bench::new("changes");
    bench.here("Note/mine.note", b"one");
    bench.there("Note/theirs.note", b"one");
    bench.synced();
    bench.here("Note/mine.note", b"two, written here");
    bench.there("Note/theirs.note", b"two, written elsewhere");
    assert_eq!(bench.synced(), ["download Note/theirs.note", "upload Note/mine.note"]);
    assert_eq!(bench.cloud("Note/mine.note").unwrap(), b"two, written here");
    assert_eq!(bench.read("Note/theirs.note").unwrap(), b"two, written elsewhere");
    bench.assert_in_line();
    // The old version of the file sent anew is in the cloud's recycle bin, not gone.
    assert!(bench.world.lock().unwrap().items.iter().any(|item| item.binned && item.data == b"one"));
    assert_eq!(bench.synced(), [] as [&str; 0]);
    let status = bench.status();
    assert_eq!((status["downloaded"].as_str(), status["uploaded"].as_str()), ("0", "0"));
}

#[test]
fn a_change_on_both_sides_keeps_both() {
    let bench = Bench::new("conflict");
    bench.here("Note/a.note", b"one");
    // Never synced, and different: nobody can say which is newer.
    bench.here("Note/first.tar.gz", b"here");
    bench.there("Note/first.tar.gz", b"there");
    let lines = bench.synced();
    assert_eq!(lines.iter().filter(|line| !line.starts_with("mkdir-here ")).collect::<Vec<_>>(), ["conflict Note/first.tar.gz", "upload Note/a.note"]);
    bench.here("Note/a.note", b"two, written here");
    bench.there("Note/a.note", b"two, written elsewhere");
    assert_eq!(bench.synced(), ["conflict Note/a.note"]);
    assert_eq!(bench.status()["conflicts"], "1");
    bench.assert_in_line();

    let tree = bench.tree();
    let names: Vec<&str> = tree.keys().map(String::as_str).filter(|path| path.contains("conflict")).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names[0].starts_with("Note/a (conflict from this device 20") && names[0].ends_with(").note"), "{names:?}");
    assert!(names[1].starts_with("Note/first.tar (conflict from this device 20") && names[1].ends_with(").gz"), "{names:?}");
    assert_eq!((bench.read("Note/a.note").unwrap(), bench.read(names[0]).unwrap()), (b"two, written elsewhere".to_vec(), b"two, written here".to_vec()));
    assert_eq!((bench.cloud("Note/first.tar.gz").unwrap(), bench.cloud(names[1]).unwrap()), (b"there".to_vec(), b"here".to_vec()));
    assert_eq!(bench.synced(), [] as [&str; 0]);
}

#[test]
fn download_only_changes_nothing_in_the_cloud() {
    let bench = Bench::new("download-only");
    let only = |bench: &Bench| {
        let (code, out, complaints) = bench.run(&["sync", "--download-only", bench.dir.to_str().unwrap()]);
        assert_eq!((code, complaints.as_str()), (0, ""), "{out}");
        let mut lines: Vec<String> = out.lines().filter(|line| !line.starts_with("mkdir-here ")).map(String::from).collect();
        lines.sort();
        lines
    };
    bench.there("Note/cloud.note", b"from the cloud");
    bench.there("Note/both.note", b"the cloud's");
    bench.there("Note/gone-here.note", b"stays in the cloud");
    bench.here("Note/both.note", b"this side's");
    bench.here("Note/local.note", b"written here");
    bench.here("Document/New/paper.pdf", b"a folder the cloud has not");
    let before = bench.cloud_tree();
    assert_eq!(only(&bench), ["download Note/cloud.note", "download Note/gone-here.note", "waiting Note/both.note"]);
    assert_eq!((bench.status()["waiting"].as_str(), bench.status()["conflicts"].as_str()), ("1", "0"));
    // A file deleted here, one changed here, one changed there: only the last one travels.
    std::fs::remove_file(bench.dir.join("Note/gone-here.note")).unwrap();
    bench.here("Note/cloud.note", b"changed here");
    assert_eq!(only(&bench), ["waiting Note/both.note"]);
    assert_eq!(bench.cloud_tree(), before, "the cloud is as it was");
    assert_eq!(bench.read("Note/both.note").unwrap(), b"this side's");
    assert_eq!(bench.read("Note/local.note").unwrap(), b"written here");
    assert!(!bench.tree().keys().any(|path| path.contains("conflict")), "{:?}", bench.tree());
    assert!(bench.run(&["marks", bench.dir.to_str().unwrap()]).1.contains("waiting\tNote/both.note\n"));
    // Written here, sent by Android, written here again: the cloud's older version must not take the name.
    bench.there("Note/cloud.note", b"changed here");
    bench.here("Note/cloud.note", b"changed here, twice");
    assert_eq!(only(&bench), ["waiting Note/both.note", "waiting Note/cloud.note"]);
    assert_eq!(bench.read("Note/cloud.note").unwrap(), b"changed here, twice");
    // Once Android has sent the newest too, it is synced.
    bench.there("Note/cloud.note", b"changed here, twice");
    assert_eq!(only(&bench), ["waiting Note/both.note"]);
    assert!(bench.run(&["marks", bench.dir.to_str().unwrap()]).1.contains("synced\tNote/cloud.note\n"));
    // Nothing was forgotten: a run in both directions afterwards sends what was held back.
    let lines = bench.synced();
    assert!(lines.contains(&"upload Note/local.note".to_string()) && lines.contains(&"delete-cloud Note/gone-here.note".to_string()), "{lines:?}");
}

#[test]
fn a_deletion_is_passed_on_only_with_proof() {
    let bench = Bench::new("deletions");
    for name in ["gone-here", "gone-there", "edited-here-gone-there", "gone-here-edited-there", "stays"] {
        bench.here(&format!("Note/{name}.note"), name.as_bytes());
    }
    bench.here("Note/Old/in.note", b"in a folder that goes");
    bench.there("Document/Away/out.pdf", b"in a folder that goes in the cloud");
    bench.synced();
    bench.synced();

    fs::remove_file(bench.dir.join("Note/gone-here.note")).unwrap();
    fs::remove_file(bench.dir.join("Note/gone-here-edited-there.note")).unwrap();
    fs::remove_dir_all(bench.dir.join("Note/Old")).unwrap();
    bench.delete_there("Note/gone-there.note");
    bench.delete_there("Note/edited-here-gone-there.note");
    bench.delete_there("Document/Away");
    bench.here("Note/edited-here-gone-there.note", b"written after the sync");
    bench.there("Note/gone-here-edited-there.note", b"written elsewhere after the sync");
    bench.here("Note/new.note", b"never synced, and not in the cloud: new, not deleted");
    bench.changes();
    assert_eq!(bench.synced(), [
        "delete-cloud Note/Old/in.note", "delete-cloud Note/gone-here.note", "delete-here Document/Away/out.pdf", "delete-here Note/gone-there.note",
        "download Note/gone-here-edited-there.note", "rmdir-cloud Note/Old", "rmdir-here Document/Away", "upload Note/edited-here-gone-there.note", "upload Note/new.note",
    ]);
    bench.assert_in_line();
    let tree = bench.tree();
    assert_eq!(tree.keys().filter(|path| path.starts_with("Note/")).collect::<Vec<_>>(), ["Note/edited-here-gone-there.note", "Note/gone-here-edited-there.note", "Note/new.note", "Note/stays.note"]);
    assert!(!tree.contains_key("Document/Away"));
    // What was removed here is kept aside; what was removed there is in the cloud's recycle bin.
    assert_eq!(fs::read(bench.dir.join(".sncloud/trash/Note/gone-there.note")).unwrap(), b"gone-there");
    assert_eq!(fs::read(bench.dir.join(".sncloud/trash/Document/Away/out.pdf")).unwrap(), b"in a folder that goes in the cloud");
    assert!(bench.world.lock().unwrap().items.iter().any(|item| item.binned && item.name == "gone-here.note"));
    let status = bench.status();
    assert_eq!((status["deleted_here"].as_str(), status["deleted_cloud"].as_str()), ("2", "2"));

    // Without the state file nothing proves that a missing file was ever there: it comes back.
    bench.synced();
    fs::remove_file(bench.dir.join(".sncloud/state.json")).unwrap();
    fs::remove_file(bench.dir.join("Note/stays.note")).unwrap();
    bench.delete_there("Note/new.note");
    bench.changes();
    assert_eq!(bench.synced(), ["download Note/stays.note", "upload Note/new.note"]);
    assert!(bench.changes().iter().all(|call| call != "POST /api/file/delete"));
    bench.assert_in_line();

    // A state file that cannot be read proves as little.
    bench.synced();
    fs::write(bench.dir.join(".sncloud/state.json"), "{ half a fi").unwrap();
    fs::remove_file(bench.dir.join("Note/stays.note")).unwrap();
    let (code, lines, complaints) = bench.sync();
    assert_eq!((code, lines), (0, vec!["download Note/stays.note".to_string()]));
    assert!(complaints.contains("state.json cannot be read"));
}

#[test]
fn many_deletions_at_once_need_the_users_word() {
    let bench = Bench::new("many-deletions");
    (0..12).for_each(|count| bench.here(&format!("Note/{count}.note"), format!("note {count}").as_bytes()));
    bench.synced();
    bench.synced();
    // The folder is suddenly empty: a card that is not mounted, or a mistake.
    fs::remove_dir_all(bench.dir.join("Note")).unwrap();
    bench.changes();
    let (code, lines, complaints) = bench.sync();
    assert_eq!((code, lines, bench.changes()), (1, vec![], vec![]));
    assert!(complaints.contains("12 of the 12 synced files would be deleted"), "{complaints}");
    assert_eq!(bench.cloud_tree().len(), 6 + 12);
    assert_eq!(bench.status()["state"], "failed");
    // The dry run shows what it would be, and stops at the same place.
    let (code, out, _) = bench.run(&["sync", "--dry-run", bench.dir.to_str().unwrap()]);
    assert_eq!((code, out.lines().filter(|line| line.starts_with("delete-cloud Note/")).count()), (1, 12));
    // And with the user's word it is done; the folder itself, one of the six, stays.
    let (code, out, _) = bench.run(&["sync", "--allow-deletes", bench.dir.to_str().unwrap()]);
    assert_eq!((code, out.lines().count()), (0, 13), "{out}");
    assert_eq!(bench.cloud_tree().len(), 6);
    bench.assert_in_line();
}

#[test]
fn a_moved_file_is_moved_on_the_other_side() {
    let bench = Bench::new("moves");
    bench.here("Note/renamed-here.note", b"content one");
    bench.here("Note/moved-here.note", b"content two");
    bench.here("Note/both-here.note", b"content three");
    bench.here("Note/renamed-there.note", b"content four");
    bench.here("Document/moved-there.pdf", b"content five");
    bench.synced();
    bench.synced();
    fs::create_dir_all(bench.dir.join("Note/Sub")).unwrap();
    fs::rename(bench.dir.join("Note/renamed-here.note"), bench.dir.join("Note/new name.note")).unwrap();
    fs::rename(bench.dir.join("Note/moved-here.note"), bench.dir.join("Note/Sub/moved-here.note")).unwrap();
    fs::rename(bench.dir.join("Note/both-here.note"), bench.dir.join("Document/both.note")).unwrap();
    bench.knob(|world| {
        let (note, export) = (world.at("Note")[0].id, world.at("EXPORT")[0].id);
        world.items.iter_mut().filter(|item| item.name == "renamed-there.note").for_each(|item| item.name = "other name.note".to_string());
        world.items.iter_mut().filter(|item| item.name == "moved-there.pdf").for_each(|item| item.parent = export);
        assert_eq!(world.at("Note/other name.note")[0].parent, note);
    });
    bench.changes();
    assert_eq!(bench.synced(), [
        "mkdir-cloud Note/Sub", "move-cloud Note/both-here.note -> Document/both.note", "move-cloud Note/moved-here.note -> Note/Sub/moved-here.note",
        "move-cloud Note/renamed-here.note -> Note/new name.note", "move-here Document/moved-there.pdf -> EXPORT/moved-there.pdf",
        "move-here Note/renamed-there.note -> Note/other name.note",
    ]);
    // No content went over the line for it, and nothing was deleted.
    let mut calls = bench.changes();
    calls.sort();
    assert_eq!(calls, ["POST /api/file/folder/add", "POST /api/file/move", "POST /api/file/move", "POST /api/file/rename", "POST /api/file/rename"]);
    bench.assert_in_line();
    assert_eq!(bench.read("Note/other name.note").unwrap(), b"content four");
    assert_eq!(bench.cloud("Document/both.note").unwrap(), b"content three");
    assert_eq!(bench.status()["moved"], "5");
    assert_eq!(bench.synced(), [] as [&str; 0]);
}

#[test]
fn a_dry_run_changes_nothing() {
    let bench = Bench::new("dry-run");
    bench.here("Note/up.note", b"up");
    bench.there("Note/down.note", b"down");
    bench.here("Note/both.note", b"here");
    bench.there("Note/both.note", b"there");
    let (before, cloud_before) = (bench.tree(), bench.cloud_tree());
    let (code, out, complaints) = bench.run(&["sync", "--dry-run", bench.dir.to_str().unwrap()]);
    assert_eq!((code, complaints.as_str()), (0, ""));
    assert_eq!(out.lines().collect::<Vec<_>>(), ["mkdir-here Document", "mkdir-here EXPORT", "mkdir-here INBOX", "mkdir-here MyStyle", "mkdir-here SCREENSHOT", "conflict Note/both.note", "download Note/down.note", "upload Note/up.note"]);
    assert_eq!((bench.tree(), bench.cloud_tree(), bench.changes()), (before, cloud_before, vec![]));
    assert!(!bench.dir.join(".sncloud").exists() && bench.status().is_empty());
    // A folder that is not there yet can be asked about too.
    let nowhere = bench.home.join("not-there-yet");
    let (code, out, _) = bench.run(&["sync", "--dry-run", nowhere.to_str().unwrap(), "Note"]);
    assert_eq!((code, out.as_str(), nowhere.exists()), (0, "mkdir-here Note\ndownload Note/both.note\ndownload Note/down.note\n", false));
}

#[test]
fn only_the_folders_asked_for() {
    let bench = Bench::new("folders");
    bench.there("Note/a.note", b"a note");
    bench.there("Document/b.pdf", b"a document");
    bench.here("Document/c.pdf", b"stays here");
    let (code, out, _) = bench.run(&["sync", bench.dir.to_str().unwrap(), "Note"]);
    assert_eq!((code, out.as_str()), (0, "mkdir-here Note\ndownload Note/a.note\n"));
    assert!(bench.cloud("Document/c.pdf").is_none() && bench.read("Document/b.pdf").is_none());
    // A folder that the cloud does not have yet is made there.
    bench.here("Recipes/soup.note", b"soup");
    let (code, out, _) = bench.run(&["sync", bench.dir.to_str().unwrap(), "Recipes"]);
    assert_eq!((code, out.as_str()), (0, "mkdir-cloud Recipes\nupload Recipes/soup.note\n"));
    assert_eq!(bench.cloud("Recipes/soup.note").unwrap(), b"soup");
    for wrong in [vec!["sync"], vec!["sync", "dir", "../up"], vec!["sync", "dir", ".hidden"], vec!["sync", "--every", "0", "dir"], vec!["sync", "--never", "dir"], vec!["frobnicate"]] {
        assert_eq!(bench.run(&wrong).0, 2, "{wrong:?}");
    }
    assert_eq!(bench.world.lock().unwrap().faults, [] as [String; 0]);
}

#[test]
fn a_key_that_ran_out_stops_everything() {
    for (name, sign) in [("key-401", "401"), ("key-e0712", "E0712"), ("key-e0401", "E0401")] {
        let bench = Bench::new(name);
        bench.here("Note/a.note", b"one");
        bench.synced();
        bench.synced();
        fs::remove_file(bench.dir.join("Note/a.note")).unwrap();
        bench.here("Note/b.note", b"two");
        bench.knob(|world| world.key_dead = Some(sign));
        let (before, cloud_before) = (bench.tree(), bench.cloud_tree());
        bench.changes();
        let (code, lines, complaints) = bench.sync();
        assert_eq!((code, lines, bench.changes()), (3, vec![], vec![]), "{complaints}");
        assert!(complaints.contains("log in again"), "{complaints}");
        assert_eq!((bench.tree(), bench.cloud_tree()), (before, cloud_before));
        let status = bench.status();
        assert_eq!((status["state"].as_str(), status["error"].as_str()), ("login-needed", "the cloud does not take the key any more: log in again"));
        // Waiting does not help: the run that repeats ends too, and says why.
        assert_eq!(bench.run(&["sync", "--every", "1", bench.dir.to_str().unwrap()]).0, 3);
        // After a new login it goes on where it was.
        bench.knob(|world| world.key_dead = None);
        assert_eq!(bench.synced(), ["delete-cloud Note/a.note", "upload Note/b.note"]);
        assert_eq!(bench.status()["state"], "ok");
    }
}

#[test]
fn long_lists_come_in_pages() {
    for (name, no_totals, low_totals) in [("pages", false, false), ("pages-uncounted", true, false), ("pages-undercounted", false, true)] {
        let bench = Bench::new(name);
        bench.knob(|world| (world.no_totals, world.low_totals) = (no_totals, low_totals));
        (0..230).for_each(|count| bench.there(&format!("Note/Many/{count:03}.note"), format!("note {count}").as_bytes()));
        (0..100).for_each(|count| bench.there(&format!("Document/Exactly/{count:03}.pdf"), b"just one full page"));
        assert_eq!(bench.synced().iter().filter(|line| line.starts_with("download ")).count(), 330);
        bench.assert_in_line();
        assert_eq!(bench.synced(), [] as [&str; 0]);
    }
}

#[test]
fn half_a_list_deletes_nothing() {
    for (name, short_lists, no_totals) in [("list-short", true, false), ("list-repeats", false, false), ("list-repeats-uncounted", false, true)] {
        let bench = Bench::new(name);
        (0..230).for_each(|count| bench.here(&format!("Note/{count:03}.note"), format!("note {count}").as_bytes()));
        bench.synced();
        bench.synced();
        // The cloud now counts wrongly, or hands out the first page for every page.
        bench.knob(|world| (world.short_lists, world.same_page, world.no_totals) = (short_lists, !short_lists, no_totals));
        let before = bench.tree();
        bench.changes();
        let (code, lines, complaints) = bench.sync();
        assert_eq!((code, lines, bench.changes()), (1, vec![], vec![]), "{complaints}");
        assert_eq!(bench.tree(), before);
        assert_eq!(bench.status()["state"], "failed");
        assert!(!bench.dir.join(".sncloud/trash").exists());
    }
}

#[test]
fn odd_names_travel_unharmed() {
    let bench = Bench::new("odd-names");
    let names = [
        "Árvíztűrő tükörfúrógép.note", "日本語のノート 📓.note", "with space & ampersand=equals;semi.note", "quote\"double'single`back.note", "back\\slash\\n.note",
        "glob[1-3]{a,b}*?.note", "percent%20%2F#hash?query.note", "-leading-dash.note", "--config", "@at $dollar $(sub) ~tilde.note", "new\nline.note", "tab\there.note",
        " leading and trailing space ", "trailing dot.", "<angle>|pipe:colon.note", &("long".repeat(55) + ".note"),
    ];
    for (count, name) in names.iter().enumerate() {
        bench.here(&format!("Note/odd [here]/{name}"), format!("here {count}").as_bytes());
        bench.there(&format!("Document/odd {{there}}/{name}"), format!("there {count}").as_bytes());
    }
    // Names that cannot be a file here are left alone, and do not stop the rest.
    bench.knob(|world| {
        let folder = world.at("Document/odd {there}")[0].id;
        ["..", "a/../../../escape", ""].iter().for_each(|name| _ = world.add(folder, name, false, b"MUST NOT LAND"));
    });
    let (code, lines, complaints) = bench.sync();
    assert_eq!((code, lines.len()), (0, 5 + 2 + 2 * names.len()), "{complaints}");
    assert!(lines.contains(&"upload Note/odd [here]/new\\nline.note".to_string()), "{lines:?}");
    // (".." is passed over without a word, like every name that begins with a dot.)
    assert_eq!(complaints.matches("a name from the cloud that cannot be a file here, left alone").count(), 2, "{complaints}");
    for (count, name) in names.iter().enumerate() {
        assert_eq!(bench.cloud(&format!("Note/odd [here]/{name}")).unwrap(), format!("here {count}").as_bytes(), "{name}");
        assert_eq!(bench.read(&format!("Document/odd {{there}}/{name}")).unwrap(), format!("there {count}").as_bytes(), "{name}");
    }
    assert_eq!(bench.tree().len(), 6 + 2 + 2 * names.len());
    assert!(!bench.home.join("escape").exists() && !bench.dir.join("escape").exists());
    assert_eq!(bench.world.lock().unwrap().faults, [] as [String; 0]);
    // And once more: renamed, changed and deleted under those names.
    assert_eq!(bench.sync().1, [] as [&str; 0]);
    for name in names {
        fs::rename(bench.dir.join("Note/odd [here]").join(name), bench.dir.join("Note").join(name)).unwrap();
        bench.there(&format!("Document/odd {{there}}/{name}"), b"changed there");
    }
    let (code, lines, _) = bench.sync();
    assert_eq!((code, lines.len(), lines.iter().filter(|line| line.starts_with("move-cloud ")).count()), (0, 2 * names.len(), names.len()), "{lines:?}");
    for name in names {
        bench.delete_there(&format!("Note/{name}"));
        fs::remove_file(bench.dir.join("Document/odd {there}").join(name)).unwrap();
    }
    let (code, out, complaints) = bench.run(&["sync", "--allow-deletes", bench.dir.to_str().unwrap()]);
    assert_eq!((code, out.lines().filter(|line| line.starts_with("delete-")).count()), (0, 2 * names.len()), "{complaints}");
    assert_eq!(bench.tree().len(), 6 + 2);
}

#[test]
fn what_cannot_be_compared_is_left_alone() {
    let bench = Bench::new("left-alone");
    bench.here("Note/twice.note", b"here");
    bench.here("Note/fine.note", b"fine");
    bench.here("Note/thing", b"a file here");
    bench.there("Note/thing/inside.note", b"in a folder there");
    bench.here("Note/Twice/mine.note", b"mine");
    bench.knob(|world| {
        let note = world.at("Note")[0].id;
        world.add(note, "twice.note", false, b"one");
        world.add(note, "twice.note", false, b"two");
        let first = world.add(note, "Twice", true, b"");
        world.add(note, "Twice", true, b"");
        world.add(first, "theirs.note", false, b"theirs");
    });
    bench.changes();
    let (code, lines, complaints) = bench.sync();
    assert_eq!((code, lines.last().unwrap().as_str(), lines.len()), (0, "upload Note/fine.note", 6), "{complaints}");
    for said in ["Note/twice.note: two entries of this name in the cloud, left alone", "Note/Twice: two entries of this name", "Note/thing: a folder on one side and a file on the other, left alone"] {
        assert!(complaints.contains(said), "{complaints}");
    }
    let calls = bench.changes();
    assert!(calls.len() == 3 && calls[0] == "POST /api/file/upload/apply" && calls[1].starts_with("PUT /store/put/") && calls[2] == "POST /api/file/upload/finish", "{calls:?}");
    assert_eq!((bench.read("Note/twice.note").unwrap(), bench.read("Note/thing").unwrap()), (b"here".to_vec(), b"a file here".to_vec()));
    assert!(bench.read("Note/Twice/theirs.note").is_none() && bench.read("Note/thing/inside.note").is_none());
    assert_eq!(bench.world.lock().unwrap().at("Note/twice.note").len(), 2);
}

#[test]
fn a_broken_line_leaves_no_half_files() {
    let bench = Bench::new("broken-line");
    let big: Vec<u8> = (0..12_000_000u32).map(|count| (count % 251) as u8).collect();
    bench.there("Note/big.note", &big);
    bench.there("Note/small.note", b"small");
    bench.here("Document/big-up.pdf", &big[..11_000_000]);
    bench.knob(|world| world.cut_downloads = 1);
    let (code, lines, complaints) = bench.sync();
    // The line broke in the first download: the run ends there, and says so.
    assert_eq!((code, lines.last().unwrap().as_str()), (1, "upload Document/big-up.pdf"), "{complaints}");
    assert!(lines.iter().all(|line| !line.starts_with("download")), "{lines:?}");
    assert!(complaints.contains("the file did not come whole"), "{complaints}");
    assert!(bench.read("Note/big.note").is_none() && bench.read("Note/small.note").is_none());
    let status = bench.status();
    assert_eq!(status["state"], "failed");
    assert!(status["error"].contains("the file did not come whole") && !status.contains_key("last_ok"));
    // The next run does all of it, and nothing half-done is left lying about.
    assert_eq!(bench.synced(), ["download Note/big.note", "download Note/small.note"]);
    assert!(bench.read("Note/big.note").unwrap() == big && bench.cloud("Document/big-up.pdf").unwrap() == big[..11_000_000]);
    bench.assert_in_line();
    assert_eq!(fs::read_dir(bench.dir.join("Note")).unwrap().count(), 2);
    assert!(bench.status()["last_ok"].parse::<u64>().unwrap() > 0);
}

#[test]
fn a_killed_run_is_made_good_by_the_next() {
    for (name, hang, left) in [("killed-finish", "/api/file/upload/finish", "upload"), ("killed-store", "/store/get", "download"), ("killed-delete", "/api/file/delete", "delete")] {
        let bench = Bench::new(name);
        bench.here("Note/old.note", b"to be deleted");
        bench.synced();
        bench.synced();
        fs::remove_file(bench.dir.join("Note/old.note")).unwrap();
        bench.here("Note/up.note", b"on its way up");
        bench.there("Note/down.note", b"on its way down");
        bench.knob(|world| world.hang = Some(hang));
        let child = bench.command(&["sync", bench.dir.to_str().unwrap()]).spawn().unwrap();
        wait("the call that hangs", || bench.world.lock().unwrap().log.iter().any(|line| line.ends_with("<no answer>")));
        // While it runs, `status` says so, and a second run of the same folder steps back.
        assert!(bench.run(&["status"]).1.contains("\nstate=syncing\n"));
        let (code, _, complaints) = bench.sync();
        assert_eq!((code, complaints.contains("another sync of this folder is running")), (1, true), "{complaints}");
        kill(child);
        bench.knob(|world| world.hang = None);
        // The file says "syncing" for ever; `status` sees that nobody is.
        assert_eq!(bench.status()["state"], "failed", "the second run wrote last");
        fs::write(bench.home.join("state/sncloud/status"), format!("state=syncing\nfolder={}\n", bench.dir.display())).unwrap();
        assert!(bench.run(&["status"]).1.contains("\nstate=interrupted\n"));
        // Nothing is half there, and the next run finishes the work without doing any of it twice.
        assert!(bench.read("Note/down.note").is_none_or(|data| data == b"on its way down"));
        let lines = bench.synced();
        assert!(lines.iter().any(|line| line.starts_with(left)), "{lines:?}");
        bench.assert_in_line();
        assert_eq!(bench.tree().keys().filter(|path| path.starts_with("Note/")).collect::<Vec<_>>(), ["Note/down.note", "Note/up.note"]);
        assert_eq!(fs::read_dir(bench.dir.join("Note")).unwrap().count(), 2, "no part of a file is left");
        assert_eq!(bench.synced(), [] as [&str; 0]);
    }
}

#[test]
fn a_kind_of_file_the_cloud_does_not_take_stays_here_and_is_no_failure() {
    let bench = Bench::new("not-taken");
    bench.here("Note/ours.notes", b"our own format");
    bench.here("Note/theirs.note", b"theirs");
    for _ in 0..2 {
        let (code, lines, complaints) = bench.sync();
        assert_eq!(code, 0, "{complaints}");
        assert!(!lines.iter().any(|line| line.contains("ours.notes")), "{lines:?}");
        assert!(complaints.contains("sncloud: Note/ours.notes: the cloud takes no files of this kind; it stays on this device"), "{complaints}");
        let status = bench.status();
        assert_eq!((status["state"].as_str(), status["skipped"].as_str(), status["failed"].as_str()), ("ok", "1", "0"));
        assert_eq!((bench.cloud("Note/ours.notes"), bench.read("Note/ours.notes").unwrap(), bench.cloud("Note/theirs.note").unwrap()), (None, b"our own format".to_vec(), b"theirs".to_vec()));
    }
    // What a file list is told, without a word to the cloud: a new file waits, a folder never synced has no marks.
    bench.here("Note/sub/new.note", b"new");
    bench.here("Private/never synced.pdf", b"pdf");
    bench.world.lock().unwrap().log.clear();
    let (code, marks, _) = bench.run(&["marks", bench.dir.to_str().unwrap()]);
    assert_eq!((code, marks.as_str()), (0, "local\tNote/ours.notes\nwaiting\tNote/sub/new.note\nsynced\tNote/theirs.note\n"));
    assert!(bench.world.lock().unwrap().log.is_empty());
    let nowhere = bench.dir.join("nothing here");
    assert_eq!(bench.run(&["marks", nowhere.to_str().unwrap()]), (0, String::new(), String::new()));
}

#[test]
fn one_file_that_fails_does_not_stop_the_rest() {
    let bench = Bench::new("one-fails");
    bench.here("Note/a.note", b"a");
    bench.here("Note/not welcome.note", b"refused");
    bench.here("Note/z.note", b"z");
    bench.there("Note/down.note", b"down");
    bench.knob(|world| world.unwelcome = Some("not welcome.note"));
    let (code, lines, complaints) = bench.sync();
    assert_eq!((code, lines[0].as_str(), &lines[lines.len() - 2..]), (1, "download Note/down.note", &["upload Note/a.note".to_string(), "upload Note/z.note".to_string()][..]));
    assert!(complaints.contains("sncloud: Note/not welcome.note: /file/upload/apply: E0000 This name is not allowed"), "{complaints}");
    let status = bench.status();
    assert_eq!((status["state"].as_str(), status["failed"].as_str(), status["uploaded"].as_str(), status["error"].as_str()), ("failed", "1", "2", "1 steps failed, as said above"));
    assert_eq!((bench.cloud("Note/z.note").unwrap(), bench.read("Note/not welcome.note").unwrap()), (b"z".to_vec(), b"refused".to_vec()));

    // A cloud that takes a file and then does not show it: said, not taken for done, tried again.
    bench.knob(|world| (world.unwelcome, world.forgetful) = (None, true));
    let (code, lines, complaints) = bench.sync();
    assert_eq!((code, lines), (1, vec!["upload Note/not welcome.note".to_string()]));
    assert!(complaints.contains("Note/not welcome.note: sent, but the cloud does not list it as it was sent"), "{complaints}");
    bench.knob(|world| world.forgetful = false);
    assert_eq!(bench.synced(), ["upload Note/not welcome.note"]);
    bench.assert_in_line();
}

#[test]
fn a_session_that_ran_out_is_renewed() {
    let bench = Bench::new("session");
    bench.there("Note/a.note", b"a");
    bench.here("Note/b.note", b"b");
    bench.knob(|world| world.session_ends_at = Some(4));
    bench.synced();
    bench.assert_in_line();
    assert_eq!(bench.world.lock().unwrap().log.iter().filter(|line| line.starts_with("GET /api/csrf")).count(), 2);
}

#[test]
fn it_repeats_until_it_is_stopped() {
    let bench = Bench::new("every");
    bench.there("Note/a.note", b"a");
    let child = bench.command(&["sync", "--every", "1", bench.dir.to_str().unwrap()]).spawn().unwrap();
    wait("the first run", || bench.status().get("state").is_some_and(|state| state == "ok"));
    assert_eq!(bench.read("Note/a.note").unwrap(), b"a");
    // It waits for its next turn without asking the cloud anything.
    bench.changes();
    let asked = bench.world.lock().unwrap().posts;
    thread::sleep(Duration::from_millis(600));
    assert_eq!(bench.world.lock().unwrap().posts, asked);
    assert!(bench.run(&["status"]).1.contains("\nstate=ok\n"));
    kill(child);
}

#[test]
fn pull_still_only_fetches() {
    let bench = Bench::new("pull");
    bench.there("Note/Sub/a.note", b"a");
    bench.there("Note/b.note", b"b");
    let to = bench.home.join("pulled");
    fs::create_dir_all(&to).unwrap();
    fs::write(to.join("mine.note"), b"not in the cloud").unwrap();
    fs::write(to.join("b.note"), b"older").unwrap();
    bench.changes();
    let (code, _, complaints) = bench.run(&["pull", to.to_str().unwrap()]);
    assert_eq!((code, complaints.as_str()), (0, "2 files fetched\n"));
    assert_eq!((fs::read(to.join("Sub/a.note")).unwrap(), fs::read(to.join("b.note")).unwrap(), fs::read(to.join("mine.note")).unwrap()), (b"a".to_vec(), b"b".to_vec(), b"not in the cloud".to_vec()));
    let mut calls = bench.changes();
    calls.dedup();
    assert_eq!(calls.iter().filter(|call| !call.starts_with("GET /store/get/")).collect::<Vec<_>>(), ["POST /api/file/download/url", "POST /api/file/download/url"]);
}
