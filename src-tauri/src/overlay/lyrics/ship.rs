//! A stack of big words, each with a size, tilt and turn of its own, on a wall that drifts in 3D.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Placed, WHITE, scatter, smooth,
    stack::{self, standing},
};

/// Of the largest words. Everything else is relative to this.
const FONT_SIZE: f32 = 94.0;
const MOST_WORDS: usize = 5;
/// Sizes of little words such as "in" and "the", and of the others.
const SHORT_SIZE: f32 = 0.66;
const SIZES: [f32; 2] = [0.8, 1.0];
/// Height of a row, relative to its word's size.
const ROW: f32 = 1.12;
/// How far words stand from the middle, at most.
const STAGGER: f32 = 0.75;
/// Longest a word may get, as a share of the screen's width and relative to the font size. Longer
/// ones could reach past the viewer as they turn.
const MAX_WIDTH: f32 = 0.6;
const MAX_LENGTH: f32 = 12.0;

/// How far words are tilted and turned at most, in radians.
const TILT: f32 = 0.075;
const TURN: f32 = 0.3;
/// The wall leans its top toward the viewer, and drifts around that.
const LEAN: f32 = 0.3;
const DRIFT: [f32; 2] = [0.05, 0.13];
/// Distance of the viewer from the wall.
const DISTANCE: f32 = 9.0;

/// How much more room a line's key word gets, for its box.
const KEY_ROW: f32 = 1.12;
const BOX_PADDING: f32 = 0.16;

pub struct Ship {
    font: Font,
}

impl Ship {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, FONT_SIZE * scale)?,
        })
    }
}

impl Look for Ship {
    fn font(&self) -> &Font {
        &self.font
    }

    fn layout(&self) -> Layout {
        Layout::stacked()
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn draw(&self, frame: &Frame) {
        for visit in frame.visits {
            if let Some(block) = frame.blocks.get(&visit.line) {
                let level = frame.level * smooth(visit.left / stack::FADE);
                self.draw_line(frame, visit.line, &block.words, block.key, level);
            }
        }
    }
}

impl Ship {
    fn draw_line(
        &self,
        frame: &Frame,
        line: usize,
        words: &[Placed],
        key: Option<usize>,
        level: f32,
    ) {
        let (stage, em) = (frame.stage, self.font.size);
        let sizes: Vec<f32> = words
            .iter()
            .enumerate()
            .map(|(i, word)| {
                let size = if word.short {
                    SHORT_SIZE
                } else {
                    SIZES[0] + (SIZES[1] - SIZES[0]) * scatter(line, 4 * i)
                };
                size.min((MAX_WIDTH * frame.size[0]).min(MAX_LENGTH * em) / word.sprite.width)
            })
            .collect();
        let heights: Vec<f32> = sizes
            .iter()
            .enumerate()
            .map(|(i, size)| size * em * ROW * if key == Some(i) { KEY_ROW } else { 1.0 })
            .collect();
        let starts: Vec<f32> = words.iter().map(|w| w.start).collect();
        let wall = Turn::wall(frame.time);
        let shown: Vec<_> = standing(&starts, &heights, MOST_WORDS, frame.time)
            .into_iter()
            .map(|word| {
                let own = |n: usize| 2.0 * scatter(line, 4 * word.word + n) - 1.0;
                let place = Place::new(
                    frame.size,
                    [own(1) * STAGGER * em, word.y],
                    sizes[word.word] * word.scale,
                    Turn::word(own(2) * TILT, own(3) * TURN).then(&wall),
                    &wall,
                    DISTANCE * em,
                );
                (word, place)
            })
            .collect();

        let half = |word: usize| {
            [
                words[word].sprite.width / 2.0 + BOX_PADDING * em,
                stack::BOX_HEIGHT * em / 2.0,
            ]
        };
        let lower = stack::BOX_LOWER * em;
        // All shadows first, so none falls on a neighboring word.
        for (word, place) in &shown {
            let alpha = word.alpha * level;
            if key == Some(word.word) {
                let softness = 0.5 * em;
                stage.fill(
                    half(word.word),
                    softness,
                    [0.0; 3],
                    0.4 * alpha,
                    |[x, y]| place.at([x, y + 1.6 * lower]),
                );
            } else {
                stage.shadow(&words[word.word].sprite, stack::SHADOW * alpha, |p| {
                    place.at(p)
                });
            }
        }
        for (word, place) in &shown {
            let alpha = word.alpha * level;
            let sprite = &words[word.word].sprite;
            let color = if word.current {
                WHITE
            } else {
                stack::tint(frame.accents[0])
            };
            if key == Some(word.word) {
                stage.fill(half(word.word), 0.0, color, alpha, |[x, y]| {
                    place.at([x, y + lower])
                });
                let dark = stack::dark(frame.accents[0]);
                stage.text(sprite, dark, alpha, |p| place.at(p));
            } else {
                stage.text(sprite, color, alpha, |p| place.at(p));
            }
        }
    }
}

/// Where the directions right and down point after turning, with z toward the viewer.
struct Turn {
    right: [f32; 3],
    down: [f32; 3],
}

impl Turn {
    /// Tilted like a picture on a wall, then turned around its upright axis.
    fn word(tilt: f32, turn: f32) -> Self {
        let (sin, cos) = tilt.sin_cos();
        let (away, across) = turn.sin_cos();
        Self {
            right: [cos * across, sin, cos * away],
            down: [-sin * across, cos, -sin * away],
        }
    }

