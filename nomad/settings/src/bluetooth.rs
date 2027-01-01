// SPDX-License-Identifier: Apache-2.0
//! Bluetooth: `settings bluetooth …`, which speaks to BlueZ (5.88) over D-Bus, and what the
//! pages read of its answers. The pages run these commands as programs of their own, as they run `iwctl`:
//! ending one is what makes BlueZ stop the search or the pairing it asked for.
//!
//!     list             every device that says its name: a line of STATE, ID, ICON, FILES and NAME with tabs
//!                      between, STATE being connected, paired or found, FILES being files if it takes some and - if
//!                      not; ends with 1 while Bluetooth is off
//!     search           looks for half a minute; prints such a list and a line `end` whenever it changes
//!     pair ID          `code DIGITS` when the device wants that typed, `compare DIGITS` when it shows the same
//!                      digits and waits for a line `yes` here; ends with 0 once it is paired
//!     connect ID, disconnect ID, forget ID
//!     send ID FILE…    ends with 0 once the device has taken them all
//!     receive          takes files until its input ends, and the one that is on its way then: prints `ready`,
//!                      then for each file a line `ask`, NUMBER, BYTES, WHO and NAME with tabs between, which waits
//!                      for a line `yes NUMBER` or `no NUMBER` here, and later `got`, FOLDER and NAME, or `lost` and
//!                      NAME
//!
//! An ID holds the device's address: it goes from one command to the next and is not shown. A name is
//! whatever a stranger's device says of itself, so it is made harmless before anything is done with it.
//! The keys that a pairing makes stay with BlueZ, in its folder on the cache partition (`initramfs/bluetooth`).

