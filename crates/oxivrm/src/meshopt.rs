//! Unpacks buffer views of `KHR_meshopt_compression` and `EXT_meshopt_compression`. Written from the
//! text of these extensions, whose words the names follow.

/// What the file says about a packed buffer view.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Packing<'a> {
    pub mode: &'a str,
    pub filter: &'a str,
    pub count: usize,
    pub stride: usize,
}

/// Why something cannot be unpacked.
type Problem = &'static str;

const CUT: Problem = "its data ends too early";
const LONG: Problem = "its data does not fit its size";

/// Reads bytes from the front.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Problem> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(CUT)?;
        self.0 = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, Problem> {
        Ok(self.take(1)?[0])
    }

    /// A whole number in groups of seven bits.
    fn number(&mut self) -> Result<u32, Problem> {
        let mut number = 0;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            number |= u32::from(byte & 127) << shift;
            if byte < 128 {
                return Ok(number);
            }
        }
        Err("it has a number that is too long")
    }

    fn end(self) -> Result<(), Problem> {
        if self.0.is_empty() { Ok(()) } else { Err(LONG) }
    }
}

/// Unpacks a buffer view. The caller has checked that `count * stride` is reasonable.
pub(crate) fn unpack(data: &[u8], packing: Packing) -> Result<Vec<u8>, Problem> {
    let Packing { mode, filter, count, stride } = packing;
    let is_attribute = mode == "ATTRIBUTES";
    let fits = match mode {
        "ATTRIBUTES" => (4..=256).contains(&stride) && stride % 4 == 0,
        "TRIANGLES" => matches!(stride, 2 | 4) && count % 3 == 0,
        "INDICES" => matches!(stride, 2 | 4),
        _ => return Err("its mode is unknown"),
    };
    let fits_filter = match filter {
        "NONE" => true,
        "OCTAHEDRAL" | "COLOR" => is_attribute && matches!(stride, 4 | 8),
        "QUATERNION" => is_attribute && stride == 8,
        "EXPONENTIAL" => is_attribute,
        _ => return Err("its filter is unknown"),
    };
    if !fits || !fits_filter {
        return Err("its elements have an impossible size");
    }
    let mut out = match mode {
        "ATTRIBUTES" => attributes(data, count, stride)?,
        "TRIANGLES" => triangles(data, count, stride)?,
        _ => indices(data, count, stride)?,
    };
    match (filter, stride) {
        ("OCTAHEDRAL", 4) => {
            each(&mut out, |v| octahedral(v.map(|b| b as i8 as f32), 127.0).map(|v| v as i8 as u8))
        }
        ("OCTAHEDRAL", _) => {
            each16(&mut out, |v| octahedral(v.map(|b| b as i16 as f32), 32767.0).map(|v| v as i16 as u16))
        }
        ("QUATERNION", _) => each16(&mut out, quaternion),
        ("EXPONENTIAL", _) => each(&mut out, exponential),
        ("COLOR", 4) => each(&mut out, |[y, co, cg, a]| {
            color([y.into(), (co as i8).into(), (cg as i8).into(), a.into()], 255.0).map(|v| v as u8)
        }),
        ("COLOR", _) => each16(&mut out, |[y, co, cg, a]| {
            color([y.into(), (co as i16).into(), (cg as i16).into(), a.into()], 65535.0).map(|v| v as u16)
        }),
        _ => {}
    }
    Ok(out)
}

/// The most elements that are packed together.
const BLOCK: usize = 256;
/// The elements that share a number of bits.
const GROUP: usize = 16;

