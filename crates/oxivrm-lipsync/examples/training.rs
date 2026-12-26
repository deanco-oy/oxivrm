//! Part of `tools/lipsync-training`: runs the library for the Python scripts.
//! `training features` measures sound as the model hears it, and `training
//! shapes` finds the mouth shapes. Reads clips from stdin as sample rate, length
//! (both `u32`) and `f32` samples, and answers each with the number of frames
//! and their `f32` values.

use std::io::{self, Read, Write};

#[allow(dead_code)]
#[path = "../src/features.rs"]
mod features;

fn main() -> io::Result<()> {
    let shapes = std::env::args().nth(1).is_some_and(|what| what == "shapes");
    let (mut input, mut output) = (io::stdin().lock(), io::BufWriter::new(io::stdout().lock()));
    let mut head = [0; 8];
    while input.read_exact(&mut head).is_ok() {
        let number = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
        let mut bytes = vec![0; number(4) as usize * 4];
        input.read_exact(&mut bytes)?;
        let samples = bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()));
        let frames: Vec<Vec<f32>> = if shapes {
            let track = oxivrm_lipsync::analyze(&samples.collect::<Vec<_>>(), number(0), 1);
            (0..(track.end() * 100.0) as usize)
                .map(|i| track.shape_at(i as f32 / 100.0 + 0.0125).to_vec())
                .collect()
        } else {
            let mut listener = features::Listener::new(number(0));
            samples
                .filter_map(|sample| {
                    listener.push(sample);
                    listener.next().map(|frame| frame.to_vec())
                })
                .collect()
        };
        output.write_all(&(frames.len() as u32).to_le_bytes())?;
        for value in frames.iter().flatten() {
            output.write_all(&value.to_le_bytes())?;
        }
        output.flush()?;
    }
    Ok(())
}
