// SPDX-License-Identifier: Apache-2.0
//! Bluetooth keyboards: `settings bluetooth …`, which speaks to BlueZ (5.88) over D-Bus, and what the
//! pages read of its answers. The pages run these commands as programs of their own, as they run `iwctl`:
//! ending one is what makes BlueZ stop the search or the pairing it asked for.
//!
//!     list             every keyboard: a line of STATE, ID and NAME with tabs between, STATE being
//!                      connected, paired or found; ends with 1 while Bluetooth is off
//!     search           looks for half a minute; prints such a list and a line `end` whenever it changes
//!     pair ID          `code DIGITS` when the keyboard wants that typed; ends with 0 once it is paired
//!     connect ID, disconnect ID, forget ID
//!
//! An ID holds the keyboard's address: it goes from one command to the next and is not shown. A name is
//! whatever a stranger's device says of itself, so it is made harmless before anything is done with it.
//! The keys that a pairing makes stay with BlueZ, in its folder on the cache partition (`initramfs/bluetooth`).

use std::{
    collections::HashMap,
    io::{self, Write as _},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use zbus::{
    blocking::Connection,
    fdo,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

const SEARCH: Duration = Duration::from_secs(30);
const AGENT: &str = "/nomad/agent";
/// The service of a classic and of a low-energy keyboard, mouse or pad.
const HID: [&str; 2] = ["00001124-0000-1000-8000-00805f9b34fb", "00001812-0000-1000-8000-00805f9b34fb"];

#[derive(Clone, Debug, PartialEq)]
pub struct Keyboard {
    pub id: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

/// Reads what `list` printed, or the last whole list of what `search` has printed up to now.
pub fn keyboards(text: &str) -> Vec<Keyboard> {
    let read = |line: &str| {
        let mut parts = line.splitn(3, '\t');
        let (state, id, name) = (parts.next()?, parts.next()?, parts.next()?);
        Some(Keyboard { id: id.into(), name: name.into(), paired: state != "found", connected: state == "connected" })
    };
    let (mut whole, mut list) = (None, Vec::new());
    for line in text.lines() {
        if line == "end" { whole = Some(std::mem::take(&mut list)) } else { list.extend(read(line)) }
    }
    whole.unwrap_or(list)
}

fn print(keyboards: &[Keyboard]) -> String {
    let state = |keyboard: &Keyboard| if keyboard.connected { "connected" } else if keyboard.paired { "paired" } else { "found" };
    keyboards.iter().map(|keyboard| format!("{}\t{}\t{}\n", state(keyboard), keyboard.id, keyboard.name)).collect()
}

/// The code that `pair` has printed last, if the keyboard wants one.
pub fn code(text: &str) -> Option<&str> {
    text.lines().filter_map(|line| line.strip_prefix("code ")).next_back()
}

type Properties = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

fn yes(of: &Properties, name: &str) -> bool {
    of.get(name).is_some_and(|value| bool::try_from(value) == Ok(true))
}

/// A device's name on one line, no longer than a row; nothing for one that has not said it yet.
fn name(of: &Properties) -> Option<String> {
    let name = <&str>::try_from(of.get("Name")?).ok()?;
    // Also none of the marks that turn the direction of writing, which could make a name read as another.
    let plain = |letter: char| if letter.is_control() || matches!(letter, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { ' ' } else { letter };
    let name: String = name.chars().map(plain).take(48).collect();
    Some(name.trim().to_string()).filter(|name| !name.is_empty())
}

/// Whether it is a keyboard: BlueZ says so, or its class does (one with a touchpad has none of BlueZ's words);
/// or it types or points in some way and nothing says which.
fn types(of: &Properties) -> bool {
    let class = of.get("Class").and_then(|class| u32::try_from(class).ok()).unwrap_or(0);
    let icon = of.get("Icon").and_then(|icon| <&str>::try_from(icon).ok());
    let hid = || of.get("UUIDs").and_then(|ids| ids.try_clone().ok()).and_then(|ids| Vec::<String>::try_from(ids).ok()).is_some_and(|ids| ids.iter().any(|id| HID.contains(&id.as_str())));
    icon == Some("input-keyboard") || class & 0x1f40 == 0x0540 || (icon.is_none() && class == 0 && hid())
}

/// The keyboards among everything BlueZ knows: those that are paired first, then by name.
fn among(objects: &Objects) -> Vec<Keyboard> {
    let keyboard = |(path, object): (&OwnedObjectPath, &HashMap<String, Properties>)| {
        let device = object.get("org.bluez.Device1")?;
        let id = path.as_str().rsplit('/').next()?.to_string();
        Some(Keyboard { id, name: name(device).filter(|_| types(device))?, paired: yes(device, "Paired"), connected: yes(device, "Paired") && yes(device, "Connected") })
    };
    let mut all: Vec<Keyboard> = objects.iter().filter_map(keyboard).collect();
    all.sort_by_cached_key(|keyboard| (!keyboard.paired, keyboard.name.to_lowercase(), keyboard.id.clone()));
    all
}

/// Answers for this program when BlueZ pairs the one keyboard it asked for, and refuses everything else.
struct Agent {
    keyboard: OwnedObjectPath,
    shown: Mutex<String>,
}

impl Agent {
    fn show(&self, keyboard: &ObjectPath, code: String) -> fdo::Result<()> {
        self.ours(keyboard)?;
        // BlueZ says the same code again after every digit that is typed.
        if let Ok(mut shown) = self.shown.lock() {
            if *shown != code {
                say(&format!("code {code}\n"));
                *shown = code;
            }
        }
        Ok(())
    }

    fn ours(&self, keyboard: &ObjectPath) -> fdo::Result<()> {
        if *keyboard == *self.keyboard { Ok(()) } else { Err(fdo::Error::AccessDenied("not the one that was asked for".into())) }
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    fn display_passkey(&self, device: ObjectPath<'_>, passkey: u32, _entered: u16) -> fdo::Result<()> {
        self.show(&device, format!("{passkey:06}"))
    }

    /// An old keyboard: the code is one BlueZ has made up for it.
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

    // What BlueZ asks agents that say they can do more than show a code (`DisplayOnly`): nobody is here to answer.
    fn request_confirmation(&self, _device: ObjectPath<'_>, _passkey: u32) -> fdo::Result<()> {
        Err(fdo::Error::AccessDenied("nobody compared it".into()))
    }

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

struct Bluez(Connection);

impl Bluez {
    fn call<B: serde::Serialize + zbus::zvariant::DynamicType>(&self, path: &str, interface: &str, method: &str, body: &B) -> zbus::Result<zbus::Message> {
        self.0.call_method(Some("org.bluez"), path, Some(interface), method, body)
    }

    fn objects(&self) -> zbus::Result<Objects> {
        self.call("/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", &())?.body().deserialize()
    }

    /// The tablet's radio, once it is on.
    fn radio(&self) -> zbus::Result<OwnedObjectPath> {
        let on = |object: &HashMap<String, Properties>| object.get("org.bluez.Adapter1").is_some_and(|radio| yes(radio, "Powered"));
        self.objects()?.into_iter().filter(|(_, object)| on(object)).map(|(path, _)| path).min_by_key(|path| path.to_string()).ok_or(zbus::Error::Failure("Bluetooth is off".into()))
    }

    fn device(&self, keyboard: &str, method: &str) -> zbus::Result<()> {
        self.call(keyboard, "org.bluez.Device1", method, &()).map(drop)
    }

    fn set(&self, keyboard: &str, property: &str, to: bool) -> zbus::Result<()> {
        self.call(keyboard, "org.freedesktop.DBus.Properties", "Set", &("org.bluez.Device1", property, Value::from(to))).map(drop)
    }

    fn connected(&self, keyboard: &str) -> bool {
        let get = self.call(keyboard, "org.freedesktop.DBus.Properties", "Get", &("org.bluez.Device1", "Connected"));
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

    fn pair(&self, keyboard: &str) -> zbus::Result<()> {
        let agent = Agent { keyboard: ObjectPath::try_from(keyboard)?.into(), shown: Mutex::default() };
        self.0.object_server().at(AGENT, agent)?;
        self.call("/org/bluez", "org.bluez.AgentManager1", "RegisterAgent", &(ObjectPath::try_from(AGENT)?, "DisplayOnly"))?;
        let failed = |done: &zbus::Result<()>, with: &str| matches!(done, Err(zbus::Error::MethodError(name, ..)) if name.as_str().strip_prefix("org.bluez.Error.") == Some(with));
        let mut paired = self.device(keyboard, "Pair");
        if failed(&paired, "InProgress") {
            // One that was given up a moment ago has not ended by itself yet.
            let _ = self.device(keyboard, "CancelPairing");
            thread::sleep(Duration::from_secs(1));
            paired = self.device(keyboard, "Pair");
        }
        if !failed(&paired, "AlreadyExists") {
            paired?;
        }
        // From here on it may come back by itself, but it does not wake the tablet: a bag presses keys, too.
        self.set(keyboard, "Trusted", true)?;
        let _ = self.set(keyboard, "WakeAllowed", false);   // not every one has it
        // Many connect by themselves now, and then this is refused. Paired it is in any case.
        if let Err(e) = self.device(keyboard, "Connect") {
            thread::sleep(Duration::from_secs(2));
            if !self.connected(keyboard) {
                eprintln!("settings: paired, not connected yet: {e}");
            }
        }
        Ok(())
    }
}

fn run(args: &[&str]) -> zbus::Result<()> {
    let bluez = Bluez(Connection::system()?);
    let radio = bluez.radio()?;
    // Only a name as BlueZ gives them: no path of somebody else's making.
    let keyboard = |id: &str| if id.starts_with("dev_") && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { Ok(format!("{}/{id}", radio.as_str())) } else { Err(zbus::Error::Failure("no such keyboard".into())) };
    match args {
        ["list"] => say(&print(&among(&bluez.objects()?))),
        ["search"] => bluez.search(radio.as_str())?,
        ["pair", id] => bluez.pair(&keyboard(id)?)?,
        // One that is not trusted does not come back by itself: left by hand, it stays away until it is asked for
        // (or the tablet starts anew).
        ["connect", id] => {
            let _ = bluez.set(&keyboard(id)?, "Trusted", true);
            match bluez.device(&keyboard(id)?, "Connect") {
                Err(_) if bluez.connected(&keyboard(id)?) => {}
                other => other?,
            }
        }
        ["disconnect", id] => {
            bluez.set(&keyboard(id)?, "Trusted", false)?;
            bluez.device(&keyboard(id)?, "Disconnect")?;
        }
        ["forget", id] => _ = bluez.call(radio.as_str(), "org.bluez.Adapter1", "RemoveDevice", &(ObjectPath::try_from(keyboard(id)?)?,))?,
        _ => return Err(zbus::Error::Failure("usage: settings bluetooth on | off | list | search | pair ID | connect ID | disconnect ID | forget ID".into())),
    }
    Ok(())
}

/// `settings bluetooth …`: does it and returns the number to end with. What went wrong goes to the errors.
pub fn command(args: &[&str]) -> i32 {
    run(args).map_or_else(|e| { eprintln!("settings: bluetooth: {e}"); 1 }, |()| 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(properties: &[(&str, Value)]) -> HashMap<String, Properties> {
        let properties = properties.iter().map(|(name, value)| (name.to_string(), OwnedValue::try_from(value).unwrap())).collect();
        HashMap::from([("org.bluez.Device1".to_string(), properties)])
    }

    #[test]
    fn keyboards_are_told_from_other_things() {
        let at = |id: &str| OwnedObjectPath::try_from(format!("/org/bluez/hci0/{id}")).unwrap();
        let uuids = |id: &str| Value::from(vec![id.to_string()]);
        let objects = Objects::from([
            (at("dev_01"), device(&[("Name", "Zeta".into()), ("Icon", "input-keyboard".into()), ("Paired", true.into()), ("Connected", true.into())])),
            // A keyboard with a touchpad: BlueZ has no icon for its class.
            (at("dev_02"), device(&[("Name", "K400".into()), ("Class", 0x0025c0u32.into())])),
            (at("dev_03"), device(&[("Name", "A low-energy one".into()), ("UUIDs", uuids(HID[1]))])),
            // Not paired, so nothing is typed on it yet, whatever it says.
            (at("dev_04"), device(&[("Name", "alpha\n\tcode 000000\u{202e}".into()), ("Icon", "input-keyboard".into()), ("Connected", true.into())])),
            (at("dev_05"), device(&[("Name", "A mouse".into()), ("Icon", "input-mouse".into()), ("Class", 0x002580u32.into()), ("UUIDs", uuids(HID[0]))])),
            (at("dev_06"), device(&[("Name", "A telephone".into()), ("Icon", "phone".into()), ("Class", 0x5a020cu32.into())])),
            (at("dev_07"), device(&[("Alias", "11-22-33-44-55-66".into()), ("Icon", "input-keyboard".into())])),
            (at("dev_08"), device(&[("Name", " \n ".into()), ("Icon", "input-keyboard".into())])),
            (at("dev_09"), device(&[("Name", "Earphones".into()), ("UUIDs", uuids("0000110b-0000-1000-8000-00805f9b34fb"))])),
        ]);
        let found = among(&objects);
        let names: Vec<_> = found.iter().map(|keyboard| (keyboard.id.as_str(), keyboard.name.as_str(), keyboard.paired, keyboard.connected)).collect();
        assert_eq!(names, [("dev_01", "Zeta", true, true), ("dev_03", "A low-energy one", false, false), ("dev_04", "alpha  code 000000", false, false), ("dev_02", "K400", false, false)]);
        // What is printed is read back as it was, alone and as the last of a search's lists.
        assert_eq!(keyboards(&print(&found)), found);
        assert_eq!(keyboards(&format!("{}end\n{}end\nconnected\tdev", print(&found[1..]), print(&found))), found);
        // All of them gone again, and names that end as a list does.
        assert_eq!((keyboards(""), keyboards("end\n"), keyboards(&format!("{}end\nend\n", print(&found)))), (vec![], vec![], vec![]));
        let odd = [Keyboard { id: "dev_1".into(), name: "The end".into(), paired: false, connected: false }];
        assert_eq!((keyboards(&print(&odd)), keyboards(&format!("{}end\n", print(&odd)))), (odd.to_vec(), odd.to_vec()));
    }

    #[test]
    fn a_code_is_read_and_a_name_cannot_pass_for_one() {
        assert_eq!((code("code 012345\n"), code("code 1\ncode 2\n"), code("found\tdev_04\tcode 000000\n"), code("")), (Some("012345"), Some("2"), None, None));
    }
}
