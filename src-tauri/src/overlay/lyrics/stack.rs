//! Words stacked on top of each other: when each one lands, and how the others make room.
//! Shared by all styles that show a few big words at a time.

use super::{Placed, Rgb, Stage, WHITE, block::ICON_GAP, mix};

/// A word starts to appear this long before it is sung, so that it is there in time.
pub const LEAD: f32 = 0.1;
/// How long a finished line takes to fade once the next one starts.
pub const FADE: f32 = 0.15;
/// How small a word is as it appears, and how fast it lands.
const NEW_SCALE: f32 = 0.55;
const NEW_FADE: f32 = 0.08;
pub const LAND: Spring = Spring {
    pace: 34.0,
    damping: 0.72,
};
/// How the stack moves to make room.
pub const SLIDE: Spring = Spring {
    pace: 27.0,
    damping: 0.85,
};
/// The oldest word shrinks this much as it makes way.
const OLD_SCALE: f32 = 0.6;
const OLD_FADE: f32 = 0.11;
/// Strength of the shadow around words. Enough to read them on white.
pub const SHADOW: f32 = 0.7;
/// Height of the box around a word, and how far it sits below the middle of the word's row, so
/// that the tails of letters such as "y" fit in. Relative to the font size.
pub const BOX_HEIGHT: f32 = 1.2;
pub const BOX_LOWER: f32 = 0.09;
/// How much white is in the album's color, for words that are no longer sung.
const TINT_WHITE: f32 = 0.55;

/// A word that is on screen.
#[derive(Debug, PartialEq)]
pub struct Standing {
    pub word: usize,
    /// From the middle of the stack to the middle of the word, in the unit of the heights.
    pub y: f32,
    pub scale: f32,
    pub alpha: f32,
    /// Whether it is the newest.
    pub current: bool,
}

/// The words that are up at this moment, oldest first. At most `most` at rest.
/// `starts` says when each one is sung.
pub fn standing(starts: &[f32], heights: &[f32], most: usize, time: f32) -> Vec<Standing> {
    let since = |word: usize| time - (starts[word] - LEAD);
    let arrived = starts.partition_point(|start| start - LEAD <= time);
    let bottoms: Vec<f32> = heights
        .iter()
        .scan(0.0, |bottom, height| {
            *bottom += height;
            Some(*bottom)
        })
        .collect();
    let top = |word: usize| bottoms[word] - heights[word];
    // The middle of what is up, gliding on as words arrive.
    let middle = |arrived: usize| {
        let (mut middle, mut last) = (0.0, 0.0);
        for (word, bottom) in bottoms[..arrived].iter().enumerate() {
            let first = (word + 1).saturating_sub(most);
            let next = (top(first) + bottom) / 2.0;
            let share = if word == 0 {
                1.0
            } else {
                SLIDE.at(since(word))
            };
            middle += (next - last) * share;
            last = next;
        }
        middle
    };
    (0..arrived)
        .filter_map(|word| {
            // The word that pushes this one out. It stays behind, so the stack slides over it.
            let pushed_by = word + most;
            let leaving = if pushed_by < arrived {
                since(pushed_by) / OLD_FADE
            } else {
                0.0
            };
            (leaving < 1.0).then(|| Standing {
                word,
                y: top(word) + heights[word] / 2.0 - middle(arrived.min(pushed_by)),
                scale: (NEW_SCALE + (1.0 - NEW_SCALE) * LAND.at(since(word)))
                    * (1.0 - (1.0 - OLD_SCALE) * leaving),
                alpha: (since(word) / NEW_FADE).min(1.0) * (1.0 - leaving),
                current: word + 1 == arrived,
            })
        })
        .collect()
}

/// The one color of all words that are no longer sung.
pub fn tint(accent: Rgb) -> Rgb {
    mix(accent, WHITE, TINT_WHITE)
}

/// For words on a light box.
pub fn dark(accent: Rgb) -> Rgb {
    accent.map(|v| 0.09 * v)
}

/// Draws a word in a box with a shadow. `place` turns pixels around the word's middle into pixels
/// on the screen.
pub fn draw_boxed(
    stage: &Stage,
    word: &Placed,
    em: f32,
    padding: f32,
    alpha: f32,
    place: impl Fn([f32; 2]) -> [f32; 2],
) {
    let half = [
        word.sprite.width / 2.0 + padding * em,
        BOX_HEIGHT * em / 2.0,
    ];
    let lower = |by: f32| move |[x, y]: [f32; 2]| [x, y + by * BOX_LOWER * em];
    let (shadow, face) = (lower(1.6), lower(1.0));
    stage.fill(half, 0.4 * em, [0.0; 3], 0.4 * alpha, |p| place(shadow(p)));
    stage.fill(half, 0.0, WHITE, alpha, |p| place(face(p)));
    stage.text(&word.sprite, [0.0; 3], alpha, place);
}

