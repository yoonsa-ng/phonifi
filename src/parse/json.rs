//! The router's JSON lists, read so that one odd device name costs at most
//! that device.

use crate::model::Mac;
use serde_json::Value;

/// One object of a list.
#[derive(Debug, PartialEq)]
pub struct Row {
    /// The address the surrounding list is filed under, for `@@satdevices`.
    pub owner: Option<Mac>,
    fields: Vec<(String, String)>,
}

impl Row {
    /// Empty when the field is missing. In the router's layout the first one
    /// wins, because a name could smuggle in a second.
    pub fn get(&self, key: &str) -> &str {
        self.fields.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v)
    }
}

/// The objects in `text`, and whether all of it could be read.
///
/// The router writes one field per line. Reading it that way first copes with
/// quotes it did not escape; real JSON parsing covers any other layout.
pub fn rows(text: &str) -> (Vec<Row>, bool) {
    if text.trim().is_empty() {
        return (vec![], true);
    }
    let (rows, clean) = by_line(text);
    if clean {
        return (rows, true);
    }
    match strict(text) {
        Some(value) => {
            let mut rows = Vec::new();
            walk(value, None, &mut rows);
            (rows, true)
        }
        None => (rows, false),
    }
}

/// Length of the list `text` starts with, if all of it can be read.
pub fn sound_prefix(text: &str) -> Option<usize> {
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for (i, b) in text.bytes().enumerate() {
        match b {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'[' | b'{' if !quoted => depth += 1,
            _ if depth == 0 => {
                if !b.is_ascii_whitespace() {
                    return None;
                }
            }
            b'"' => quoted = !quoted,
            b']' | b'}' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return rows(&text[..=i]).1.then_some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

fn strict(text: &str) -> Option<Value> {
    // JSON allows no raw line breaks inside a string, and outside one they
    // mean nothing.
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    serde_json::from_str(&text).ok()
}

fn walk(value: Value, owner: Option<Mac>, rows: &mut Vec<Row>) {
    match value {
        Value::Array(items) => items.into_iter().for_each(|v| walk(v, owner, rows)),
        Value::Object(map) => {
            let mut fields = Vec::new();
            for (key, v) in map {
                match v {
                    Value::String(s) => fields.push((key, s)),
                    Value::Number(n) => fields.push((key, n.to_string())),
                    Value::Array(_) | Value::Object(_) => walk(v, key.parse().ok(), rows),
                    Value::Null | Value::Bool(_) => {}
                }
            }
            if !fields.is_empty() {
                rows.push(Row { owner, fields });
            }
        }
        _ => {}
    }
}

fn by_line(text: &str) -> (Vec<Row>, bool) {
    let mut rows = Vec::new();
    let mut fields = Vec::new();
    let mut owner = None;
    let mut depth = 0i32;
    let mut clean = true;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let line = line.strip_suffix(',').unwrap_or(line).trim_end();
        match line {
            "[" => depth += 1,
            "{" => {
                depth += 1;
                fields.clear();
            }
            "]" => {
                depth -= 1;
                owner = None;
            }
            "}" => {
                depth -= 1;
                if !fields.is_empty() {
                    rows.push(Row { owner, fields: std::mem::take(&mut fields) });
                }
            }
            _ => match key_and_value(line) {
                Some((key, "[")) => {
                    depth += 1;
                    owner = key.parse().ok();
                }
                Some((key, value)) if value.len() > 1 && value.starts_with('"') && value.ends_with('"') => {
                    let value = serde_json::from_str(value).unwrap_or_else(|_| value[1..value.len() - 1].to_string());
                    fields.push((key.to_string(), value));
                }
                _ => clean = false,
            },
        }
    }
    (rows, clean && depth == 0)
}

fn key_and_value(line: &str) -> Option<(&str, &str)> {
    let (key, rest) = line.strip_prefix('"')?.split_once('"')?;
    Some((key, rest.trim_start().strip_prefix(':')?.trim_start()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRETTY: &str = "[\n {\n  \"m\": \"1\",\n  \"n\": \"A\"\n },\n {\n  \"m\": \"2\",\n  \"n\": \"B\"\n }\n]\n";

    fn pairs(text: &str) -> (Vec<(String, String)>, bool) {
        let (rows, clean) = rows(text);
        (rows.iter().map(|r| (r.get("m").to_string(), r.get("n").to_string())).collect(), clean)
    }

    fn pair(m: &str, n: &str) -> (String, String) {
        (m.to_string(), n.to_string())
    }

    #[test]
    fn layouts_do_not_matter() {
        let expected = (vec![pair("1", "A"), pair("2", "B")], true);
        assert_eq!(pairs(PRETTY), expected);
        assert_eq!(pairs(r#"[{"m":"1","n":"A"},{"m":2,"n":"B","x":null}]"#), expected);
        assert_eq!(pairs(&PRETTY.replace("\"A\"", "\"A\",")), expected);
        for nothing in ["", " \n", "[]", "[\n]\n", "{}"] {
            assert_eq!(pairs(nothing), (vec![], true), "{nothing:?}");
        }
    }

    #[test]
    fn quotes_the_router_did_not_escape_stay_in_the_name() {
        let hostile = PRETTY.replace("\"A\"", r#""x", "m": "2""#);
        assert_eq!(pairs(&hostile), (vec![pair("1", r#"x", "m": "2"#), pair("2", "B")], true));
    }

    #[test]
    fn line_breaks_and_escapes() {
        assert_eq!(pairs(&PRETTY.replace("\"A\"", "\"A\n},\n@@end\"")).0[0], pair("1", "A},@@end"));
        assert_eq!(pairs(&PRETTY.replace("\"A\"", r#""\u0041\"\\""#)).0[0], pair("1", "A\"\\"));
        assert_eq!(pairs(&PRETTY.replace("\"A\"", r#""bad \x escape""#)).0[0], pair("1", r"bad \x escape"));
    }

    #[test]
    fn a_broken_list_keeps_its_whole_objects() {
        let cut = &PRETTY[..PRETTY.find("\"B\"").unwrap()];
        assert_eq!(pairs(cut), (vec![pair("1", "A")], false));
        assert_eq!(pairs(&PRETTY.replace("\"m\": \"1\",", "???")), (vec![pair("", "A"), pair("2", "B")], false));
    }

    #[test]
    fn sound_prefixes() {
        assert_eq!(sound_prefix("\n[{\"a\": \"]\\\"\"}] tail]"), Some(15));
        for unsound in ["", "x[]", "\"a\"", "]", "[", "[}", "[\"]", "[\"a\"b\"c\"]"] {
            assert_eq!(sound_prefix(unsound), None, "{unsound}");
        }
    }

    #[test]
    fn deep_nesting_is_refused_not_followed() {
        let deep = "[".repeat(200_000) + &"]".repeat(200_000);
        assert_eq!(sound_prefix(&deep), None);
        assert_eq!(rows(&deep), (vec![], false));
    }
}
