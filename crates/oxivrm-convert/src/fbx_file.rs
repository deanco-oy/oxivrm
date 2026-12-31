//! The FBX container, binary or text, as a tree.

use crate::Error;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Text(String),
    List(Vec<f64>),
}

#[derive(Debug, Clone, Default)]
pub struct Element {
    pub name: String,
    pub values: Vec<Value>,
    pub children: Vec<Element>,
}

impl Element {
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn int(&self, index: usize) -> Option<i64> {
        match self.values.get(index)? {
            Value::Int(i) => Some(*i),
            Value::Float(f) => Some(*f as i64),
            _ => None,
        }
    }

    pub fn float(&self, index: usize) -> Option<f64> {
        match self.values.get(index)? {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn text(&self, index: usize) -> &str {
        match self.values.get(index) {
            Some(Value::Text(text)) => text,
            _ => "",
        }
    }

    /// The numbers of an element that holds one array.
    pub fn list(&self) -> &[f64] {
        match self.values.first() {
            Some(Value::List(list)) => list,
            _ => &[],
        }
    }
}

const MAGIC: &[u8] = b"Kaydara FBX Binary  \0";

/// Parts that are large and say nothing about motion.
pub const NOT_MOTION: &[&str] = &["Geometry", "Video", "Texture", "Material", "Thumbnail", "Takes"];

/// More nesting than this only appears in files made to do harm.
const MAX_DEPTH: usize = 64;

/// No track has more numbers than this.
const MAX_LIST: usize = 1 << 24;
/// All numbers of a file. Compressed ones can take a thousand times less room in it.
const MAX_NUMBERS: usize = 1 << 26;

pub fn is_fbx(bytes: &[u8]) -> bool {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
    bytes.starts_with(MAGIC) || start.contains("FBXHeaderExtension")
}

fn bad(what: &str) -> Error {
    Error::Malformed("FBX", what.to_owned())
}

/// The file's root, and its version. Elements with the names in `skipped` are left out.
pub fn parse(bytes: &[u8], skipped: &[&str]) -> Result<(Element, u32), Error> {
    if !bytes.starts_with(MAGIC) {
        return text(bytes, skipped);
    }
    let mut reader = Reader { bytes, at: 23, wide: false, left: bytes.len().max(MAX_NUMBERS), skipped };
    let version = reader.u32()?;
    if version < 7000 {
        return Err(Error::OldFbx(version));
    }
    reader.wide = version >= 7500;
    let mut root = Element::default();
    while let Some(element) = reader.element(0)? {
        root.children.extend(element);
    }
    Ok((root, version))
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    /// From version 7.5 on, sizes have 64 bits.
    wide: bool,
    /// How many more numbers the lists may have.
    left: usize,
    skipped: &'a [&'a str],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(count).filter(|e| *e <= self.bytes.len());
        let end = end.ok_or_else(|| bad("it is cut off"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn size(&mut self) -> Result<usize, Error> {
        let size = if self.wide { u64::from_le_bytes(self.array()?) } else { self.u32()?.into() };
        usize::try_from(size).map_err(|_| bad("a size is too large"))
    }

    /// `None` at the end of a list, and `Some(None)` for a skipped element.
    fn element(&mut self, depth: usize) -> Result<Option<Option<Element>>, Error> {
        let (end, count, _) = (self.size()?, self.size()?, self.size()?);
        let length = self.array::<1>()?[0] as usize;
        let name = String::from_utf8_lossy(self.take(length)?).into_owned();
        if end == 0 {
            return Ok(None);
        }
        if end < self.at || end > self.bytes.len() || depth > MAX_DEPTH {
            return Err(bad("an element has an impossible size"));
        }
        if self.skipped.contains(&name.as_str()) {
            self.at = end;
            return Ok(Some(None));
        }
        let mut element = Element { name, ..Element::default() };
        for _ in 0..count {
            let value = self.value()?;
            element.values.push(value);
        }
        while self.at < end {
            let Some(child) = self.element(depth + 1)? else { break };
            element.children.extend(child);
        }
        self.at = end;
        Ok(Some(Some(element)))
    }

    fn value(&mut self) -> Result<Value, Error> {
        Ok(match self.array::<1>()?[0] {
            b'C' | b'B' => Value::Int(self.array::<1>()?[0].into()),
            b'Y' => Value::Int(i16::from_le_bytes(self.array()?).into()),
            b'I' => Value::Int(i32::from_le_bytes(self.array()?).into()),
            b'L' => Value::Int(i64::from_le_bytes(self.array()?)),
            b'F' => Value::Float(f32::from_le_bytes(self.array()?).into()),
            b'D' => Value::Float(f64::from_le_bytes(self.array()?)),
            b'S' => {
                let length = self.u32()? as usize;
                Value::Text(String::from_utf8_lossy(self.take(length)?).into_owned())
            }
            b'R' => {
                let length = self.u32()? as usize;
                self.take(length)?;
                Value::Text(String::new())
            }
            b'f' => self.list(|b: [u8; 4]| f32::from_le_bytes(b).into())?,
            b'd' => self.list(f64::from_le_bytes)?,
            b'l' => self.list(|b: [u8; 8]| i64::from_le_bytes(b) as f64)?,
            b'i' => self.list(|b: [u8; 4]| i32::from_le_bytes(b).into())?,
            b'b' | b'c' => self.list(|b: [u8; 1]| b[0].into())?,
            _ => return Err(bad("a value has an unknown type")),
        })
    }

    fn list<const N: usize>(&mut self, convert: impl Fn([u8; N]) -> f64) -> Result<Value, Error> {
        let (count, packed, length) = (self.u32()? as usize, self.u32()?, self.u32()? as usize);
        if count > MAX_LIST {
            return Err(bad("a list is too long"));
        }
        self.left = self.left.checked_sub(count).ok_or_else(|| bad("its lists are too long"))?;
        let size = count * N;
        let unpacked;
        let data = if packed == 0 {
            self.take(size)?
        } else {
            unpacked = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(self.take(length)?, size)
                .map_err(|_| bad("compressed data is damaged"))?;
            &unpacked
        };
        if data.len() != size {
            return Err(bad("a list is too short"));
        }
        let number = |b: &[u8]| convert(std::array::from_fn(|i| b[i]));
        Ok(Value::List(data.chunks_exact(N).map(number).collect()))
    }
}

fn text(bytes: &[u8], skipped: &[&str]) -> Result<(Element, u32), Error> {
    let text = String::from_utf8_lossy(bytes);
    let mut reader = TextReader { rest: &text, skipped };
    let root = Element { children: reader.children(0)?, ..Element::default() };
    let header = root.child("FBXHeaderExtension").and_then(|h| h.child("FBXVersion"));
    let version = header.and_then(|v| v.int(0)).ok_or_else(|| bad("it has no version"))? as u32;
    if version < 7000 {
        return Err(Error::OldFbx(version));
    }
    Ok((root, version))
}

struct TextReader<'a> {
    rest: &'a str,
    skipped: &'a [&'a str],
}

impl TextReader<'_> {
    /// Skips spaces, and with `lines` also line ends and comments.
    fn space(&mut self, lines: bool) {
        loop {
            self.rest = self.rest.trim_start_matches(|c: char| c.is_whitespace() && (lines || c != '\n'));
            if !self.rest.starts_with(';') {
                return;
            }
            self.rest = &self.rest[self.rest.find('\n').unwrap_or(self.rest.len())..];
        }
    }

