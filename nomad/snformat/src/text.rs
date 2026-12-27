// SPDX-License-Identifier: Apache-2.0
//! The two wrappings a notebook puts text in: base64 and JSON. Only what the notebooks use.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The bytes behind base64 `text`; white space and missing padding are let pass.
pub fn unbase64(text: &[u8]) -> Option<Vec<u8>> {
    let (mut bytes, mut bits, mut held) = (Vec::with_capacity(text.len() / 4 * 3), 0u32, 0);
    for &c in text.iter().filter(|c| !c.is_ascii_whitespace() && **c != b'=') {
        bits = bits << 6 | ALPHABET.iter().position(|&a| a == c)? as u32;
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
    }
    Some(bytes)
}

pub fn base64(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let bits = chunk.iter().fold(0u32, |bits, &b| bits << 8 | b as u32) << (8 * (3 - chunk.len()));
        for place in 0..4 {
            let sextet = ALPHABET[(bits >> (18 - 6 * place) & 63) as usize] as char;
            text.push(if place <= chunk.len() { sextet } else { '=' });
        }
    }
    text
}

/// A JSON value.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    /// The members in the order they stand.
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Option<Json> {
        let mut rest = text;
        let value = value(&mut rest, 0)?;
        rest.trim_start().is_empty().then_some(value)
    }

    /// The member `key` of an object.
    pub fn get(&self, key: &str) -> Option<&Json> {
        let Json::Object(members) = self else { return None };
        members.iter().find(|(k, _)| k == key).map(|(_, value)| value)
    }

    pub fn list(&self) -> &[Json] {
        if let Json::List(list) = self { list } else { &[] }
    }

    pub fn text(&self) -> Option<&str> {
        if let Json::Text(text) = self { Some(text) } else { None }
    }

    pub fn number(&self) -> Option<f64> {
        if let Json::Number(number) = self { Some(*number) } else { None }
    }
}

/// Takes `token` off the front of `rest`, after white space.
fn eat(rest: &mut &str, token: &str) -> bool {
    let trimmed = rest.trim_start();
    trimmed.strip_prefix(token).map(|after| *rest = after).is_some()
}

fn value(rest: &mut &str, depth: usize) -> Option<Json> {
    // A notebook is someone else's file: no deeper than any real one goes.
    if depth > 64 {
        return None;
    }
    if eat(rest, "{") {
        let mut members = Vec::new();
        while !eat(rest, "}") {
            if !members.is_empty() && !eat(rest, ",") {
                return None;
            }
            let key = string(rest)?;
            // A page's LAYERINFO has `#` where JSON has the colon.
            (eat(rest, ":") || eat(rest, "#")).then_some(())?;
            members.push((key, value(rest, depth + 1)?));
        }
        return Some(Json::Object(members));
    }
    if eat(rest, "[") {
        let mut list = Vec::new();
        while !eat(rest, "]") {
            if !list.is_empty() && !eat(rest, ",") {
                return None;
            }
            list.push(value(rest, depth + 1)?);
        }
        return Some(Json::List(list));
    }
    for (word, value) in [("null", Json::Null), ("true", Json::Bool(true)), ("false", Json::Bool(false))] {
        if eat(rest, word) {
            return Some(value);
        }
    }
    if rest.trim_start().starts_with('"') {
        return string(rest).map(Json::Text);
    }
    let trimmed = rest.trim_start();
    let end = trimmed.find(|c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E')).unwrap_or(trimmed.len());
    let number = trimmed[..end].parse().ok()?;
    *rest = &trimmed[end..];
    Some(Json::Number(number))
}

fn string(rest: &mut &str) -> Option<String> {
    eat(rest, "\"").then_some(())?;
    let (mut text, mut chars) = (String::new(), rest.chars());
    let hex = |chars: &mut std::str::Chars| {
        let digits: String = chars.take(4).collect();
        u32::from_str_radix(&digits, 16).ok().filter(|_| digits.len() == 4)
    };
    loop {
        match chars.next()? {
            '"' => break,
            '\\' => text.push(match chars.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'u' => {
                    let mut code = hex(&mut chars)?;
                    // Two halves of one character beyond the first 65536.
                    if (0xd800..0xdc00).contains(&code) && chars.as_str().starts_with("\\u") {
                        chars.nth(1);
                        code = 0x10000 + ((code - 0xd800) << 10) + hex(&mut chars)?.checked_sub(0xdc00)?;
                    }
                    char::from_u32(code).unwrap_or('\u{fffd}')
                }
                other => other,
            }),
            c => text.push(c),
        }
    }
    *rest = chars.as_str();
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_both_ways() {
        for (bytes, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE=")] {
            assert_eq!(base64(bytes.as_bytes()), text);
            assert_eq!(unbase64(text.as_bytes()).unwrap(), bytes.as_bytes());
        }
        assert_eq!(unbase64(b"Zm9v\nYg").unwrap(), b"foob");
        assert_eq!(unbase64(b"Zm9v*"), None);
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(unbase64(base64(&all).as_bytes()).unwrap(), all);
    }

    #[test]
    fn json() {
        let parsed = Json::parse(r#" {"a": [1, -2.5e1, true, null], "b": {"c": "x\n\u00e9\ud83d\ude00\"" }, "d": [] } "#).unwrap();
        assert_eq!(parsed.get("a").unwrap().list()[1].number(), Some(-25.0));
        assert_eq!(parsed.get("a").unwrap().list()[2..], [Json::Bool(true), Json::Null]);
        assert_eq!(parsed.get("b").and_then(|b| b.get("c")).and_then(Json::text), Some("x\né😀\""));
        assert_eq!(parsed.get("d"), Some(&Json::List(Vec::new())));
        assert_eq!(Json::parse(r##"[{"name"#"a#b:c"}]"##).unwrap().list()[0].get("name").and_then(Json::text), Some("a#b:c"));
        for broken in ["", "{", "[1 2]", "{\"a\" 1}", "\"open", "1 2", "tru", "\"\\u12\"", &"[".repeat(100)] {
            assert_eq!(Json::parse(broken), None, "{broken}");
        }
    }
}
