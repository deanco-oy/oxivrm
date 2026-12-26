//! What a face does on its own: speaking and blinking.

use crate::{
    expression::Preset,
    motion::{Random, approach, per_second},
};

/// One mouth shape of a spoken text. A speech engine that reports the timing of
/// its phonemes or visemes gives you what you need to fill these in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MouthCue {
    /// Start in seconds from the beginning of the audio.
    pub start: f32,
    /// End in seconds.
    pub end: f32,
    /// [`Preset::Aa`], `Ih`, `Ou`, `Ee` or `Oh`. Anything else closes the mouth.
    pub shape: Preset,
    /// How far the mouth opens, from 0 to 1.
    pub strength: f32,
}

/// Lip sync. Takes mouth shapes and moves the mouth smoothly between them.
///
/// Call [`speak`](Self::speak) or [`follow`](Self::follow) every frame while
/// there is sound. Soon after the last call the mouth closes, and animations
/// get it back.
#[derive(Debug, Clone)]
pub struct Mouth {
    /// Seconds in which the mouth gets most of the way to a wider shape.
    pub opening: f32,
    /// The same for a smaller shape.
    pub closing: f32,
    /// How many seconds [`follow`](Self::follow) looks ahead, to make up for the
    /// time the mouth takes to move.
    pub ahead: f32,
    shape: [f32; 5],
    goal: [f32; 5],
    /// Seconds since the last call.
    silent: f32,
    presence: f32,
}

impl Default for Mouth {
    fn default() -> Self {
        let silent = f32::INFINITY;
        Self {
            opening: 0.03,
            closing: 0.06,
            ahead: 0.04,
            shape: [0.0; 5],
            goal: [0.0; 5],
            silent,
            presence: 0.0,
        }
    }
}

impl Mouth {
    /// Seconds without a call after which speech counts as over.
    const PATIENCE: f32 = 0.2;

    /// Sets the mouth shape for this moment, as weights for aa, ih, ou, ee and
    /// oh. If you only know how loud the sound is, use `[loudness, 0.0, ..]`.
    pub fn speak(&mut self, shape: [f32; 5]) {
        let clean = shape.map(|w| if w > 0.0 { w.min(1.0) } else { 0.0 });
        // Two full vowels at once would open the mouth too far.
        let sum = clean.iter().sum::<f32>().max(1.0);
        (self.goal, self.silent) = (clean.map(|w| w / sum), 0.0);
    }

    /// Takes the shape from cues that are sorted by time. `position` is how far
    /// the audio has played, in seconds. Ask the audio player for it instead of
    /// counting time yourself, so that mouth and voice stay together.
    pub fn follow(&mut self, cues: &[MouthCue], position: f32) {
        let time = position + self.ahead;
        let next = cues.partition_point(|cue| cue.start <= time);
        let mut shape = [0.0; 5];
        if let Some(cue) = next.checked_sub(1).map(|i| cues[i]).filter(|cue| time < cue.end) {
            use Preset::*;
            if let Some(i) = [Aa, Ih, Ou, Ee, Oh].iter().position(|p| *p == cue.shape) {
                shape[i] = cue.strength;
            }
        }
        self.speak(shape);
    }

    pub(crate) fn update(&mut self, dt: f32) {
        let speaking = self.silent < Self::PATIENCE;
        self.silent += dt;
        if !speaking {
            self.goal = [0.0; 5];
        }
        for (shape, goal) in self.shape.iter_mut().zip(self.goal) {
            let seconds = if goal > *shape { self.opening } else { self.closing };
            *shape += (goal - *shape) * (1.0 - (-dt / seconds.max(1e-4)).exp());
        }
        let sum = self.shape.iter().sum::<f32>();
        if sum > 1.0 {
            self.shape = self.shape.map(|w| w / sum);
        }
        self.presence = approach(self.presence, f32::from(speaking), per_second(0.1), dt);
    }

    /// How much of the mouth belongs to speech, from 0 to 1.
    pub(crate) fn presence(&self) -> f32 {
        self.presence
    }

    pub(crate) fn shape(&self) -> [f32; 5] {
        self.shape
    }
}

/// Blinks at irregular moments.
#[derive(Debug, Clone)]
pub struct Blinking {
    /// Shortest time between two blinks, in seconds.
    pub shortest: f32,
    /// Longest time between two blinks.
    pub longest: f32,
    random: Random,
    /// Seconds until the next blink begins. Negative during a blink.
    wait: f32,
}

impl Default for Blinking {
    fn default() -> Self {
        Self::new(1)
    }
}

impl Blinking {
    const CLOSE: f32 = 0.06;
    const SHUT: f32 = 0.03;
    const OPEN: f32 = 0.14;

    /// The same seed blinks at the same moments. Give avatars that stand
    /// together different ones.
    pub fn new(seed: u64) -> Self {
        let mut blinking = Self { shortest: 1.5, longest: 6.0, random: Random::new(seed), wait: 0.0 };
        blinking.wait = blinking.pause();
        blinking
    }

    /// Blinks now, if not already doing so.
    pub fn blink(&mut self) {
        self.wait = self.wait.min(0.0);
    }

    fn pause(&mut self) -> f32 {
        let shortest = self.shortest.max(0.0);
        self.random.between(shortest, self.longest.max(shortest))
    }

    /// Returns how far the eyes are closed.
    pub(crate) fn update(&mut self, dt: f32) -> f32 {
        self.wait -= dt;
        let into = -self.wait;
        let opened = 1.0 - (into - Self::CLOSE - Self::SHUT).max(0.0) / Self::OPEN;
        if opened <= 0.0 {
            self.wait = self.pause();
            return 0.0;
        }
        let closed = (into / Self::CLOSE).clamp(0.0, 1.0).min(opened);
        closed * closed * (3.0 - 2.0 * closed)
    }
}
