//! Keeps a smooth song position from the rough ones players report.

use std::time::{Duration, Instant};

use crate::media::Clock;

/// Players that report whole seconds round down, so the true position is up to this much later.
const COARSE_STEP: f64 = 1.0;
/// Disagreements beyond this are a seek, not drift.
const JUMP: f64 = 1.5;
/// After a seek, players that report whole seconds may repeat positions from before it for a moment.
const ECHO_TIME: Duration = Duration::from_millis(2500);
/// Corrections up to this size are spread over the time below, both in seconds. Otherwise,
/// everything that moves with the song would twitch.
const SMALL: f64 = 0.25;
const EASE_TIME: f64 = 0.5;

#[derive(Clone, Copy)]
struct Anchor {
    position: f64,
    at: Instant,
    /// Song seconds per real second; 0 while paused.
    pace: f64,
}

impl Anchor {
    fn position(self, now: Instant) -> f64 {
        self.position + now.saturating_duration_since(self.at).as_secs_f64() * self.pace
    }
}

#[derive(Clone, Copy)]
pub struct SongClock {
    anchor: Anchor,
    /// How far ahead of the anchor we were when it was set. Shrinks to nothing.
    ahead: f64,
    /// Where the song would be had the last seek not happened, and until when to expect echoes.
    before_seek: Option<(Anchor, Instant)>,
}

impl SongClock {
    pub fn new(report: &Clock, now: Instant) -> Self {
        Self {
            anchor: anchor(report.position, report, now),
            ahead: 0.0,
            before_seek: None,
        }
    }

    pub fn position(&self, now: Instant) -> f64 {
        let since = now.saturating_duration_since(self.anchor.at).as_secs_f64();
        let left = 1.0 - (since / EASE_TIME).min(1.0);
        self.anchor.position(now) + self.ahead * left * left * (3.0 - 2.0 * left)
    }

    /// Takes a new report into account, moving only as far as it proves us wrong.
    pub fn update(self, report: &Clock, now: Instant) -> Self {
        let ours = self.anchor.position(now);
        let earliest = report.position;
        let latest = earliest + if report.coarse { COARSE_STEP } else { 0.0 };
        if (earliest - JUMP..=latest + JUMP).contains(&ours) {
            let position = ours.clamp(earliest, latest);
            let ahead = self.position(now) - position;
            return Self {
                anchor: anchor(position, report, now),
                ahead: if ahead.abs() <= SMALL { ahead } else { 0.0 },
                ..self
            };
        }
        let is_echo = report.coarse
            && self.before_seek.is_some_and(|(old, until)| {
                now < until && (old.position(now) - earliest).abs() <= JUMP + COARSE_STEP
            });
        if is_echo {
            return Self {
                anchor: anchor(ours, report, now),
                ahead: self.position(now) - ours,
                ..self
            };
        }
        Self {
            anchor: anchor(earliest, report, now),
            ahead: 0.0,
            before_seek: Some((self.anchor, now + ECHO_TIME)),
        }
    }
}

fn anchor(position: f64, report: &Clock, at: Instant) -> Anchor {
    Anchor {
        position,
        at,
        pace: if report.playing { report.rate } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(position: f64, playing: bool, coarse: bool) -> Clock {
        Clock {
            playing,
            position,
            duration: 300.0,
            rate: 1.0,
            coarse,
        }
    }

    fn after(start: Instant, seconds: f64) -> Instant {
        start + Duration::from_secs_f64(seconds)
    }

    #[test]
    fn finds_the_true_position_behind_whole_second_reports() {
        let start = Instant::now();
        // The app opens 40.7 s into a song; the player says "40", then counts up on the second.
        let mut clock = SongClock::new(&report(40.0, true, true), start);
        for second in 41..45 {
            let now = after(start, f64::from(second) - 40.7);
            clock = clock.update(&report(f64::from(second), true, true), now);
        }
        let error = clock.position(after(start, 10.0)) - 50.7;
        assert!(error.abs() < 0.01, "{error}");
    }

    #[test]
    fn late_or_repeated_reports_do_not_pull_it_back() {
        let start = Instant::now();
        let clock = SongClock::new(&report(8.0, true, true), start);
        // The same second reported again half a second later.
        let clock = clock.update(&report(8.0, true, true), after(start, 0.5));
        assert!((clock.position(after(start, 0.5)) - 8.5).abs() < 1e-6);
    }

    #[test]
    fn trusts_precise_reports_exactly() {
        let start = Instant::now();
        let clock = SongClock::new(&report(10.0, true, false), start);
        let clock = clock.update(&report(10.83, true, false), after(start, 1.0));
        assert!((clock.position(after(start, 2.0)) - 11.83).abs() < 1e-6);
    }

    #[test]
    fn spreads_small_corrections_so_that_nothing_twitches() {
        let start = Instant::now();
        for correction in [-0.2, 0.2] {
            let mut clock = SongClock::new(&report(10.0, true, false), start);
            let mut last = 10.0;
            for frame in 1..=300 {
                let time = f64::from(frame) * 0.01;
                if frame == 100 || frame == 120 {
                    // The second one comes while the first is still being spread.
                    let new = 10.0 + time + correction * if frame == 100 { 0.5 } else { 1.0 };
                    clock = clock.update(&report(new, true, false), after(start, time));
                }
                let position = clock.position(after(start, time));
                assert!((0.0..0.02).contains(&(position - last)), "frame {frame}");
                last = position;
            }
            assert!((last - 13.0 - correction).abs() < 1e-6);
        }
    }

    #[test]
    fn holds_still_while_paused() {
        let start = Instant::now();
        let clock = SongClock::new(&report(10.0, true, true), start);
        let clock = clock.update(&report(12.0, false, true), after(start, 2.4));
        assert!((clock.position(after(start, 60.0)) - 12.4).abs() < 1e-6);
    }

    #[test]
    fn seeking_there_and_back_quickly_works_on_precise_players() {
        let start = Instant::now();
        let clock = SongClock::new(&report(30.5, true, false), start);
        let clock = clock.update(&report(90.2, true, false), after(start, 1.0));
        let clock = clock.update(&report(32.1, true, false), after(start, 2.0));
        assert!((clock.position(after(start, 2.0)) - 32.1).abs() < 1e-6);
    }

    #[test]
    fn follows_a_seek_and_ignores_echoes_of_the_old_position() {
        // Taken from a real Apple Music session: 67, 82, 68, 69, 82, 83.
        let start = Instant::now();
        let mut clock = SongClock::new(&report(67.0, true, true), start);
        for (seconds, position) in [(0.5, 82.0), (1.0, 68.0), (1.6, 69.0)] {
            clock = clock.update(&report(position, true, true), after(start, seconds));
            assert!(clock.position(after(start, seconds)) >= 82.0);
        }
        // Seeking back later, for real, still works at once.
        let clock = clock.update(&report(30.0, true, true), after(start, 20.0));
        assert_eq!(clock.position(after(start, 20.0)), 30.0);
    }
}
