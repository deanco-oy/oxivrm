//! BVH motion capture.

use std::rc::Rc;

use oxivrm::glam::{Quat, Vec3};

use crate::{
    Error,
    scene::{Clip, Local, Node, Scene},
};

fn bad(what: impl Into<String>) -> Error {
    Error::Malformed("BVH", what.into())
}

pub fn read(text: &[u8]) -> Result<Scene, Error> {
    // Some files put a brace on the line of its joint.
    let text = String::from_utf8_lossy(text).replace('{', "\n{\n").replace('}', "\n}\n");
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let mut nodes: Vec<Node> = Vec::new();
    // Each channel's node, whether it rotates, and its axis.
    let mut channels: Vec<(usize, bool, usize)> = Vec::new();
    let (mut open, mut next): (Vec<usize>, Option<usize>) = (Vec::new(), None);
    loop {
        let line = lines.next().ok_or_else(|| bad("it has no motion"))?;
        let mut words = line.split_whitespace();
        match words.next().unwrap_or_default().to_ascii_uppercase().as_str() {
            kind @ ("ROOT" | "JOINT" | "END") => {
                let name = if kind == "END" { String::new() } else { words.collect::<Vec<_>>().join(" ") };
                next = Some(nodes.len());
                nodes.push(Node { name, parent: open.last().copied(), rest: Local::IDENTITY, bind: None });
            }
            "{" => open.push(next.take().ok_or_else(|| bad("a brace without a joint"))?),
            "}" => {
                open.pop().ok_or_else(|| bad("too many closing braces"))?;
            }
            "OFFSET" => {
                let node = *open.last().ok_or_else(|| bad("an offset without a joint"))?;
                let mut number = || words.next().and_then(|w| w.parse().ok()).filter(|v: &f32| v.is_finite());
                let offset = (number(), number(), number());
                let (Some(x), Some(y), Some(z)) = offset else { return Err(bad("an incomplete offset")) };
                nodes[node].rest.translation = Vec3::new(x, y, z);
            }
            "CHANNELS" => {
                let node = *open.last().ok_or_else(|| bad("channels without a joint"))?;
                for word in words.skip(1) {
                    let word = word.to_ascii_lowercase();
                    let axis = word.bytes().next().and_then(|c| b"xyz".iter().position(|a| *a == c));
                    let axis = axis.ok_or_else(|| bad(format!("unknown channel {word}")))?;
                    channels.push((node, word.ends_with("rotation"), axis));
                }
            }
            "MOTION" => break,
            _ => {}
        }
    }
    let (mut count, mut step) = (None, 1.0 / 30.0);
    let mut values: Vec<f32> = Vec::new();
    for line in lines {
        let lower = line.to_ascii_lowercase();
        if let Some(number) = lower.strip_prefix("frames:") {
            count = number.trim().parse::<usize>().ok();
        } else if let Some(number) = lower.strip_prefix("frame time:") {
            let time = number.trim().parse::<f64>().ok().filter(|t| t.is_finite() && *t > 1e-5);
            step = time.ok_or_else(|| bad("an unusable frame time"))?;
        } else {
            for word in line.split_whitespace() {
                let value: Option<f32> = word.parse().ok().filter(|v: &f32| v.is_finite());
                values.push(value.ok_or_else(|| bad(format!("{word:.20} is not a number")))?);
            }
        }
    }
    let width = channels.len();
    let frames = values.len().checked_div(width).unwrap_or(0);
    if frames == 0 {
        return Err(Error::NoAnimation);
    }
    let mut warnings = Vec::new();
    if count.is_some_and(|c| c != frames) || values.len() % width != 0 {
        warnings.push(format!("the file has {frames} complete frames, not the number it claims"));
    }
    let mut keyed = vec![false; nodes.len()];
    let mut of_node: Vec<Vec<(usize, bool, usize)>> = vec![Vec::new(); nodes.len()];
    for (column, &(node, turns, axis)) in channels.iter().enumerate() {
        keyed[node] = true;
        of_node[node].push((column, turns, axis));
    }
    let rests: Vec<Local> = nodes.iter().map(|n| n.rest).collect();
    let values = Rc::new(values);
    let at = move |node: usize, frame: usize| -> Local {
        let mut local = rests[node];
        for &(column, turns, axis) in &of_node[node] {
            let value = values[frame * width + column];
            if turns {
                local.rotation *= Quat::from_axis_angle(Vec3::AXES[axis], value.to_radians());
            } else {
                local.translation[axis] = value;
            }
        }
        local
    };
    let sample = move |node: usize, time: f64| {
        let frame = (time / step).clamp(0.0, (frames - 1) as f64);
        // Times that are meant to hit a frame miss it by a rounding error.
        let frame = if (frame - frame.round()).abs() < 1e-3 { frame.round() } else { frame };
        let (a, t) = (at(node, frame as usize), frame.fract() as f32);
        if t == 0.0 {
            return a;
        }
        let b = at(node, (frame as usize + 1).min(frames - 1));
        Local {
            translation: a.translation.lerp(b.translation, t),
            rotation: a.rotation.slerp(b.rotation, t),
            scale: Vec3::ONE,
        }
    };
    let rate = 1.0 / step;
    // Take every second frame of 120, so that no frame is a mix of two.
    let rate = rate / (rate / 61.0).ceil().max(1.0);
    let clip = Clip {
        name: String::new(),
        duration: (frames - 1) as f64 * step,
        rate,
        keyed,
        faces: Vec::new(),
        sample: Box::new(sample),
        warnings,
    };
    Ok(Scene { nodes, bones: None, up: None, clips: vec![clip] })
}
