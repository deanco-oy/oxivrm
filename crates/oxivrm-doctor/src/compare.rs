//! Proves that two files hold the same avatar, whatever way they store it.

use std::hash::{DefaultHasher, Hash, Hasher};

use image::DynamicImage;
use rayon::prelude::*;
use serde_json::{Map, Value};

use crate::{
    file::{Document, number},
    refs::{self, Kind},
};

/// Says what differs, if anything. With `images` off, only their number and places count.
pub(crate) fn difference(a: &Document, b: &Document, images: bool) -> Option<String> {
    let (a, b) = rayon::join(|| content(a, images), || content(b, images));
    let (Value::Object(a), Value::Object(b)) = (a, b) else { return Some("everything".into()) };
    let mut keys: Vec<_> = a.keys().chain(b.keys()).collect();
    keys.sort();
    // As text, so that a different order counts too. Apps list expressions in the order of the file.
    let text = |json: &Map<String, Value>, key: &str| json.get(key).map(Value::to_string);
    keys.into_iter().find(|key| text(&a, key) != text(&b, key)).cloned()
}

/// The JSON of a file, where each reference is replaced by a fingerprint of what it leads to.
fn content(document: &Document, images: bool) -> Value {
    let image = |i| if images { image_print(document, i) } else { "image".into() };
    let images: Vec<String> = (0..document.list("images").len()).into_par_iter().map(image).collect();
    let accessors = (0..document.list("accessors").len()).into_par_iter();
    let accessors: Vec<String> = accessors.map(|i| accessor_print(document, i)).collect();
    let samplers = document.list("samplers");
    let texture = |texture: &Value| {
        let mut texture = texture.clone();
        let sampler = number(&texture["sampler"]).and_then(|s| samplers.get(s));
        if let Some(texture) = texture.as_object_mut() {
            texture.shift_remove("name");
            texture.insert("sampler".into(), sampler.cloned().unwrap_or_default());
        }
        let mut wrapped = serde_json::json!({ "textures": [texture] });
        refs::visit(&mut wrapped, &mut |_, v| replace(v, &images));
        wrapped.to_string()
    };
    let textures: Vec<String> = document.list("textures").iter().map(texture).collect();
    let mut json = document.json.clone();
    refs::visit(&mut json, &mut |kind, value| {
        let prints = match kind {
            Kind::Texture => &textures,
            Kind::Image => &images,
            Kind::Accessor => &accessors,
        };
        replace(value, prints);
    });
    if let Some(json) = json.as_object_mut() {
        json.retain(|key, _| {
            !matches!(key.as_str(), "textures" | "images" | "accessors" | "bufferViews" | "buffers")
        });
    }
    json
}

fn replace(value: &mut Value, prints: &[String]) {
    if let Some(print) = number(value).and_then(|i| prints.get(i)) {
        *value = print.clone().into();
    }
}

/// 128 bits, so that a chance match is out of the question.
fn print(what: &str, write: impl Fn(&mut DefaultHasher)) -> String {
    let half = |seed: u8| {
        let mut hasher = DefaultHasher::new();
        seed.hash(&mut hasher);
        write(&mut hasher);
        hasher.finish()
    };
    format!("{what} {:016x}{:016x}", half(1), half(2))
}

fn accessor_print(document: &Document, index: usize) -> String {
    let (Some(layout), Some(numbers)) = (document.layout(index), document.numbers(index)) else {
        return "unreadable".into();
    };
    let json = &document.list("accessors")[index];
    // The scale of normalized numbers depends on how they are stored.
    let scale = (json["normalized"] == true).then_some(layout.component);
    print("numbers", |hasher| {
        (&json["type"].as_str(), scale, numbers.len()).hash(hasher);
        // Adding zero makes -0 and 0 the same.
        numbers.iter().for_each(|n| hasher.write_u64((n + 0.0).to_bits()));
    })
}

fn image_print(document: &Document, index: usize) -> String {
    let Some(bytes) = document.image(index) else { return document.list("images")[index]["uri"].to_string() };
    let Ok(image) = image::load_from_memory(bytes) else { return print("file", |h| h.write(bytes)) };
    let (size, pixels) = ((image.width(), image.height()), Pixels::new(image));
    match pixels.single_color() {
        Some(color) => format!("color {color:?}"),
        None => print("image", |hasher| {
            size.hash(hasher);
            match &pixels {
                Pixels::Small(pixels) => hasher.write(pixels),
                Pixels::Large(pixels) => pixels.hash(hasher),
            }
        }),
    }
}

/// Pixels as red, green, blue and alpha, in as few bits as they need.
pub(crate) enum Pixels {
    Small(Vec<u8>),
    Large(Vec<u16>),
}

impl Pixels {
    pub fn new(image: DynamicImage) -> Self {
        if image.color().bytes_per_pixel() / image.color().channel_count() == 1 {
            return Self::Small(image.into_rgba8().into_raw());
        }
        let pixels = image.into_rgba16().into_raw();
        match pixels.iter().all(|v| v % 257 == 0) {
            true => Self::Small(pixels.into_iter().map(|v| (v / 257) as u8).collect()),
            false => Self::Large(pixels),
        }
    }

    /// The color, if all pixels have the same.
    pub fn single_color(&self) -> Option<[u16; 4]> {
        match self {
            Self::Small(pixels) => {
                let (first, rest) = pixels.as_chunks::<4>().0.split_first()?;
                rest.iter().all(|p| p == first).then(|| first.map(|v| v as u16 * 257))
            }
            Self::Large(pixels) => {
                let (first, rest) = pixels.as_chunks::<4>().0.split_first()?;
                rest.iter().all(|p| p == first).then_some(*first)
            }
        }
    }
}
