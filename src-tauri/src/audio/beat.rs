//! Finds beats in a stream of samples by watching for sudden rises in the bass.

use std::{collections::VecDeque, f32::consts::TAU};

/// Bass needs very few samples per second.
pub const SAMPLE_RATE: u32 = 8000;
/// 48 ms of sound per measurement: long enough to tell bass notes apart.
const WINDOW: usize = 384;
/// A new measurement every 10 ms.
const HOP: usize = 80;
/// Multiples of 20.8 Hz (one cycle per window), covering 42 to 167 Hz: kick drums and bass.
const FIRST_BIN: usize = 2;
const BINS: usize = 7;
/// Compare with the measurement this many hops ago; one hop is too short for a kick to build up.
const LAG: usize = 2;

/// Rises are judged against the strongest recent one, so volume doesn't matter.
const REFERENCE_SECONDS: f32 = 5.0;
/// Quietest rise that still counts, about -50 dB. Anything below is noise.
const REFERENCE_FLOOR: f32 = 0.003;
/// Share of the strongest recent rise that a sound must reach to count as a beat.
const GATE: f32 = 0.3;
/// Real sound stays within 1; far larger values would upset the reference for good.
const MAX_SAMPLE: f32 = 8.0;

pub struct Detector {
    /// Samples not yet measured.
    pending: Vec<f32>,
    /// For each sample in a window, a cosine and sine per bin, faded at both ends.
    waves: Vec<[(f32, f32); BINS]>,
    /// The last few measurements, oldest first.
    recent: VecDeque<[f32; BINS]>,
    reference: f32,
}

impl Detector {
    pub fn new() -> Self {
        let waves = (0..WINDOW)
            .map(|i| {
                let turn = i as f32 / WINDOW as f32;
                // Scaled so that a full-volume tone measures about 1.
                let fade = (1.0 - (TAU * turn).cos()) * 2.0 / WINDOW as f32;
                std::array::from_fn(|bin| {
                    let angle = TAU * turn * (FIRST_BIN + bin) as f32;
                    (fade * angle.cos(), fade * angle.sin())
                })
            })
            .collect();
        Self {
            pending: Vec::new(),
            waves,
            recent: VecDeque::new(),
            reference: REFERENCE_FLOOR,
        }
    }

    /// Returns the strongest beat in these samples, from 0 (none) to 1.
    pub fn push(&mut self, samples: &[f32]) -> f32 {
        self.pending.extend(samples.iter().map(|s| {
            if s.is_finite() {
                s.clamp(-MAX_SAMPLE, MAX_SAMPLE)
            } else {
                0.0
            }
        }));
        let mut strongest = 0.0_f32;
        let mut start = 0;
        while let Some(window) = self.pending.get(start..start + WINDOW) {
            let bass = self.measure(window);
            strongest = strongest.max(self.beat_strength(bass));
            start += HOP;
        }
        self.pending.drain(..start);
        strongest
    }

    /// Loudness of each bass frequency. Computing just these few directly is cheaper than an FFT.
    fn measure(&self, window: &[f32]) -> [f32; BINS] {
        let mut sums = [(0.0, 0.0); BINS];
        for (sample, waves) in window.iter().zip(&self.waves) {
            for (sum, wave) in sums.iter_mut().zip(waves) {
                sum.0 += sample * wave.0;
                sum.1 += sample * wave.1;
            }
        }
        sums.map(|(x, y)| x.hypot(y))
    }