/// Mode 0.
fn attributes(data: &[u8], count: usize, stride: usize) -> Result<Vec<u8>, Problem> {
    let mut data = Bytes(data);
    let is_new = match data.byte()? {
        0xa0 => false,
        0xa1 => true,
        _ => return Err("its version is unknown"),
    };
    let (channels, least) = if is_new { (stride / 4, 24) } else { (0, 32) };
    let tail = stride + channels;
    let end = data.0.len().checked_sub(tail.max(least)).ok_or(CUT)?;
    let (body, rest) = data.0.split_at(end);
    let (first, channels) = rest[rest.len() - tail..].split_at(stride);
    let mut data = Bytes(body);
    // The element before the next one.
    let mut last = [0; 256];
    last[..stride].copy_from_slice(first);
    let most = ((8192 / stride) & !(GROUP - 1)).min(BLOCK);
    let mut out = Vec::new();
    let mut planes = [[0; BLOCK]; 4];
    while out.len() < count * stride {
        let start = out.len();
        let elements = (count - start / stride).min(most);
        let controls = data.take(if is_new { stride / 4 } else { 0 })?;
        // Grows with the data that is really there, whatever `count` claims.
        out.resize(start + elements * stride, 0);
        let block = &mut out[start..];
        for (channel, last) in last[..stride].chunks_exact_mut(4).enumerate() {
            for (k, plane) in planes.iter_mut().enumerate() {
                let plane = &mut plane[..elements.next_multiple_of(GROUP)];
                match controls.get(channel).map(|control| control >> (k * 2) & 3) {
                    None => groups(&mut data, plane, [0, 2, 4, 8])?,
                    Some(0) => groups(&mut data, plane, [0, 1, 2, 4])?,
                    Some(1) => groups(&mut data, plane, [1, 2, 4, 8])?,
                    Some(2) => plane.fill(0),
                    _ => plane[..elements].copy_from_slice(data.take(elements)?),
                }
            }
            let slots = block.chunks_exact_mut(stride).map(|element| &mut element[channel * 4..][..4]);
            let deltas = (0..elements).map(|i| [planes[0][i], planes[1][i], planes[2][i], planes[3][i]]);
            let kind = channels.get(channel).copied().unwrap_or(0);
            let mut value = [last[0], last[1], last[2], last[3]];
            for (slot, delta) in slots.zip(deltas) {
                value = match kind {
                    0 => std::array::from_fn(|k| {
                        value[k].wrapping_add(delta[k] >> 1 ^ (delta[k] & 1).wrapping_neg())
                    }),
                    1 => {
                        let half = |k: usize| {
                            let delta = u16::from_le_bytes([delta[k], delta[k + 1]]);
                            let old = u16::from_le_bytes([value[k], value[k + 1]]);
                            old.wrapping_add(delta >> 1 ^ (delta & 1).wrapping_neg()).to_le_bytes()
                        };
                        let ([a, b], [c, d]) = (half(0), half(2));
                        [a, b, c, d]
                    }
                    _ if kind & 15 == 2 => {
                        let turned = u32::from_le_bytes(delta).rotate_left(u32::from(kind >> 4));
                        (u32::from_le_bytes(value) ^ turned).to_le_bytes()
                    }
                    _ => return Err("its channels are of an unknown kind"),
                };
                slot.copy_from_slice(&value);
            }
            last.copy_from_slice(&value);
        }
    }
    data.end()?;
    Ok(out)
}

/// One byte of each element. `sizes` holds the bits for each kind of group.
fn groups(data: &mut Bytes, plane: &mut [u8], sizes: [u8; 4]) -> Result<(), Problem> {
    let count = plane.len() / GROUP;
    let kinds = data.take(count.div_ceil(4))?;
    for (i, group) in plane.chunks_exact_mut(GROUP).enumerate() {
        let bits = usize::from(sizes[usize::from(kinds[i / 4] >> (i % 4 * 2) & 3)]);
        if bits == 0 {
            group.fill(0);
        } else if bits == 8 {
            group.copy_from_slice(data.take(GROUP)?);
        } else {
            let packed = data.take(bits * GROUP / 8)?;
            let largest = (1u8 << bits) - 1;
            for (i, value) in group.iter_mut().enumerate() {
                let (byte, place) = (packed[i * bits / 8], i * bits % 8);
                // Single bits begin at the other end.
                let shift = if bits == 1 { place } else { 8 - bits - place };
                *value = byte >> shift & largest;
                // The largest number says that the real one follows.
                if *value == largest {
                    *value = data.byte()?;
                }
            }
        }
    }
    Ok(())
}

/// The last 16 things of a kind.
struct Recent<T>([Option<T>; 16], usize);

impl<T: Copy> Recent<T> {
    fn push(&mut self, thing: T) {
        self.0[self.1 % 16] = Some(thing);
        self.1 += 1;
    }

    /// 0 is the newest.
    fn get(&self, age: u8) -> Result<T, Problem> {
        let at = self.1.wrapping_sub(1 + usize::from(age)) % 16;
        self.0[at].ok_or("it refers to a corner that does not exist")
    }
}

/// The corners that a triangle list can go on with.
struct Corners {
    next: u32,
    last: u32,
    recent: Recent<u32>,
}

impl Corners {
    /// The one that no triangle has used yet.
    fn fresh(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1);
        self.next.wrapping_sub(1)
    }

    /// One that is written out.
    fn written(&mut self, data: &mut Bytes) -> Result<u32, Problem> {
        self.last = self.last.wrapping_add(signed(data.number()?));
        Ok(self.last)
    }

    /// For the four bits of a corner. Also returns whether it counts as recent now.
    fn read(&mut self, bits: u8, data: Option<&mut Bytes>) -> Result<(u32, bool), Problem> {
        Ok(match (bits, data) {
            (0, _) => (self.fresh(), true),
            (15, Some(data)) => (self.written(data)?, true),
            _ => (self.recent.get(bits - 1)?, false),
        })
    }
}

/// The lowest bit is the sign.
fn signed(number: u32) -> u32 {
    number >> 1 ^ (number & 1).wrapping_neg()
}

