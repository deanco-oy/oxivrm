//! The part of YAML that Unity writes. All plain values stay texts, as names
//! can look like numbers.

use serde_json::{Map, Value};

/// More nesting than this only appears in files made to do harm.
const MAX_DEPTH: usize = 64;

/// One object of a file.
#[derive(Debug, Clone)]
pub struct Document {
    /// What kind of object it is: 1 is a GameObject, 4 a Transform, and so on.
    pub class: u32,
    pub id: i64,
    /// Only stands for an object of another file.
    pub stripped: bool,
    pub value: Value,
}

/// The objects of a scene, prefab, material or other asset. Empty if the file is not text.
pub fn documents(bytes: &[u8]) -> Vec<Document> {
    if !bytes.trim_ascii_start().starts_with(b"%YAML") {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    let mut rest = &text[..];
    while let Some(start) = next(rest) {
        let body = &rest[start..];
        let (head, body) = body.split_once('\n').unwrap_or((body, ""));
        let end = next(body).unwrap_or(body.len());
        rest = &body[end..];
        let mut words = head.split_whitespace().skip(1);
        let class = words.next().and_then(|w| w.strip_prefix("!u!")).and_then(|w| w.parse().ok());
        let id = words.next().and_then(|w| w.strip_prefix('&')).and_then(|w| w.parse().ok());
        let (Some(class), Some(id)) = (class, id) else { continue };
        // The only key is the name of the class.
        let value = match parse(&body[..end]) {
            Value::Object(map) => map.into_iter().next().map(|(_, value)| value).unwrap_or_default(),
            _ => continue,
        };
        out.push(Document { class, id, stripped: words.next() == Some("stripped"), value });
    }
    out
}

/// Where the next document starts.
fn next(text: &str) -> Option<usize> {
    if text.starts_with("--- ") { Some(0) } else { text.find("\n--- ").map(|i| i + 1) }
}

/// The content of a file with one object, such as a `.meta` file.
pub fn parse(text: &str) -> Value {
    let mut lines = lines(text);
    let mut at = 0;
    let indent = lines.first().map_or(0, |l| l.0);
    block(&mut lines, &mut at, indent, 0)
}

/// Lines with their indentation. Values that go on over several lines are joined.
fn lines(text: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut open = Open::default();
    let mut blank = false;
    for line in text.lines() {
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        let trimmed = trimmed.trim_end();
        if trimmed.is_empty() || (trimmed.starts_with('%') && !open.is_open()) {
            blank = true;
            continue;
        }
        if let Some((_, last)) = out.last_mut() {
            if open.is_open() || indent > open.column {
                if open.quote == Some('"') && last.ends_with('\\') && !last.ends_with("\\\\") {
                    last.pop();
                } else {
                    last.push(if blank { '\n' } else { ' ' });
                }
                last.push_str(trimmed);
                open.read(trimmed);
                blank = false;
                continue;
            }
        }
        blank = false;
        open = Open::default();
        // How far the key is from the start of the line, after the dashes of lists.
        let content = trimmed.trim_start_matches("- ");
        let column = indent + trimmed.len() - content.len();
        let value = split(content).map_or(content, |(_, value)| value);
        // Below a key without a value comes its content.
        open.column = if value.is_empty() || value == "-" { usize::MAX } else { column };
        if value.starts_with(['{', '[', '"', '\'']) {
            open.read(value);
        }
        out.push((indent, trimmed.to_owned()));
    }
    out
}

/// What of a value is not closed yet.
#[derive(Default)]
struct Open {
    column: usize,
    depth: usize,
    quote: Option<char>,
}

impl Open {
    fn is_open(&self) -> bool {
        self.depth > 0 || self.quote.is_some()
    }

    fn read(&mut self, text: &str) {
        let mut chars = text.chars();
        let mut before = ' ';
        while let Some(c) = chars.next() {
            match (self.quote, c) {
                (Some('"'), '\\') => _ = chars.next(),
                (Some(quote), _) if c == quote => self.quote = None,
                (Some(_), _) => {}
                // Inside words, quotes are ordinary letters.
                (None, '"' | '\'') if " {[,:".contains(before) => self.quote = Some(c),
                (None, '{' | '[') => self.depth += 1,
                (None, '}' | ']') => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
            before = c;
        }
    }
}

/// Splits `key: value`.
fn split(text: &str) -> Option<(&str, &str)> {
    if text.starts_with(['{', '[']) {
        return None;
    }
    if let Some(quote) = text.chars().next().filter(|c| "\"'".contains(*c)) {
        let end = text[1..].find(quote)? + 2;
        return Some((&text[1..end - 1], text[end..].strip_prefix(':')?.trim_start()));
    }
    match text.find(": ") {
        Some(i) => Some((&text[..i], text[i + 2..].trim_start())),
        None => Some((text.strip_suffix(':')?, "")),
    }
}

fn is_item(line: &str) -> bool {
    line == "-" || line.starts_with("- ")
}

fn block(lines: &mut [(usize, String)], at: &mut usize, indent: usize, depth: usize) -> Value {
    let Some((_, first)) = lines.get(*at) else { return Value::Null };
    if depth > MAX_DEPTH {
        // Leave the rest out.
        *at = lines.len();
        return Value::Null;
    }
    if is_item(first) {
        let mut list = Vec::new();
        while lines.get(*at).is_some_and(|l| l.0 == indent && is_item(&l.1)) {
            let item = lines[*at].1[1..].trim_start().to_owned();
            if item.is_empty() {
                *at += 1;
                match lines.get(*at) {
                    Some((below, _)) if *below > indent => {
                        let below = *below;
                        list.push(block(lines, at, below, depth + 1));
                    }
                    _ => list.push(Value::String(String::new())),
                }
            } else if is_item(&item) || split(&item).is_some() {
                // The rest of the line starts a block of its own.
                let below = indent + lines[*at].1.len() - item.len();
                lines[*at] = (below, item);
                list.push(block(lines, at, below, depth + 1));
            } else {
                *at += 1;
                list.push(value(&item));
            }
        }
        return Value::Array(list);
    }
    let mut map = Map::new();
    while let Some((own, line)) = lines.get(*at) {
        if *own < indent || is_item(line) {
            break;
        }
        let parts = split(line).filter(|_| *own == indent);
        *at += 1;
        let Some((key, text)) = parts else { continue };
        let key = key.to_owned();
        let content = if !text.is_empty() {
            value(text)
        } else {
            match lines.get(*at) {
                Some((below, line)) if *below > indent || *below == indent && is_item(line) => {
                    let below = *below;
                    block(lines, at, below, depth + 1)
                }
                _ => Value::String(String::new()),
            }
        };
        map.insert(key, content);
    }
    Value::Object(map)
}

fn value(text: &str) -> Value {
    if text.starts_with(['{', '[', '"', '\'']) {
        Flow { rest: text }.value(0)
    } else {
        Value::String(text.to_owned())
    }
}

/// Values in the style of JSON, such as `{x: 0, y: 1}`.
struct Flow<'a> {
    rest: &'a str,
}

impl Flow<'_> {
    fn eat(&mut self, c: char) -> bool {
        self.rest = self.rest.trim_start();
        let rest = self.rest.strip_prefix(c);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn value(&mut self, depth: usize) -> Value {
        if depth > MAX_DEPTH {
            self.rest = "";
            return Value::Null;
        }
        if self.eat('{') {
            let mut map = Map::new();
            while !self.rest.is_empty() && !self.eat('}') {
                let key = self.scalar();
                let value = if self.eat(':') { self.value(depth + 1) } else { Value::Null };
                map.insert(key, value);
                if !self.eat(',') && !self.rest.starts_with('}') {
                    break;
                }
            }
            return Value::Object(map);
        }
        if self.eat('[') {
            let mut list = Vec::new();
            while !self.rest.is_empty() && !self.eat(']') {
                list.push(self.value(depth + 1));
                if !self.eat(',') && !self.rest.starts_with(']') {
                    break;
                }
            }
            return Value::Array(list);
        }
        Value::String(self.scalar())
    }

    fn scalar(&mut self) -> String {
        if self.eat('"') {
            return self.double();
        }
        if self.eat('\'') {
            let mut out = String::new();
            loop {
                let (part, rest) = self.rest.split_once('\'').unwrap_or((self.rest, ""));
                out.push_str(part);
                self.rest = rest;
                if !self.rest.starts_with('\'') {
                    return out;
                }
                out.push('\'');
                self.rest = &self.rest[1..];
            }
        }
        self.rest = self.rest.trim_start();
        let end = self.rest.find([',', '}', ']']).unwrap_or(self.rest.len());
        let end = self.rest.find(": ").map_or(end, |i| i.min(end));
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word.trim_end().to_owned()
    }

    fn double(&mut self) -> String {
        let mut units: Vec<u16> = Vec::new();
        let mut chars = self.rest.char_indices();
        let mut end = self.rest.len();
        let hex = |chars: &mut std::str::CharIndices, count| {
            let digits: String = chars.take(count).map(|(_, c)| c).collect();
            u32::from_str_radix(&digits, 16).unwrap_or(0xfffd)
        };
        while let Some((i, c)) = chars.next() {
            let c = match c {
                '"' => {
                    end = i + 1;
                    break;
                }
                '\\' => match chars.next().map_or(' ', |(_, c)| c) {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    '0' => '\0',
                    'x' => char::from_u32(hex(&mut chars, 2)).unwrap_or('\u{fffd}'),
                    // Letters beyond 16 bits come as two of these.
                    'u' => {
                        units.push(hex(&mut chars, 4) as u16);
                        continue;
                    }
                    'U' => char::from_u32(hex(&mut chars, 8)).unwrap_or('\u{fffd}'),
                    c => c,
                },
                c => c,
            };
            units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
        }
        self.rest = &self.rest[end..];
        String::from_utf16_lossy(&units)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_of_all_styles_are_read() {
        let text = r#"%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!1 &-42 stripped
GameObject:
  m_Name: 007 it's: fine
  empty:
  m_Component:
  - component: {fileID: 4, guid: 0e12,
      type: 3}
  - component: {fileID: -5}
  names: []
  list:
  - a
  - "b \u3042\
    \ c"
  - 
  nested:
  - first:
      type: Material
      name: '{x}'
    second: {a: [1, 2], b: "x, y"}
  long: one
    two
  last: 1
--- !u!4 &7
Transform:
  x: 1
"#;
        let read = documents(text.as_bytes());
        assert_eq!((read.len(), read[0].class, read[0].id, read[0].stripped), (2, 1, -42, true));
        let expected = json!({
            "m_Name": "007 it's: fine", "empty": "",
            "m_Component": [
                {"component": {"fileID": "4", "guid": "0e12", "type": "3"}}, {"component": {"fileID": "-5"}}
            ],
            "names": [], "list": ["a", "b あ c", ""],
            "nested": [{
                "first": {"type": "Material", "name": "{x}"}, "second": {"a": ["1", "2"], "b": "x, y"}
            }],
            "long": "one two", "last": "1"
        });
        assert_eq!(read[0].value, expected);
        assert_eq!(read[1].value, json!({"x": "1"}));
        assert!(documents(b"\0\0binary").is_empty());
    }

    #[test]
    fn damaged_text_does_no_harm() {
        for text in [
            "--- !u!1 &1\nA:\n  b: {x: [",
            "--- !u!1 &1\nA:\n - - - -\n  b: \"\\u12",
            "--- !u!1 &1\n{",
            "---  ",
        ] {
            documents(format!("%YAML 1.1\n{text}").as_bytes());
        }
        documents(format!("%YAML 1.1\n--- !u!1 &1\nA: {}", "{a: ".repeat(9999)).as_bytes());
        documents(format!("%YAML 1.1\n--- !u!1 &1\nA:\n  {}", "- ".repeat(9999)).as_bytes());
    }
}
