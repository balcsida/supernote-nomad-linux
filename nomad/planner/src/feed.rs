// SPDX-License-Identifier: Apache-2.0
//! Calendars that are fetched from an `https` address and only read. Who knows such an address
//! can read the calendar, so it is kept like a password: it goes to the computer it names and
//! nowhere else, no message has it, and only that computer's name is shown.

use crate::{cal, store::{self, Store}};
use std::{fs, path::Path, sync::Arc, time::{Duration, SystemTime}};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// The address in the form that is kept, or what is wrong with it. `webcal:` is what calendar
/// programs write for one that is to be subscribed to.
pub fn address(typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    let rest = match typed.split_once("://") {
        Some((kind, rest)) if ["https", "webcal", "webcals"].iter().any(|known| kind.eq_ignore_ascii_case(known)) => rest,
        Some(_) => return Err("Only an address that begins with https can be used.".into()),
        None => typed,
    };
    let address = format!("https://{rest}");
    if !host(&address).contains('.') || typed.contains(char::is_whitespace) {
        return Err("This is not the address of a calendar.".into());
    }
    Ok(address)
}

/// The name of the computer in an address: no name or password before it, no port after it.
pub fn host(address: &str) -> &str {
    let rest = address.trim().split_once("://").map_or("", |(_, rest)| rest);
    let place = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let place = place.rsplit('@').next().unwrap_or_default();
    place.split(':').next().unwrap_or_default()
}

/// Fetches what is at `address`. `Err` is what to say; the log gets the kind of the trouble
/// and never the address, which the words of `ureq`'s own errors may have in them.
fn get(address: &str, only_https: bool) -> Result<Vec<u8>, String> {
    let trust = TlsConfig::builder().provider(TlsProvider::Rustls).root_certs(RootCerts::WebPki);
    // As in sncloud: ring is the cryptography that the build can make for the tablet.
    #[allow(deprecated)]
    let trust = trust.unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider())).build();
    let wait = Some(Duration::from_secs(30));
    let config = ureq::Agent::config_builder().tls_config(trust).https_only(only_https).max_redirects(5).timeout_resolve(wait).timeout_connect(wait).timeout_per_read(wait).timeout_per_write(wait);
    let agent: ureq::Agent = config.build().into();
    let fetched = agent.get(address).header("Accept", "text/calendar, */*;q=0.1").call().and_then(|mut answer| answer.body_mut().with_config().limit(store::MOST).read_to_vec());
    fetched.map_err(|problem| {
        use ureq::Error::*;
        let (kind, say) = match problem {
            StatusCode(code @ (401 | 403 | 404 | 410)) => (format!("answer {code}"), "The calendar is not at this address, or no longer open to it."),
            StatusCode(code) => (format!("answer {code}"), "The calendar's computer could not answer. Try again later."),
            HostNotFound => ("no such computer".into(), "No connection. Turn on Wi-Fi and try again."),
            Io(problem) => (format!("connection: {:?}", problem.kind()), "No connection. Turn on Wi-Fi and try again."),
            Timeout(_) => ("no answer in time".into(), "No connection. Turn on Wi-Fi and try again."),
            BodyExceedsLimit(_) => ("too large".into(), "This calendar is too large."),
            Rustls(_) | Tls(_) => ("not safe".into(), "No safe connection to this address. Check the date and time of the tablet."),
            _ => ("another trouble".into(), "The calendar could not be fetched. Check its address."),
        };
        eprintln!("planner: a calendar was not fetched: {kind}");
        say.to_string()
    })
}

/// Fetches the subscription in `folder`. What was fetched before stays if that fails, or if
/// what came is no calendar.
pub fn update(folder: &Path, only_https: bool) -> Result<(), String> {
    let address = fs::read_to_string(folder.join("address")).map_err(|problem| store::full(problem))?;
    let file = get(address.trim(), only_https)?;
    let calendars = cal::read(&file);
    let Some(top) = calendars.first().map(|calendar| &calendar.components[0]) else { return Err("What is at this address is not a calendar.".into()) };
    // Its own name, until the person gives it another.
    use calcard::icalendar::ICalendarProperty as Prop;
    let name = cal::text(top, &Prop::Name).or_else(|| cal::text(top, &Prop::Other("X-WR-CALNAME".into())));
    if let (Some(name), false) = (name, folder.join("displayname").exists()) {
        store::write(&folder.join("displayname"), name.trim().as_bytes(), 0o600).map_err(store::full)?;
    }
    let kept = folder.join("calendar.ics");
    // The same again: only its date is new, which spares the storage.
    if store::bytes(&kept).is_ok_and(|old| old == file) {
        return fs::File::options().append(true).open(&kept).and_then(|kept| kept.set_modified(SystemTime::now())).map_err(store::full);
    }
    store::write(&kept, &file, 0o600).map_err(store::full)
}

/// The subscriptions that were not fetched for `age`.
pub fn due(store: &Store, age: Duration) -> Vec<String> {
    let old = |fetched: Option<SystemTime>| fetched.is_none_or(|at| at.elapsed().is_ok_and(|since| since >= age));
    store.feeds.iter().filter(|feed| old(feed.fetched)).map(|feed| feed.id.clone()).collect()
}
