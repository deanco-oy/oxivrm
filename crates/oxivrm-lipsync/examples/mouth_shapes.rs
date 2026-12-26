//! Prints the mouth shapes of a sound file, 25 times per second:
//! `cargo run --release -p oxivrm-lipsync --example mouth_shapes -- voice.wav`

use std::{error::Error, time::Instant};

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args().nth(1).ok_or("pass a .wav file")?;
    let mut file = hound::WavReader::open(path)?;
    let spec = file.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => file.samples().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let full = (1u32 << (spec.bits_per_sample - 1)) as f32;
            file.samples::<i32>().map(|s| s.map(|s| s as f32 / full)).collect::<Result<_, _>>()?
        }
    };
    let start = Instant::now();
    let track = oxivrm_lipsync::analyze(&samples, spec.sample_rate, spec.channels.into());
    let took = start.elapsed();
    println!(" time  aa   ih   ou   ee   oh");
    for frame in 0..(track.end() * 25.0) as usize {
        let time = frame as f32 / 25.0;
        let shape = track.shape_at(time);
        let numbers = shape.map(|w| if w < 0.05 { " .  ".into() } else { format!("{w:.2}") }).join(" ");
        println!("{time:5.2}  {numbers}  {}", "#".repeat((shape.iter().sum::<f32>() * 20.0) as usize));
    }
    eprintln!("{:.1} s of sound took {:.1} ms", track.end(), took.as_secs_f64() * 1000.0);
    Ok(())
}