/// Draws the word's icon beside it, `scale` times its own size.
pub fn draw_icon(
    stage: &Stage,
    word: &Placed,
    em: f32,
    scale: f32,
    after: bool,
    alpha: f32,
    place: impl Fn([f32; 2]) -> [f32; 2],
) {
    let Some(icon) = &word.icon else { return };
    let away = (word.sprite.width + icon.width * scale) / 2.0 + 2.0 * ICON_GAP * em;
    let middle = [if after { away } else { -away }, BOX_LOWER * em];
    let place = |[x, y]: [f32; 2]| place([middle[0] + scale * x, middle[1] + scale * y]);
    stage.shadow(icon, SHADOW * alpha, place);
    stage.text(icon, WHITE, alpha, place);
}

/// Moves from 0 to 1 and settles there, a little past it first.
pub struct Spring {
    pub pace: f32,
    /// Below 1; lower bounces more.
    pub damping: f32,
}

impl Spring {
    pub fn at(&self, time: f32) -> f32 {
        if time <= 0.0 {
            return 0.0;
        }
        let swing = self.pace * (1.0 - self.damping * self.damping).sqrt();
        let fade = self.damping * self.pace;
        1.0 - (-fade * time).exp() * ((swing * time).cos() + fade / swing * (swing * time).sin())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Five words, one each second.
    fn up(most: usize, time: f32) -> Vec<Standing> {
        standing(&[1.0, 2.0, 3.0, 4.0, 5.0], &[1.0; 5], most, time)
    }

    fn rows(standing: &[Standing]) -> Vec<(usize, f32)> {
        standing
            .iter()
            .map(|s| (s.word, (s.y * 100.0).round() / 100.0))
            .collect()
    }

    #[test]
    fn stays_centered_as_words_arrive_and_leave() {
        assert!(up(3, 0.5).is_empty());
        assert_eq!(rows(&up(3, 1.8)), [(0, 0.0)]);
        assert_eq!(rows(&up(3, 2.8)), [(0, -0.5), (1, 0.5)]);
        assert_eq!(rows(&up(3, 3.8)), [(0, -1.0), (1, 0.0), (2, 1.0)]);
        assert_eq!(rows(&up(3, 4.8)), [(1, -1.0), (2, 0.0), (3, 1.0)]);
        assert_eq!(rows(&up(3, 60.0)), [(2, -1.0), (3, 0.0), (4, 1.0)]);
    }

    #[test]
    fn words_land_in_time_and_only_the_newest_is_current() {
        let at_the_beat = up(3, 2.0);
        assert!(at_the_beat[1].scale > 0.95 && at_the_beat[1].alpha == 1.0);
        let current: Vec<bool> = at_the_beat.iter().map(|s| s.current).collect();
        assert_eq!(current, [false, true]);
    }

    #[test]
    fn nothing_jumps_from_one_frame_to_the_next() {
        let mut before: Vec<Standing> = Vec::new();
        for ms in 800..6000 {
            let now = up(3, ms as f32 / 1000.0);
            for word in &now {
                match before.iter().find(|b| b.word == word.word) {
                    Some(b) => assert!(
                        (word.y - b.y).abs() < 0.03 && (word.alpha - b.alpha).abs() < 0.03,
                        "at {ms} ms: {b:?} to {word:?}"
                    ),
                    None => assert!(word.alpha < 0.03, "at {ms} ms: {word:?}"),
                }
            }
            for gone in &before {
                let stays = now.iter().any(|n| n.word == gone.word);
                assert!(stays || gone.alpha < 0.03, "at {ms} ms: {gone:?}");
            }
            before = now;
        }
    }

    #[test]
    fn springs_overshoot_slightly_then_settle() {
        for spring in [LAND, SLIDE] {
            let peak = (0..100)
                .map(|i| spring.at(i as f32 / 100.0))
                .fold(0.0, f32::max);
            assert!((1.0..1.06).contains(&peak), "{peak}");
            assert!((spring.at(1.0) - 1.0).abs() < 0.001);
        }
    }
}