use std::{
    collections::HashMap,
    fs,
    io::{self, Write as _},
    os::unix::{fs::PermissionsExt as _, process::CommandExt as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use zbus::{
    blocking::{Connection, MessageIterator},
    fdo,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
    MatchRule,
};

const SEARCH: Duration = Duration::from_secs(30);
const AGENT: &str = "/nomad/agent";
/// The service of a classic and of a low-energy keyboard, mouse or pad.
const HID: [&str; 2] = ["00001124-0000-1000-8000-00805f9b34fb", "00001812-0000-1000-8000-00805f9b34fb"];
/// The service of a device that takes files, and BlueZ's program for sending and taking them.
const PUSH: &str = "00001105-0000-1000-8000-00805f9b34fb";
const OBEX: &str = "org.bluez.obex";
const OBEXD: &str = "/usr/lib/bluetooth/obexd";
const TRANSFER: &str = "org.bluez.obex.Transfer1";
/// How long a question for a file waits. BlueZ waits for 60 s, and then takes the file without an answer.
const PATIENCE: Duration = Duration::from_secs(50);
/// Where a file is until all of it has come, in the folder with the person's files.
const COMING: &str = ".received";
/// The pictures for the kinds of device; the last is for all others.
const ICONS: [&str; 8] = ["keyboard", "mouse", "game-controller", "headphones", "speaker-high", "device-mobile", "laptop", "bluetooth"];

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    /// The picture for the kind of device it is, one of `ICONS`.
    pub icon: &'static str,
    /// It takes files.
    pub files: bool,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

impl Device {
    /// Whether it is there to stay connected. A phone or a computer is not, except while an app on it acts as a
    /// keyboard.
    pub fn stays(&self) -> bool {
        !["device-mobile", "laptop"].contains(&self.icon)
    }
}

/// Reads what `list` printed, or the last whole list of what `search` has printed up to now.
pub fn devices(text: &str) -> Vec<Device> {
    let read = |line: &str| {
        let mut parts = line.splitn(5, '\t');
        let (state, id, icon, files, name) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let icon = ICONS.into_iter().find(|known| *known == icon)?;
        Some(Device { id: id.into(), icon, files: files == "files", name: name.into(), paired: state != "found", connected: state == "connected" })
    };
    let (mut whole, mut list) = (None, Vec::new());
    for line in text.lines() {
        if line == "end" { whole = Some(std::mem::take(&mut list)) } else { list.extend(read(line)) }
    }
    whole.unwrap_or(list)
}

fn print(devices: &[Device]) -> String {
    let state = |device: &Device| if device.connected { "connected" } else if device.paired { "paired" } else { "found" };
    devices.iter().map(|device| format!("{}\t{}\t{}\t{}\t{}\n", state(device), device.id, device.icon, if device.files { "files" } else { "-" }, device.name)).collect()
}

/// The code that `pair` has printed last, if the device wants one, and whether it is there to be compared.
pub fn code(text: &str) -> Option<(&str, bool)> {
    text.lines().filter_map(|line| line.strip_prefix("code ").map(|code| (code, false)).or(line.strip_prefix("compare ").map(|code| (code, true)))).next_back()
}

type Properties = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

fn yes(of: &Properties, name: &str) -> bool {
    of.get(name).is_some_and(|value| bool::try_from(value) == Ok(true))
}

/// `letter`, if it cannot do harm in what others call themselves or their files: neither a line's end nor one of
/// the marks that turn the direction of writing, which could make a name read as another.
fn harmless(letter: char) -> char {
    if letter.is_control() || matches!(letter, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { ' ' } else { letter }
}

/// A device's name on one line, no longer than a row; nothing for one that has not said it yet.
fn name(of: &Properties) -> Option<String> {
    let name = <&str>::try_from(of.get("Name")?).ok()?;
    let name: String = name.chars().map(harmless).take(48).collect();
    Some(name.trim().to_string()).filter(|name| !name.is_empty())
}

/// Whether it offers one of these services.
fn offers(of: &Properties, services: &[&str]) -> bool {
    of.get("UUIDs").and_then(|ids| ids.try_clone().ok()).and_then(|ids| Vec::<String>::try_from(ids).ok()).is_some_and(|ids| ids.iter().any(|id| services.contains(&id.as_str())))
}

/// The picture for the kind of device that BlueZ says it is.
fn icon(of: &Properties) -> &'static str {
    let class = of.get("Class").and_then(|class| u32::try_from(class).ok()).unwrap_or(0);
    match of.get("Icon").and_then(|icon| <&str>::try_from(icon).ok()).unwrap_or_default() {
        "input-keyboard" => "keyboard",
        // A keyboard with a touchpad has none of BlueZ's words, only its class.
        _ if class & 0x1f40 == 0x0540 => "keyboard",
        "input-mouse" => "mouse",
        "input-gaming" => "game-controller",
        "audio-headset" | "audio-headphones" => "headphones",
        "audio-card" => "speaker-high",
        "phone" => "device-mobile",
        "computer" => "laptop",
        // It types or points in some way, and nothing says which.
        "" if class == 0 && offers(of, &HID) => "keyboard",
        _ => "bluetooth",
    }
}

/// The devices among everything BlueZ knows: those that are paired first, then those of a kind that is known, then
/// by name. One without a name is left out: nobody could tell which it is.
fn among(objects: &Objects) -> Vec<Device> {
    let device = |(path, object): (&OwnedObjectPath, &HashMap<String, Properties>)| {
        let device = object.get("org.bluez.Device1")?;
        let id = path.as_str().rsplit('/').next()?.to_string();
        Some(Device { id, icon: icon(device), files: offers(device, &[PUSH]), name: name(device)?, paired: yes(device, "Paired"), connected: yes(device, "Paired") && yes(device, "Connected") })
    };
    let mut all: Vec<Device> = objects.iter().filter_map(device).collect();
    all.sort_by_cached_key(|device| (!device.paired, device.icon == "bluetooth", device.name.to_lowercase(), device.id.clone()));
    all
}

/// Answers for this program when BlueZ pairs the one device it asked for, and refuses everything else.
struct Agent {
    device: OwnedObjectPath,
    shown: Mutex<String>,
}

impl Agent {
    fn show(&self, device: &ObjectPath, code: String) -> fdo::Result<()> {
        self.ours(device)?;
        // BlueZ says the same code again after every digit that is typed.
        if let Ok(mut shown) = self.shown.lock() {
            if *shown != code {
                say(&format!("code {code}\n"));
                *shown = code;
            }
        }
        Ok(())
    }

    fn ours(&self, device: &ObjectPath) -> fdo::Result<()> {
        if *device == *self.device { Ok(()) } else { Err(fdo::Error::AccessDenied("not the one that was asked for".into())) }
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn display_passkey(&self, device: ObjectPath<'_>, passkey: u32, _entered: u16) -> fdo::Result<()> {
        self.show(&device, format!("{passkey:06}"))
    }

    /// An old device: the code is one BlueZ has made up for it.
    fn display_pin_code(&self, device: ObjectPath<'_>, pincode: String) -> fdo::Result<()> {
        if pincode.is_empty() || !pincode.bytes().all(|b| b.is_ascii_digit()) {
            return Err(fdo::Error::InvalidArgs("not a code to type".into()));
        }
        self.show(&device, pincode)
    }

    /// One that can type no code: it was chosen here a moment ago.
    fn request_authorization(&self, device: ObjectPath<'_>) -> fdo::Result<()> {
        self.ours(&device)
    }

    fn authorize_service(&self, device: ObjectPath<'_>, _uuid: String) -> fdo::Result<()> {
        self.ours(&device)
    }

    /// A phone or a computer shows the code too: whoever has both in front of them says whether it is the same.
    // shortcut: BlueZ is not heard while this waits, so a phone that gives up is noticed only after the answer; read
    // the answer on a thread of its own if that is felt.
    fn request_confirmation(&self, device: ObjectPath<'_>, passkey: u32) -> fdo::Result<()> {
        self.ours(&device)?;
        say(&format!("compare {passkey:06}\n"));
        if answered() { Ok(()) } else { Err(fdo::Error::AccessDenied("not the same code".into())) }
    }

    // What BlueZ asks agents that say they can also type a code (`DisplayYesNo` cannot).

    fn request_pin_code(&self, _device: ObjectPath<'_>) -> fdo::Result<String> {
        Err(fdo::Error::AccessDenied("nobody types it".into()))
    }

    fn request_passkey(&self, _device: ObjectPath<'_>) -> fdo::Result<u32> {
        Err(fdo::Error::AccessDenied("nobody types it".into()))
    }

    fn cancel(&self) {}

    fn release(&self) {}
}

/// To whoever reads this program: at once, and no harm if nobody does any more.
fn say(text: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

/// Waits for the answer to what was asked last: a line, `yes` or anything else.
fn answered() -> bool {
    let mut line = String::new();
    io::stdin().read_line(&mut line).is_ok() && line.trim_end() == "yes"
}

/// What a file that is sent here is called on this tablet: in its folder, in sight, and short enough for any disk.
fn file_name(said: &str) -> String {
    let name: String = said.rsplit(['/', '\\']).next().unwrap_or_default().chars().map(harmless).collect();
    let name = name.trim_end().trim_start_matches(|letter: char| letter == '.' || letter.is_whitespace());
    let (stem, ending) = name.rsplit_once('.').filter(|(_, ending)| ending.len() <= 8).unwrap_or((name, ""));
    let mut stem = if stem.is_empty() { "File" } else { stem }.to_string();
    while stem.len() > 150 {
        stem.pop();
    }
    if ending.is_empty() { stem } else { format!("{stem}.{ending}") }
}

/// Puts a file that has come whole among the person's: notebooks in `Note`, all else in `Document`, under a name that
/// is free there ("Plan 2.pdf"). Returns the folder's name and the file's.
fn keep(file: &Path, files: &Path, name: &str) -> io::Result<(&'static str, String)> {
    let (stem, ending) = name.rsplit_once('.').map_or((name, String::new()), |(stem, ending)| (stem, format!(".{ending}")));
    // A notebook is in the way under either of its endings: one would become the other's companion.
    let notebook = [".note", ".notes"].contains(&ending.as_str());
    let folder = if notebook { "Note" } else { "Document" };
    let inside = files.join(folder);
    fs::create_dir_all(&inside)?;
    let free = |stem: &str| !(if notebook { vec![".note", ".notes"] } else { vec![ending.as_str()] }).iter().any(|ending| fs::symlink_metadata(inside.join(format!("{stem}{ending}"))).is_ok());
    let stem = (2..).map(|number| format!("{stem} {number}")).find(|other| free(other)).filter(|_| !free(stem)).unwrap_or(stem.to_string());
    let name = format!("{stem}{ending}");
    // BlueZ's program makes files that only it may read; Android reads these, too.
    fs::set_permissions(file, fs::Permissions::from_mode(0o644))?;
    fs::rename(file, inside.join(&name))?;
    Ok((folder, name))
}

/// Keeps the tablet from going to sleep in the middle of a file, or lets it again. Ten minutes for each at most: this
/// program may be ended before it can let go.
fn awake(on: bool) {
    let _ = if on { fs::write("/sys/power/wake_lock", "files 600000000000") } else { fs::write("/sys/power/wake_unlock", "files") };
}

/// A file on its way here: BlueZ's transfer, where it is put, its size if that was said, and its name.
struct Coming {
    transfer: OwnedObjectPath,
    file: PathBuf,
    size: Option<u64>,
    name: String,
}

/// The only error that BlueZ takes for a no: after any other one the file comes.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.obex.Error")]
enum No {
    Rejected(String),
}

/// Answers when BlueZ asks whether a file may come.
struct Taker {
    /// On a connection of their own: the one that serves this agent hears nothing while it asks.
    bluez: Bluez,
    obex: Bluez,
    folder: PathBuf,
    coming: Arc<Mutex<(u32, Vec<Coming>)>>,
    /// The answers, each with the number of its question.
    answers: Mutex<mpsc::Receiver<String>>,
}

#[zbus::interface(name = "org.bluez.obex.Agent1")]
impl Taker {
    fn authorize_push(&self, transfer: ObjectPath<'_>) -> Result<String, No> {
        self.may_come(transfer).ok_or(No::Rejected("not wanted".into()))
    }

    // Nothing to do: `may_come` has looked itself whether the file can still come.
    fn cancel(&self) {}

    fn release(&self) {}
}

impl Taker {
    /// Asks, and returns what the file is called until it is whole.
    fn may_come(&self, transfer: ObjectPath<'_>) -> Option<String> {
        let about = self.obex.all(&transfer, TRANSFER).ok()?;
        let name = file_name(about.get("Name").and_then(|name| <&str>::try_from(name).ok()).unwrap_or_default());
        let size = about.get("Size").and_then(|size| u64::try_from(size).ok());
        let who = self.who(&about).unwrap_or("an unknown device".into());
        let number = {
            let mut coming = self.coming.lock().ok()?;
            coming.0 += 1;
            coming.0
        };
        say(&format!("ask\t{number}\t{}\t{who}\t{name}\n", size.unwrap_or(0)));
        let (answers, until) = (self.answers.lock().ok()?, Instant::now() + PATIENCE);
        let (yes, no) = (format!("yes {number}"), format!("no {number}"));
        // An answer to another question came too late for that one, and says nothing about this.
        let answer = loop {
            match answers.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(answer) if answer != yes && answer != no => {}
                other => break other,
            }
        };
        match answer {
            Ok(answer) if answer == no => return None,
            // The other side may have given up by now.
            Ok(_) if self.obex.all(&transfer, TRANSFER).is_ok() => {}
            _ => {
                say(&format!("lost\t{name}\n"));
                return None;
            }
        }
        // Its name only for now: the folder is the one that BlueZ's program was started for.
        let file = format!("file{number}");
        awake(true);
        self.coming.lock().ok()?.1.push(Coming { transfer: transfer.into(), file: self.folder.join(&file), size, name });
        Some(file)
    }

    /// The name of the device that sends, if BlueZ knows one.
    fn who(&self, transfer: &Properties) -> Option<String> {
        let session = self.obex.all(&<&ObjectPath>::try_from(transfer.get("Session")?).ok()?.clone(), "org.bluez.obex.Session1").ok()?;
        let address = <&str>::try_from(session.get("Destination")?).ok()?.to_string();
        let objects = self.bluez.objects().ok()?;
        objects.values().filter_map(|object| object.get("org.bluez.Device1")).find(|device| device.get("Address").and_then(|known| <&str>::try_from(known).ok()) == Some(&address)).and_then(name)
    }
}

/// Takes files for as long as there is somebody to ask.
fn receive(files: &Path) -> zbus::Result<()> {
    let (connection, other) = (Connection::system()?, Connection::system()?);
    let folder = files.join(COMING);
    let obex = obex(&connection, files)?;
    let coming = Arc::new(Mutex::new((0, Vec::new())));
    let (answer, answers) = mpsc::channel();
    let taker = Taker { bluez: Bluez(other.clone(), "org.bluez"), obex: Bluez(other, OBEX), folder: folder.clone(), coming: coming.clone(), answers: Mutex::new(answers) };
    connection.object_server().at(AGENT, taker)?;
    let ends = ends(&connection)?;
    obex.call("/org/bluez/obex", "org.bluez.obex.AgentManager1", "RegisterAgent", &(ObjectPath::try_from(AGENT)?,))?;
    // What did not come whole the last time. Only now: BlueZ takes one agent, so no other `receive` is at work there.
    fs::remove_dir_all(&folder)?;
    fs::create_dir(&folder)?;
    let on_its_way = coming.clone();
    thread::spawn(move || {
        io::stdin().lines().map_while(Result::ok).for_each(|line| _ = answer.send(line));
        // Whoever asked for files is gone. What is on its way may still come.
        drop(answer);
        while on_its_way.lock().is_ok_and(|coming| !coming.1.is_empty()) {
            thread::sleep(Duration::from_millis(200));
        }
        std::process::exit(0);
    });
    say("ready\n");
    for (transfer, complete) in ends {
        // Locked until the file is in its place: the thread above ends the program once none is on its way.
        let Ok(mut coming) = coming.lock() else { break };
        let Some(at) = coming.1.iter().position(|one: &Coming| one.transfer == transfer) else { continue };
        let one = coming.1.remove(at);
        // BlueZ also calls one complete that was broken off.
        let whole = complete && fs::metadata(&one.file).is_ok_and(|about| one.size.is_none_or(|size| size == about.len()));
        let kept = if whole { keep(&one.file, files, &one.name) } else { Err(io::Error::other("it is not whole")) };
        match kept {
            Ok((folder, name)) => say(&format!("got\t{folder}\t{name}\n")),
            Err(e) => {
                eprintln!("settings: a file was not kept: {e}");
                let _ = fs::remove_file(&one.file);
                say(&format!("lost\t{}\n", one.name));
            }
        }
        if coming.1.is_empty() {
            awake(false);
        }
    }
    Ok(())
}

/// BlueZ's program for files, started if it is not there. It stays until `bluetooth off`, and refuses every file while
/// no `receive` answers for it.
fn obex(connection: &Connection, files: &Path) -> zbus::Result<Bluez> {
    let there = || connection.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "NameHasOwner", &(OBEX,))?.body().deserialize::<bool>();
    let folder = files.join(COMING);
    fs::create_dir_all(&folder)?;
    if !there()? {
        // Of the services it knows only the one that takes files: no phone book, and no looking around in folders.
        Command::new(OBEXD).args(["--nodetach", "--system-bus", "--plugin=bluetooth,filesystem,opp", "--root"]).arg(fs::canonicalize(&folder)?).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn()?;
    }
    for _ in 0..50 {
        if there()? {
            return Ok(Bluez(connection.clone(), OBEX));
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(zbus::Error::Failure("obexd did not start".into()))
}

/// Every transfer that ends from now on, and whether BlueZ calls it complete.
fn ends(connection: &Connection) -> zbus::Result<impl Iterator<Item = (OwnedObjectPath, bool)>> {
    let rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(OBEX)?.interface("org.freedesktop.DBus.Properties")?.member("PropertiesChanged")?.path_namespace("/org/bluez/obex")?.build();
    Ok(MessageIterator::for_match_rule(rule, connection, None)?.filter_map(|message| {
        let message = message.ok()?;
        let (_, changed, _): (String, Properties, Vec<String>) = message.body().deserialize().ok()?;
        let complete = match <&str>::try_from(changed.get("Status")?).ok()? {
            "complete" => true,
            "error" => false,
            _ => return None,
        };
        Some((message.header().path()?.to_owned().into(), complete))
    }))
}

/// One of BlueZ's two programs, by its name on the bus.
struct Bluez(Connection, &'static str);

impl Bluez {
    fn call<B: serde::Serialize + zbus::zvariant::DynamicType>(&self, path: &str, interface: &str, method: &str, body: &B) -> zbus::Result<zbus::Message> {
        self.0.call_method(Some(self.1), path, Some(interface), method, body)
    }

    /// Everything an object says of itself.
    fn all(&self, path: &str, interface: &str) -> zbus::Result<Properties> {
        self.call(path, "org.freedesktop.DBus.Properties", "GetAll", &(interface,))?.body().deserialize()
    }

    fn objects(&self) -> zbus::Result<Objects> {
        self.call("/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", &())?.body().deserialize()
    }

    /// The tablet's radio, once it is on.
    fn radio(&self) -> zbus::Result<OwnedObjectPath> {
        let on = |object: &HashMap<String, Properties>| object.get("org.bluez.Adapter1").is_some_and(|radio| yes(radio, "Powered"));
        self.objects()?.into_iter().filter(|(_, object)| on(object)).map(|(path, _)| path).min_by_key(|path| path.to_string()).ok_or(zbus::Error::Failure("Bluetooth is off".into()))
    }

    fn device(&self, device: &str, method: &str) -> zbus::Result<()> {
        self.call(device, "org.bluez.Device1", method, &()).map(drop)
    }

    fn set(&self, device: &str, property: &str, to: bool) -> zbus::Result<()> {
        self.call(device, "org.freedesktop.DBus.Properties", "Set", &("org.bluez.Device1", property, Value::from(to))).map(drop)
    }

    fn connected(&self, device: &str) -> bool {
        let get = self.call(device, "org.freedesktop.DBus.Properties", "Get", &("org.bluez.Device1", "Connected"));
        get.and_then(|answer| answer.body().deserialize::<OwnedValue>()).is_ok_and(|value| bool::try_from(value) == Ok(true))
    }

    fn search(&self, radio: &str) -> zbus::Result<()> {
        self.call(radio, "org.bluez.Adapter1", "StartDiscovery", &())?;
        // The search ends with this program.
        let (until, mut said) = (Instant::now() + SEARCH, None);
        while Instant::now() < until {
            let found = among(&self.objects()?);
            if said.as_ref() != Some(&found) {
                say(&format!("{}end\n", print(&found)));
                said = Some(found);
            }
            thread::sleep(Duration::from_secs(1));
        }
        Ok(())
    }

    fn send(&self, device: &str, files: &Path, sent: &[&str]) -> zbus::Result<()> {
        let about = self.all(device, "org.bluez.Device1")?;
        let address = about.get("Address").and_then(|address| <&str>::try_from(address).ok()).unwrap_or_default();
        let (obex, mut ends) = (obex(&self.0, files)?, ends(&self.0)?);
        // It ends with this program.
        let session: OwnedObjectPath = obex.call("/org/bluez/obex", "org.bluez.obex.Client1", "CreateSession", &(address, HashMap::from([("Target", Value::from("opp"))])))?.body().deserialize()?;
        for file in sent {
            let (transfer, _): (OwnedObjectPath, Properties) = obex.call(&session, "org.bluez.obex.ObjectPush1", "SendFile", &(file,))?.body().deserialize()?;
            awake(true);
            let taken = ends.find(|(ended, _)| *ended == transfer).is_some_and(|(_, complete)| complete);
            awake(false);
            if !taken {
                return Err(zbus::Error::Failure("the device did not take the file".into()));
            }
        }
        Ok(())
    }

    fn stays(&self, device: &str) -> zbus::Result<bool> {
        Ok(among(&self.objects()?).iter().find(|known| device.ends_with(&known.id)).is_none_or(Device::stays))
    }

    fn pair(&self, device: &str) -> zbus::Result<()> {
        let agent = Agent { device: ObjectPath::try_from(device)?.into(), shown: Mutex::default() };
        self.0.object_server().at(AGENT, agent)?;
        self.call("/org/bluez", "org.bluez.AgentManager1", "RegisterAgent", &(ObjectPath::try_from(AGENT)?, "DisplayYesNo"))?;
        let failed = |done: &zbus::Result<()>, with: &str| matches!(done, Err(zbus::Error::MethodError(name, ..)) if name.as_str().strip_prefix("org.bluez.Error.") == Some(with));
        let mut paired = self.device(device, "Pair");
        if failed(&paired, "InProgress") {
            // One that was given up a moment ago has not ended by itself yet.
            let _ = self.device(device, "CancelPairing");
            thread::sleep(Duration::from_secs(1));
            paired = self.device(device, "Pair");
        }
        if !failed(&paired, "AlreadyExists") {
            paired?;
        }
        // From here on it may come back by itself, but it does not wake the tablet: a bag presses keys, too.
        self.set(device, "Trusted", true)?;
        let _ = self.set(device, "WakeAllowed", false);   // not every one has it
        if !self.stays(device)? {
            return Ok(());
        }
        // Many connect by themselves now, and then this is refused. Paired it is in any case.
        if let Err(e) = self.device(device, "Connect") {
            thread::sleep(Duration::from_secs(2));
            if !self.connected(device) {
                eprintln!("settings: paired, not connected yet: {e}");
            }
        }
        Ok(())
    }
}

fn run(args: &[&str], files: &Path) -> zbus::Result<()> {
    let bluez = Bluez(Connection::system()?, "org.bluez");
    let radio = bluez.radio()?;
    // Only a name as BlueZ gives them: no path of somebody else's making.
    let device = |id: &str| if id.starts_with("dev_") && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { Ok(format!("{}/{id}", radio.as_str())) } else { Err(zbus::Error::Failure("no such device".into())) };
    match args {
        ["list"] => say(&print(&among(&bluez.objects()?))),
        ["search"] => bluez.search(radio.as_str())?,
        ["pair", id] => bluez.pair(&device(id)?)?,
        // One that is not trusted does not come back by itself: left by hand, it stays away until it is asked for
        // (or the tablet starts anew).
        ["connect", id] => {
            let _ = bluez.set(&device(id)?, "Trusted", true);
            // A phone offers keys only while an app there does so, mostly not yet when it was paired, and BlueZ refuses
            // keys it does not know of. Asked for them by name it looks again, and remembers them from then on.
            if !bluez.stays(&device(id)?)? {
                return bluez.call(&device(id)?, "org.bluez.Device1", "ConnectProfile", &(HID[0],)).map(drop);
            }
            match bluez.device(&device(id)?, "Connect") {
                Err(_) if bluez.connected(&device(id)?) => {}
                other => other?,
            }
        }
        ["disconnect", id] => {
            // A phone comes back only when its person wants it to, and one that is not trusted could send no files.
            bluez.set(&device(id)?, "Trusted", !bluez.stays(&device(id)?)?)?;
            bluez.device(&device(id)?, "Disconnect")?;
        }
        ["forget", id] => _ = bluez.call(radio.as_str(), "org.bluez.Adapter1", "RemoveDevice", &(ObjectPath::try_from(device(id)?)?,))?,
        ["send", id, ref sent @ ..] if !sent.is_empty() => bluez.send(&device(id)?, files, sent)?,
        ["receive"] => receive(files)?,
        _ => return Err(zbus::Error::Failure("usage: settings bluetooth on | off | list | search | pair ID | connect ID | disconnect ID | forget ID | send ID FILE... | receive".into())),
    }
    Ok(())
}

/// `settings bluetooth …`: does it and returns the number to end with. What went wrong goes to the errors. `files` is
/// the folder with the person's files.
pub fn command(args: &[&str], files: &Path) -> i32 {
    run(args, files).map_or_else(|e| { eprintln!("settings: bluetooth: {e}"); 1 }, |()| 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(properties: &[(&str, Value)]) -> HashMap<String, Properties> {
        let properties = properties.iter().map(|(name, value)| (name.to_string(), OwnedValue::try_from(value).unwrap())).collect();
        HashMap::from([("org.bluez.Device1".to_string(), properties)])
    }

    #[test]
    fn devices_are_told_apart() {
        let at = |id: &str| OwnedObjectPath::try_from(format!("/org/bluez/hci0/{id}")).unwrap();
        let uuids = |id: &str| Value::from(vec![id.to_string()]);
        let objects = Objects::from([
            (at("dev_01"), device(&[("Name", "Zeta".into()), ("Icon", "input-keyboard".into()), ("Paired", true.into()), ("Connected", true.into())])),
            // A keyboard with a touchpad: BlueZ has no icon for its class.
            (at("dev_02"), device(&[("Name", "K400".into()), ("Class", 0x0025c0u32.into())])),
            (at("dev_03"), device(&[("Name", "A low-energy one".into()), ("UUIDs", uuids(HID[1]))])),
            // Not paired, so nothing is typed on it yet, whatever it says.
            (at("dev_04"), device(&[("Name", "alpha\n\tcode 000000\u{202e}".into()), ("Icon", "input-keyboard".into()), ("Connected", true.into())])),
            (at("dev_05"), device(&[("Name", "Mouse".into()), ("Icon", "input-mouse".into()), ("Class", 0x002580u32.into()), ("UUIDs", uuids(HID[0]))])),
            (at("dev_06"), device(&[("Name", "Telephone".into()), ("Icon", "phone".into()), ("Class", 0x5a020cu32.into()), ("Paired", true.into())])),
            // No name of their own.
            (at("dev_07"), device(&[("Alias", "11-22-33-44-55-66".into()), ("Icon", "input-keyboard".into())])),
            (at("dev_08"), device(&[("Name", " \n ".into()), ("Icon", "input-keyboard".into())])),
            (at("dev_09"), device(&[("Name", "Earphones".into()), ("Icon", "audio-headset".into())])),
            // Of no kind that is known here: after all that are.
            (at("dev_10"), device(&[("Name", "A lamp".into())])),
        ]);
        let found = among(&objects);
        let names: Vec<_> = found.iter().map(|device| (device.id.as_str(), device.icon, device.name.as_str(), device.paired, device.connected)).collect();
        assert_eq!(names, [
            ("dev_06", "device-mobile", "Telephone", true, false),
            ("dev_01", "keyboard", "Zeta", true, true),
            ("dev_03", "keyboard", "A low-energy one", false, false),
            ("dev_04", "keyboard", "alpha  code 000000", false, false),
            ("dev_09", "headphones", "Earphones", false, false),
            ("dev_02", "keyboard", "K400", false, false),
            ("dev_05", "mouse", "Mouse", false, false),
            ("dev_10", "bluetooth", "A lamp", false, false),
        ]);
        assert!(found.iter().all(|device| device.stays() != (device.name == "Telephone") && ICONS.contains(&device.icon)));
        // What is printed is read back as it was, alone and as the last of a search's lists.
        assert_eq!(devices(&print(&found)), found);
        assert_eq!(devices(&format!("{}end\n{}end\nconnected\tdev", print(&found[1..]), print(&found))), found);
        // All of them gone again, and names that end as a list does.
        assert_eq!((devices(""), devices("end\n"), devices(&format!("{}end\nend\n", print(&found)))), (vec![], vec![], vec![]));
        let odd = [Device { id: "dev_1".into(), icon: "mouse", files: false, name: "The end".into(), paired: false, connected: false }];
        assert_eq!((devices(&print(&odd)), devices(&format!("{}end\n", print(&odd)))), (odd.to_vec(), odd.to_vec()));
    }

    #[test]
    fn a_file_gets_a_harmless_name_that_is_free() {
        for (said, name) in [
            ("Plan.pdf", "Plan.pdf"), ("../../etc/passwd", "passwd"), ("C:\\Books\\One.epub", "One.epub"), (".profile", "profile"), ("...", "File"), ("", "File"), ("..", "File"),
            ("a\nb\tc\u{202e}fdp.exe", "a b c fdp.exe"), (".received/../x", "x"), (".. \u{202e}fdp.exe ", "fdp.exe"),
        ] {
            assert_eq!(file_name(said), name, "{said:?}");
        }
        let long = file_name(&format!("{}.pdf", "é".repeat(300)));
        assert!(long.len() <= 160 && long.ends_with("é.pdf"), "{long}");

        let files = std::env::temp_dir().join(format!("settings-keep-{}", std::process::id()));
        fs::create_dir_all(files.join("Note")).unwrap();
        // A notebook of ours is beside Supernote's under the same name: another one with either ending is neither's.
        fs::write(files.join("Note/Ideas.notes"), "ours").unwrap();
        let put = |name: &str| {
            fs::write(files.join("new"), name).unwrap();
            keep(&files.join("new"), &files, name).unwrap()
        };
        assert_eq!([put("Plan.pdf"), put("Plan.pdf"), put("Plan.pdf"), put("Plan"), put("Ideas.note")], [("Document", "Plan.pdf".into()), ("Document", "Plan 2.pdf".into()), ("Document", "Plan 3.pdf".into()), ("Document", "Plan".into()), ("Note", "Ideas 2.note".to_string())]);
        assert_eq!((fs::read_to_string(files.join("Note/Ideas.notes")).unwrap().as_str(), fs::metadata(files.join("Document/Plan.pdf")).unwrap().permissions().mode() & 0o777), ("ours", 0o644));
        fs::remove_dir_all(files).unwrap();
    }

    #[test]
    fn a_code_is_read_and_a_name_cannot_pass_for_one() {
        assert_eq!((code("code 012345\n"), code("code 1\ncode 2\n"), code("compare 012345\n")), (Some(("012345", false)), Some(("2", false)), Some(("012345", true))));
        assert_eq!((code("found\tdev_04\tkeyboard\tcode 000000\n"), code("")), (None, None));
    }
}
