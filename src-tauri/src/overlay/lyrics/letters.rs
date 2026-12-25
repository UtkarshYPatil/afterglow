//! Words whose letters move one after another.

use super::{Rgb, Sprite, Stage, mix, smooth, stage::Tone};

/// The color of light that passes over words.
const GOLD: Rgb = [1.0, 0.78, 0.3];
/// How wide that light is, as a share of the word.
const LIGHT_WIDTH: f32 = 0.45;
/// Where letters stand, below the middle of their row, as a share of its height.
const FOOT: f32 = 0.31;

/// Where a letter is on its way, in pixels, and how it looks.
#[derive(Clone, Copy, PartialEq)]
pub struct Letter {
    pub y: f32,
    /// Around its own middle, standing on the line.
    pub scale: f32,
    pub alpha: f32,
    pub blur: f32,
}

/// Draws a word, or its shadow if there is no color. `letter` is asked about each letter by its
/// number and how far across the word it ends. `color` depends on how far across it is, too.
pub fn draw(
    stage: &Stage,
    sprite: &Sprite,
    letter: impl Fn(usize, f32) -> Letter,
    color: Option<&dyn Fn(f32) -> Rgb>,
    place: impl Fn([f32; 2]) -> [f32; 2],
) {
    let letters: Vec<(Letter, f32)> = sprite
        .letters
        .iter()
        .enumerate()
        .map(|(i, end)| (letter(i, *end), *end))
        .collect();
    let mut from = 0.0;
    // Neighbors that look alike are drawn as one, so a word at rest is a single shape.
    for alike in letters.chunk_by(|a, b| a.0 == b.0) {
        let (letter, to) = alike[alike.len() - 1];
        let Letter {
            y,
            scale,
            alpha,
            blur,
        } = letter;
        let part = [from, to];
        let middle = ((from + to) / 2.0 - 0.5) * sprite.width;
        let foot = FOOT * sprite.height;
        from = to;
        if alpha <= 0.0 {
            continue;
        }
        let place = |[px, py]: [f32; 2]| {
            let [x, down] = place([middle + scale * (px - middle), foot + scale * (py - foot)]);
            [x, down + y]
        };
        match color {
            Some(color) => {
                let tone = |at: f32| Tone {
                    rgb: color(at),
                    alpha,
                    blur,
                };
                stage.text_part(sprite, part, tone, place);
            }
            None => stage.shadow_part(sprite, part, |_| alpha, place),
        }
    }
}

/// White, with golden light passing from right to left as `progress` goes from 0 to 1.
pub fn lit(progress: f32) -> impl Fn(f32) -> Rgb {
    let middle = 1.0 + LIGHT_WIDTH - progress.clamp(0.0, 1.0) * (1.0 + 2.0 * LIGHT_WIDTH);
    move |at| {
        let near = 1.0 - (at - middle).abs() / LIGHT_WIDTH;
        mix(super::WHITE, GOLD, smooth(1.6 * near))
    }
}

pub fn gold(share: f32, otherwise: Rgb) -> Rgb {
    mix(otherwise, GOLD, share)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::ink::WHITE;

    #[test]
    fn light_passes_from_right_to_left_and_is_gone_afterwards() {
        for at in [0.0, 0.5, 1.0] {
            assert_eq!(lit(0.0)(at), WHITE);
            assert_eq!(lit(1.0)(at), WHITE);
        }
        assert_eq!(lit(0.5)(0.5), GOLD);
        assert!(lit(0.3)(1.0)[2] < lit(0.3)(0.0)[2]);
    }
}