    fn wall(time: f32) -> Self {
        let lean = LEAN + DRIFT[0] * (0.43 * time).sin();
        let turn = DRIFT[1] * (0.31 * time).sin();
        let (toward, down) = lean.sin_cos();
        let (away, across) = turn.sin_cos();
        // Up is negative and leans toward the viewer.
        Self {
            right: [across, 0.0, away],
            down: [toward * away, down, -toward * across],
        }
    }

    /// The same, seen on something that is itself turned.
    fn then(&self, other: &Self) -> Self {
        let [right, down] = [self.right, self.down].map(|v| other.apply(v));
        Self { right, down }
    }

    fn apply(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        let [a, b] = [self.right, self.down];
        // Straight out of the surface.
        let out = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        std::array::from_fn(|i| x * a[i] + y * b[i] + z * out[i])
    }
}

/// A word somewhere on the wall, seen in perspective.
struct Place {
    middle: [f32; 3],
    turn: Turn,
    scale: f32,
    center: [f32; 2],
    distance: f32,
}

impl Place {
    fn new(
        screen: [f32; 2],
        [x, y]: [f32; 2],
        scale: f32,
        turn: Turn,
        wall: &Turn,
        distance: f32,
    ) -> Self {
        Self {
            middle: wall.apply([x, y, 0.0]),
            turn,
            scale,
            center: screen.map(|v| v / 2.0),
            distance,
        }
    }

    /// From pixels around the word's middle to pixels on the screen.
    fn at(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [right, down] = [self.turn.right, self.turn.down];
        let point: [f32; 3] =
            std::array::from_fn(|i| self.middle[i] + self.scale * (x * right[i] + y * down[i]));
        let nearer = self.distance / (self.distance - point[2]);
        [
            self.center[0] + point[0] * nearer,
            self.center[1] + point[1] * nearer,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn length(v: [f32; 3]) -> f32 {
        v.iter().map(|x| x * x).sum::<f32>().sqrt()
    }

    #[test]
    fn turning_never_stretches_a_word() {
        let turn = Turn::word(0.07, -0.3).then(&Turn::wall(12.3));
        assert!((length(turn.right) - 1.0).abs() < 1e-5);
        assert!((length(turn.down) - 1.0).abs() < 1e-5);
        let leaning: f32 = (0..3).map(|i| turn.right[i] * turn.down[i]).sum();
        assert!(leaning.abs() < 1e-5);
    }

    #[test]
    fn words_nearer_the_top_look_larger() {
        let width = |y: f32| {
            let wall = Turn::wall(0.0);
            let turn = Turn::word(0.0, 0.0).then(&wall);
            let place = Place::new([1000.0; 2], [0.0, y], 1.0, turn, &wall, 900.0);
            place.at([50.0, 0.0])[0] - place.at([-50.0, 0.0])[0]
        };
        assert!(width(-200.0) > 103.0 && width(200.0) < 97.0);
        assert!((width(0.0) - 100.0).abs() < 0.1);
    }
}
