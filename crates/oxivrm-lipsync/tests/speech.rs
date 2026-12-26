//! Checks the library with artificial speech: a buzz like that of the vocal
//! cords, colored by the resonances that make each vowel.

use std::f32::consts::PI;

use oxivrm_lipsync::{LipSync, analyze};

/// Resonances of a, i, u, e and o in Hz, for a male voice.
const VOWELS: [[f32; 3]; 5] = [
    [750.0, 1200.0, 2500.0],
    [290.0, 2250.0, 3000.0],
    [320.0, 1300.0, 2300.0], // As in Japanese and most English. Further back it sounds like o.
    [450.0, 1950.0, 2600.0],
    [480.0, 850.0, 2500.0],
];

/// Half a second of silence, 0.3 s of each vowel, and half a second of silence.
fn speech(rate: u32) -> Vec<f32> {
    let rate = rate as f32;
    let silence = vec![0.0; (rate * 0.5) as usize];
    let mut out = silence.clone();
    let mut phase = 0.0;
    for vowel in VOWELS {
        let len = (rate * 0.3) as usize;
        let mut resonators = vowel.map(|hz| (hz, [0.0f32; 2]));
        out.extend((0..len).map(|i| {
            let time = i as f32 / len as f32;
            phase += (130.0 - 20.0 * time) / rate;
            // Harmonics up to 5 kHz at any rate, each weaker than the one below.
            let buzz: f32 = (1..40).map(|k| (2.0 * PI * phase * k as f32).sin() / k as f32).sum();
            let mut sound = buzz;
            for (hz, [last, before]) in &mut resonators {
                let width = 50.0 + *hz * 0.04;
                let r = (-PI * width / rate).exp();
                let (b, c) = (2.0 * r * (2.0 * PI * *hz / rate).cos(), -r * r);
                sound = (1.0 - b - c) * sound + b * *last + c * *before;
                (*before, *last) = (*last, sound);
            }
            sound * 0.3 * (time * 10.0).min(1.0).min((1.0 - time) * 10.0)
        }));
    }
    out.extend(silence);
    out
}

fn strongest(shape: [f32; 5]) -> usize {
    (0..5).max_by(|a, b| shape[*a].total_cmp(&shape[*b])).unwrap()
}

#[test]
fn recognizes_vowels_at_every_sample_rate() {
    for rate in [16000, 22050, 44100, 48000] {
        let track = analyze(&speech(rate), rate, 1);
        let heard: Vec<_> = (0..5).map(|i| strongest(track.shape_at(0.68 + 0.3 * i as f32))).collect();
        assert_eq!(heard, [0, 1, 2, 3, 4], "at {rate}");
        for quiet in [0.2, 0.4, 2.3] {
            assert!(track.shape_at(quiet).iter().sum::<f32>() < 0.1, "open at {quiet} s and {rate}");
        }
    }
}

#[test]
fn volume_hardly_matters() {
    let sound = speech(16000);
    let shapes = |volume: f32| {
        let track = analyze(&sound.iter().map(|s| s * volume).collect::<Vec<_>>(), 16000, 1);
        (0..5).map(|i| strongest(track.shape_at(0.68 + 0.3 * i as f32))).collect::<Vec<_>>()
    };
    assert_eq!(shapes(1.0), shapes(0.1));
}

#[test]
fn pieces_and_channels_do_not_matter() {
    let sound = speech(16000);
    let whole = analyze(&sound, 16000, 1);
    let stereo: Vec<f32> = sound.iter().flat_map(|s| [*s, *s]).collect();
    let mut live = LipSync::new(16000, 2);
    for piece in stereo.chunks(333) {
        live.push(piece);
    }
    live.finish();
    assert_eq!(live.track().end(), whole.end());
    for i in 0..250 {
        assert_eq!(live.track().shape_at(i as f32 / 100.0), whole.shape_at(i as f32 / 100.0));
    }
}

#[test]
fn covers_all_of_the_sound_and_nothing_else() {
    let track = analyze(&speech(16000), 16000, 1);
    assert!((2.5..2.56).contains(&track.end()), "{}", track.end());
    for outside in [-1.0, 100.0, f32::NAN, f32::INFINITY] {
        assert_eq!(track.shape_at(outside), [0.0; 5]);
    }
    assert_eq!(analyze(&[], 16000, 1).shape_at(0.0), [0.0; 5]);
}

#[test]
fn forgetting_keeps_the_rest_in_place() {
    let whole = analyze(&speech(16000), 16000, 1);
    let mut rest = whole.clone();
    rest.forget_before(1.0);
    rest.forget_before(0.5);
    assert_eq!(rest.shape_at(0.6), [0.0; 5]);
    assert_eq!(rest.shape_at(1.3), whole.shape_at(1.3));
    assert_eq!(rest.end(), whole.end());
}

#[test]
fn starts_over_after_a_reset() {
    let sound = speech(16000);
    let mut lipsync = LipSync::new(16000, 1);
    lipsync.push(&sound[..20000]);
    lipsync.reset();
    lipsync.push(&sound);
    lipsync.finish();
    let whole = analyze(&sound, 16000, 1);
    assert!((0..250).all(|i| lipsync.track().shape_at(i as f32 / 100.0) == whole.shape_at(i as f32 / 100.0)));
}

#[test]
fn survives_strange_sound() {
    let strange = [f32::NAN, f32::INFINITY, -1e30, 0.0].repeat(4000);
    for (rate, channels) in [(16000, 1), (0, 0), (192_000, 7)] {
        let track = analyze(&strange, rate, channels);
        assert!((0..100).all(|i| track.shape_at(i as f32 / 50.0).iter().all(|w| (0.0..=1.0).contains(w))));
    }
}

#[test]
fn steady_noise_keeps_the_mouth_shut() {
    let mut seed = 1u32;
    let noise: Vec<f32> = (0..48000)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed as f32 / u32::MAX as f32 - 0.5) * 0.05
        })
        .collect();
    let track = analyze(&noise, 16000, 1);
    let open = (50..290).filter(|i| track.shape_at(*i as f32 / 100.0).iter().sum::<f32>() > 0.15).count();
    assert!(open < 5, "open for {open} of 240 moments");
}

#[test]
fn a_damaged_sample_rate_does_not_fill_the_memory() {
    let mut lipsync = LipSync::new(u32::MAX, 1);
    lipsync.push(&[0.1; 1000]);
    lipsync.finish();
}

#[test]
fn the_mouth_stays_open_when_old_sound_is_forgotten() {
    let mut lipsync = LipSync::new(16000, 1);
    let sound = speech(16000);
    let mut pieces = sound.chunks(160);
    while lipsync.shape().iter().sum::<f32>() < 0.3 {
        lipsync.push(pieces.next().unwrap());
    }
    let shape = lipsync.shape();
    let end = lipsync.track().end();
    lipsync.track_mut().forget_before(end + 1.0);
    assert_eq!((lipsync.shape(), lipsync.track().end()), (shape, end));
}