    fn beat_strength(&mut self, bass: [f32; BINS]) -> f32 {
        self.recent.push_back(bass);
        if self.recent.len() <= LAG {
            return 0.0;
        }
        let before = self.recent.pop_front().unwrap_or(bass);
        let rise: f32 = bass
            .iter()
            .zip(before)
            .map(|(now, then)| (now - then).max(0.0))
            .sum();
        let decay = (-(HOP as f32) / SAMPLE_RATE as f32 / REFERENCE_SECONDS).exp();
        self.reference = (self.reference * decay).max(rise).max(REFERENCE_FLOOR);
        ((rise / self.reference - GATE) / (1.0 - GATE)).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = SAMPLE_RATE as f32;

    /// A drum hit every `gap` seconds: a sine that drops from 120 to 50 Hz and dies away.
    fn kicks(seconds: f32, gap: f32) -> Vec<f32> {
        (0..(seconds * RATE) as usize)
            .map(|i| {
                let t = (i as f32 / RATE) % gap;
                0.8 * (TAU * (50.0 * t + 1.75 * (1.0 - (-t / 0.025).exp()))).sin()
                    * (-t / 0.09).exp()
            })
            .collect()
    }

    fn tone(seconds: f32, hz: f32, volume: f32) -> Vec<f32> {
        (0..(seconds * RATE) as usize)
            .map(|i| volume * (TAU * hz * i as f32 / RATE).sin())
            .collect()
    }

    fn add(a: Vec<f32>, b: Vec<f32>) -> Vec<f32> {
        a.into_iter().zip(b).map(|(x, y)| x + y).collect()
    }

    /// Start times of beats, merging measurements that belong to the same hit.
    fn beats(samples: &[f32]) -> Vec<f32> {
        let mut detector = Detector::new();
        let mut found: Vec<f32> = Vec::new();
        for (i, chunk) in samples.chunks(HOP).enumerate() {
            let now = (i * HOP) as f32 / RATE;
            if detector.push(chunk) > 0.2 && found.last().is_none_or(|last| now - last > 0.12) {
                found.push(now);
            }
        }
        found
    }

    fn assert_on_beat(found: &[f32], gap: f32, expected: usize) {
        assert_eq!(found.len(), expected, "{found:.2?}");
        for time in found {
            let late = time % gap;
            assert!(late < 0.07, "beat at {time:.3}s is {late:.3}s late");
        }
    }

    #[test]
    fn finds_every_kick_on_time() {
        assert_on_beat(&beats(&kicks(8.0, 0.5)), 0.5, 16);
        assert_on_beat(&beats(&kicks(8.0, 0.34)), 0.34, 24);
    }

    #[test]
    fn hears_kicks_through_a_held_bass_note_and_treble() {
        let busy = add(
            kicks(8.0, 0.5),
            add(tone(8.0, 98.0, 0.25), tone(8.0, 2500.0, 0.4)),
        );
        assert_on_beat(&beats(&busy), 0.5, 16);
    }

    #[test]
    fn works_the_same_at_low_volume() {
        let quiet: Vec<f32> = kicks(8.0, 0.5).iter().map(|s| s * 0.03).collect();
        assert_on_beat(&beats(&quiet), 0.5, 16);
    }

    #[test]
    fn recovers_when_a_loud_song_turns_quiet() {
        let quiet = kicks(20.0, 0.5).iter().map(|s| s * 0.1).collect::<Vec<_>>();
        let song: Vec<f32> = kicks(4.0, 0.5).into_iter().chain(quiet).collect();
        let late_beats = beats(&song).into_iter().filter(|t| *t > 18.0).count();
        assert_eq!(late_beats, 12);
    }

    #[test]
    fn stays_calm_without_beats() {
        assert!(beats(&vec![0.0; 40_000]).is_empty());
        assert!(beats(&tone(8.0, 80.0, 0.5)).is_empty(), "held note");
        assert!(
            beats(&tone(8.0, 80.0, 0.0005)).is_empty(),
            "background hiss level"
        );
    }

    #[test]
    fn does_not_care_how_samples_are_chunked() {
        let song = kicks(3.0, 0.5);
        let strongest = |size: usize| {
            let mut detector = Detector::new();
            song.chunks(size)
                .map(|c| detector.push(c))
                .fold(0.0, f32::max)
        };
        assert_eq!(strongest(1), strongest(777));
        assert!(strongest(777) > 0.9);
    }

    #[test]
    fn survives_invalid_samples() {
        let mut detector = Detector::new();
        detector.push(&[f32::NAN, f32::INFINITY, f32::MAX, f32::MIN].repeat(WINDOW));
        let strongest = kicks(20.0, 0.5)
            .chunks(HOP)
            .skip(15 * SAMPLE_RATE as usize / HOP)
            .map(|c| detector.push(c))
            .fold(0.0, f32::max);
        assert!(strongest > 0.9, "{strongest}");
    }
}