/// Mode 1.
fn triangles(data: &[u8], count: usize, stride: usize) -> Result<Vec<u8>, Problem> {
    let mut data = Bytes(data);
    if data.byte()? != 0xe1 {
        return Err("its version is unknown");
    }
    let codes = data.take(count / 3)?;
    let (body, table) = data.0.split_at(data.0.len().checked_sub(16).ok_or(CUT)?);
    let mut data = Bytes(body);
    let mut edges = Recent([None::<(u32, u32)>; 16], 0);
    let mut corners = Corners { next: 0, last: 0, recent: Recent([None; 16], 0) };
    let mut out = Vec::with_capacity(count * stride);
    for code in codes {
        let (high, low) = (code >> 4, code & 15);
        let triangle = if high < 15 {
            let (a, b) = edges.get(high)?;
            let (c, is_new) = match low {
                0 => (corners.fresh(), true),
                13 | 14 => {
                    let step = if low == 13 { u32::MAX } else { 1 };
                    corners.last = corners.last.wrapping_add(step);
                    (corners.last, true)
                }
                15 => (corners.written(&mut data)?, true),
                // The newest one is never meant, so 1 is the one before it.
                _ => (corners.recent.get(low)?, false),
            };
            if is_new {
                corners.recent.push(c);
            }
            [a, b, c]
        } else {
            let (is_written, more) = match low {
                14 | 15 => (true, data.byte()?),
                _ => (false, table[usize::from(low)]),
            };
            if is_written && more == 0 {
                corners.next = 0;
            }
            let a = if low == 15 { corners.written(&mut data)? } else { corners.fresh() };
            let (b, is_new_b) = corners.read(more >> 4, is_written.then_some(&mut data))?;
            let (c, is_new_c) = corners.read(more & 15, is_written.then_some(&mut data))?;
            corners.recent.push(a);
            for (corner, is_new) in [(b, is_new_b), (c, is_new_c)] {
                if is_new {
                    corners.recent.push(corner);
                }
            }
            edges.push((b, a));
            [a, b, c]
        };
        let [a, b, c] = triangle;
        edges.push((c, b));
        edges.push((a, c));
        triangle.iter().for_each(|corner| out.extend_from_slice(&corner.to_le_bytes()[..stride]));
    }
    data.end()?;
    Ok(out)
}

/// Mode 2.
fn indices(data: &[u8], count: usize, stride: usize) -> Result<Vec<u8>, Problem> {
    let body = data.len().checked_sub(4).ok_or(CUT)?;
    let mut data = Bytes(&data[..body]);
    if data.byte()? != 0xd1 {
        return Err("its version is unknown");
    }
    // Each takes a byte or more.
    if data.0.len() < count {
        return Err(CUT);
    }
    let mut last = [0u32; 2];
    let mut out = Vec::with_capacity(count * stride);
    for _ in 0..count {
        let number = data.number()?;
        let last = &mut last[(number & 1) as usize];
        *last = last.wrapping_add(signed(number >> 1));
        out.extend_from_slice(&last.to_le_bytes()[..stride]);
    }
    data.end()?;
    Ok(out)
}

fn each(data: &mut [u8], change: impl Fn([u8; 4]) -> [u8; 4]) {
    for element in data.chunks_exact_mut(4) {
        element.copy_from_slice(&change([element[0], element[1], element[2], element[3]]));
    }
}

fn each16(data: &mut [u8], change: impl Fn([u16; 4]) -> [u16; 4]) {
    for element in data.chunks_exact_mut(8) {
        let parts = change(std::array::from_fn(|i| u16::from_le_bytes([element[i * 2], element[i * 2 + 1]])));
        element.chunks_exact_mut(2).zip(parts).for_each(|(to, part)| to.copy_from_slice(&part.to_le_bytes()));
    }
}

/// Directions, as places on an unfolded octahedron.
fn octahedral([x, y, one, rest]: [f32; 4], max: f32) -> [f32; 4] {
    let (x, y) = (x / one, y / one);
    let z = 1.0 - x.abs() - y.abs();
    let fold = z.min(0.0);
    let (x, y) = (x - fold.copysign(x), y - fold.copysign(y));
    let scale = max / (x * x + y * y + z * z).sqrt();
    [(x * scale).round(), (y * scale).round(), (z * scale).round(), rest]
}

/// Rotations, without their largest part.
fn quaternion(parts: [u16; 4]) -> [u16; 4] {
    let [x, y, z, last] = parts.map(|part| part as i16);
    let scale = std::f32::consts::FRAC_1_SQRT_2 / f32::from(last | 3);
    let [x, y, z] = [x, y, z].map(|part| f32::from(part) * scale);
    let w = (1.0 - x * x - y * y - z * z).max(0.0).sqrt();
    let mut out = [w, x, y, z].map(|part| (part * 32767.0).round() as i16 as u16);
    out.rotate_right(usize::from(parts[3] & 3));
    out
}

/// Numbers with eight bits for the exponent.
fn exponential(bytes: [u8; 4]) -> [u8; 4] {
    let bits = i32::from_le_bytes(bytes);
    let value = (bits << 8 >> 8) as f32 * 2f32.powi(bits >> 24);
    value.to_le_bytes()
}

/// Colors as brightness and two differences.
fn color([y, co, cg, alpha]: [i32; 4], max: f32) -> [f32; 4] {
    // The highest bit of alpha says how many bits there are.
    let all = ((1i64 << (32 - alpha.leading_zeros())) - 1) as i32;
    let a = alpha & all >> 1;
    let scale = max / all as f32;
    [y + co - cg, y + cg, y - co - cg, a << 1 | a & 1].map(|part| (part as f32 * scale).round())
}
