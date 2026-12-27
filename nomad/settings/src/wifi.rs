// SPDX-License-Identifier: Apache-2.0
//! Reading what `iwctl` (iwd 3.12) prints. It prints tables for people: a title, a line of
//! dashes, the column names, dashes again, then rows in columns of fixed width, two spaces
//! apart, behind a margin of two (iwd's client/display.c, `display_table_row`).
// shortcut: a name that ends in spaces loses them, and such a network cannot be joined from
// here; talk to iwd over D-Bus instead of through iwctl when that matters.

use crate::system::plain;

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub name: String,
    /// "psk" (a password), "open", "8021x" (a login from a company), "wep".
    pub security: String,
    /// How loud it is here, in dBm: -50 is near, -80 far.
    pub dbm: Option<i32>,
    pub connected: bool,
}

impl Network {
    /// The signal in a word, with the steps iwd uses for its four stars.
    pub fn signal(&self) -> &'static str {
        match self.dbm {
            Some(dbm) if dbm >= -60 => "Strong",
            Some(dbm) if dbm >= -67 => "Good",
            Some(dbm) if dbm >= -75 => "Fair",
            Some(_) => "Weak",
            None => "",
        }
    }

    /// The icon for that signal: three arcs, two, or one.
    pub fn icon(&self) -> &'static str {
        match self.dbm {
            Some(dbm) if dbm >= -60 => "wifi-high",
            Some(dbm) if dbm >= -75 => "wifi-medium",
            Some(_) => "wifi-low",
            None => "wifi-medium",
        }
    }
}

/// The rows of a table, each as its letters.
fn rows(table: &str) -> Vec<Vec<char>> {
    let text = plain(table);
    let dashes = |line: &&str| line.starts_with("----");
    text.lines().skip_while(|line| !dashes(line)).skip(1).skip_while(|line| !dashes(line)).skip(1).map(|line| line.chars().collect()).collect()
}

/// The letters of a row from column `from` to `to`, without the padding behind them.
fn column(row: &[char], from: usize, to: usize) -> String {
    row.get(from..to.min(row.len())).unwrap_or_default().iter().collect::<String>().trim_end().to_string()
}

/// `iwctl station wlan0 get-networks rssi-dbms`: a mark for the network in use (2 wide), the
/// name (32), the security (18) and the signal in hundredths of a dBm.
pub fn networks(table: &str) -> Vec<Network> {
    let network = |row: Vec<char>| {
        let (name, rest) = (column(&row, 6, 38), column(&row, 38, usize::MAX));
        let mut words = rest.split_whitespace();
        let security = words.next()?.to_string();
        let dbm = words.last().and_then(|word| word.parse::<i32>().ok()).map(|hundredths| hundredths / 100);
        (!name.is_empty()).then_some(Network { name, security, dbm, connected: row[2] == '>' })
    };
    rows(table).into_iter().filter(|row| row.len() > 40).filter_map(network).collect()
}

/// `iwctl known-networks list`: the names (32 wide) of the networks iwd keeps the key of.
pub fn known(table: &str) -> Vec<String> {
    rows(table).iter().filter(|row| row.len() > 34).map(|row| column(row, 2, 34)).filter(|name| !name.is_empty()).collect()
}

/// `iwctl station wlan0 show` and its like: the value (from column 34) of the row whose
/// property (20 wide, from column 12) is `name`.
pub fn property(table: &str, name: &str) -> Option<String> {
    rows(table).iter().find(|row| column(row, 12, 32).trim() == name).map(|row| column(row, 34, usize::MAX).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Built the way iwd 3.12 builds them: see the formats in client/station.c and
    // client/known-networks.c. Grey letters are wrapped in "ESC[1;90m" and "ESC[0m".
    const AIR: &str = concat!(
        "\u{1b}[1;90m                               Available networks                             \u{1b}[0m\n",
        "\u{1b}[1;90m--------------------------------------------------------------------------------\u{1b}[0m\n",
        "\u{1b}[1;90m      Network name                      Security            Signal\u{1b}[0m\n",
        "\u{1b}[1;90m--------------------------------------------------------------------------------\u{1b}[0m\n",
        "  \u{1b}[1;90m> \u{1b}[0m  Home                              psk                 -4500   \n",
        "      Cafe Corner 2                     open                -7100   \n",
        "      Tűzoltó                           psk                 -6400   \n",
        "      abcdefghijklmnopqrstuvwxyz012345  8021x               -8000   \n",
        "      Old Box                           wep (unsupported)   -7600   \n",
        "\n",
    );

    #[test]
    fn the_networks_in_the_air() {
        let all = networks(AIR);
        let short: Vec<_> = all.iter().map(|n| (n.name.as_str(), n.security.as_str(), n.dbm, n.connected, n.signal())).collect();
        assert_eq!(all.iter().map(Network::icon).collect::<Vec<_>>(), ["wifi-high", "wifi-medium", "wifi-medium", "wifi-low", "wifi-low"]);
        assert_eq!(short, [
            ("Home", "psk", Some(-45), true, "Strong"),
            ("Cafe Corner 2", "open", Some(-71), false, "Fair"),
            ("Tűzoltó", "psk", Some(-64), false, "Good"),
            ("abcdefghijklmnopqrstuvwxyz012345", "8021x", Some(-80), false, "Weak"),
            ("Old Box", "wep", Some(-76), false, "Weak"),
        ]);
        // Stars instead of numbers (without "rssi-dbms") still give names and security.
        let stars = "t\n----\nh\n----\n      Home                              psk                 ***\u{1b}[1;90m*\u{1b}[0m    \n";
        assert_eq!(networks(stars), [Network { name: "Home".into(), security: "psk".into(), dbm: None, connected: false }]);
        let none = "t\n----\nh\n----\nNo networks available\n";
        assert!(networks(none).is_empty() && networks("").is_empty() && networks("No station on device: 'wlan0'\n").is_empty());
    }

    #[test]
    fn the_networks_iwd_knows() {
        let table = concat!(
            "                                 Known Networks                               \n",
            "--------------------------------------------------------------------------------\n",
            "  Name                              Security     Hidden     Last connected\n",
            "--------------------------------------------------------------------------------\n",
            "  Home                              psk                     Dec 25,  1:30 AM\n",
            "  Cafe Corner 2                     open         *          -\n",
        );
        assert_eq!(known(table), ["Home", "Cafe Corner 2"]);
        assert!(known("").is_empty());
    }

    #[test]
    fn how_the_station_stands() {
        let show = concat!(
            "                                 Station: wlan0                               \n",
            "--------------------------------------------------------------------------------\n",
            "  Settable  Property              Value\n",
            "--------------------------------------------------------------------------------\n",
            "            Scanning              no\n",
            "            State                 connected\n",
            "            Connected network     Cafe Corner 2\n",
            "            IPv4 address          192.168.1.23\n",
        );
        assert_eq!(property(show, "State").as_deref(), Some("connected"));
        assert_eq!(property(show, "Connected network").as_deref(), Some("Cafe Corner 2"));
        assert_eq!((property(show, "IPv4 address").as_deref(), property(show, "RSSI")), (Some("192.168.1.23"), None));
    }
}