    fn eat(&mut self, c: char) -> bool {
        let rest = self.rest.strip_prefix(c);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn children(&mut self, depth: usize) -> Result<Vec<Element>, Error> {
        if depth > MAX_DEPTH {
            return Err(bad("it is nested too deeply"));
        }
        let mut out = Vec::new();
        loop {
            self.space(true);
            if self.rest.is_empty() || self.eat('}') {
                return Ok(out);
            }
            let colon = self.rest.find([':', '\n']).filter(|i| self.rest[*i..].starts_with(':'));
            let colon = colon.ok_or_else(|| bad("a name has no colon"))?;
            let name = self.rest[..colon].trim().to_owned();
            self.rest = &self.rest[colon + 1..];
            let mut element = Element { name, ..Element::default() };
            self.values(&mut element.values)?;
            if self.eat('{') {
                element.children = self.children(depth + 1)?;
                // `KeyTime: *2 { a: 0,1 }` is a list.
                if let [Element { name, values, .. }] = &element.children[..] {
                    if name == "a" {
                        let number = |v: &Value| match v {
                            Value::Int(i) => *i as f64,
                            Value::Float(f) => *f,
                            _ => 0.0,
                        };
                        element.values = vec![Value::List(values.iter().map(number).collect())];
                        element.children.clear();
                    }
                }
            }
            if !self.skipped.contains(&element.name.as_str()) {
                out.push(element);
            }
        }
    }

    fn values(&mut self, out: &mut Vec<Value>) -> Result<(), Error> {
        self.space(false);
        while !self.rest.is_empty() && !self.rest.starts_with(['\n', '{', '}']) {
            if self.eat('"') {
                let end = self.rest.find('"').ok_or_else(|| bad("a text has no end"))?;
                out.push(Value::Text(self.rest[..end].replace("&quot;", "\"")));
                self.rest = &self.rest[end + 1..];
            } else {
                let end = self.rest.find(|c: char| c == ',' || c == '{' || c == '}' || c.is_whitespace());
                let (word, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
                self.rest = rest;
                out.push(match (word.parse(), word.parse()) {
                    (Ok(int), _) => Value::Int(int),
                    (_, Ok(float)) => Value::Float(float),
                    _ => Value::Text(word.to_owned()),
                });
            }
            self.space(false);
            // Long lists go on after a comma on the next line.
            if self.eat(',') {
                self.space(true);
            }
        }
        Ok(())
    }
}
