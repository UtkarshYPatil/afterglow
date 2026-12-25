//! Every word is a star. Lines join them up into a constellation that keeps growing for a while,
//! then the sky clears for the next one.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Sprite, WHITE, scatter,
    scene::{self, Scene, Spot},
    smooth, stack,
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 36.0;
const LINES: usize = 2;
/// Share of the screen that the stars spread over.
const WIDTH: f32 = 0.6;
const HEIGHT: f32 = 0.36;

const STAR_SIZE: f32 = 1.0;
const RING: f32 = 0.62;
const LABEL_AWAY: f32 = 1.15;
const LINE_WIDTH: f32 = 0.05;
/// A line sets off toward the next star this long before its word, and leaves a gap at each star.
const LINE_LEAD: f32 = 0.1;
const LINE_TIME: f32 = 0.18;
const LINE_GAP: f32 = 0.5;
const OLD_LINE_ALPHA: f32 = 0.4;
/// The sky sways by this much.
const SWAY: f32 = 0.3;

pub struct Constellation {
    font: Font,
    star: Sprite,
}

impl Constellation {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        let size = FONT_SIZE * scale;
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, size)?,
            star: ink.icon("star-four", &ink.icon_font(STAR_SIZE * size)?)?,
        })
    }
}

impl Look for Constellation {
    fn font(&self) -> &Font {
        &self.font
    }

    fn layout(&self) -> Layout {
        Layout {
            earlier: LINES - 1,
            later: LINES - 1,
            crossfade: scene::CROSSFADE,
            ..Layout::stacked()
        }
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn written(&self, word: &str) -> String {
        word.to_lowercase()
    }

    fn draw(&self, frame: &Frame) {
        for scene in scene::scenes(frame, LINES) {
            self.draw_sky(frame, &scene);
        }
    }
}

impl Constellation {
    fn draw_sky(&self, frame: &Frame, scene: &Scene) {
        let em = self.font.size;
        let stars = places(scene.number, scene.words.len(), frame.size);
        let sway = [
            SWAY * em * (0.31 * frame.time).sin(),
            SWAY * em * (0.23 * frame.time).cos(),
        ];
        let stars: Vec<[f32; 2]> = stars
            .into_iter()
            .map(|[x, y]| [x + sway[0], y + sway[1]])
            .collect();

        let mut settled = Vec::new();
        for (i, pair) in scene.words.windows(2).enumerate() {
            let grown = smooth((pair[1].since + LINE_LEAD) / LINE_TIME);
            if grown <= 0.0 {
                continue;
            }
            let line = joined(stars[i], stars[i + 1], LINE_GAP * em, grown);
            if pair[1].old >= 1.0 {
                settled.push(line);
            } else {
                let alpha = 1.0 + (OLD_LINE_ALPHA - 1.0) * pair[1].old;
                scene::stroke(frame, &[line], LINE_WIDTH * em, alpha * scene.level);
            }
        }
        let alpha = OLD_LINE_ALPHA * scene.level;
        scene::stroke(frame, &settled, LINE_WIDTH * em, alpha);

        for (i, spot) in scene.words.iter().enumerate() {
            // Not the end: lines can overlap, and then words are not in order.
            if spot.since < 0.0 {
                continue;
            }
            // Away from the lines that lead to the star.
            let around = [i.checked_sub(1), Some(i + 1)];
            let around: Vec<f32> = around
                .into_iter()
                .flatten()
                .filter_map(|n| Some(stars.get(n)?[1]))
                .collect();
            let lines = around.iter().sum::<f32>() / around.len().max(1) as f32;
            let below = lines <= stars[i][1];
            self.draw_star(frame, spot, stars[i], below, scene.level);
        }
    }

    fn draw_star(&self, frame: &Frame, spot: &Spot, at: [f32; 2], below: bool, level: f32) {
        let em = self.font.size;
        let (scale, alpha) = (spot.scale(1.0), spot.alpha() * level);
        let color = super::mix(WHITE, stack::tint(frame.accents[0]), spot.old);
        let new = (1.0 - spot.old) * alpha;
        frame.ink.dot(at, 1.1 * em, WHITE, 0.1 * new);
        let ring = RING * em * (0.7 + 0.3 * smooth(spot.since / 0.3));
        scene::ring(frame, at, ring, LINE_WIDTH * em, 0.6 * new);
        let place = |[x, y]: [f32; 2]| [at[0] + scale * x, at[1] + scale * y];
        frame.stage.shadow(&self.star, stack::SHADOW * alpha, place);
        frame.stage.text(&self.star, color, alpha, place);

        let away = LABEL_AWAY * em * (0.55 + 0.45 * scale);
        let sprite = &spot.word.sprite;
        let x = scene::keep_inside(frame, at[0], sprite.width / 2.0, &self.font);
        let y = at[1] + if below { away } else { -away };
        scene::write(frame, spot, sprite, [x, y], [scale, 1.0], alpha);
    }
}

/// Where the stars of a sky are. They wander from left to right, up and down.
fn places(sky: usize, count: usize, [width, height]: [f32; 2]) -> Vec<[f32; 2]> {
    let step = WIDTH / count.max(6) as f32;
    let start = 0.5 - step * (count.max(1) - 1) as f32 / 2.0;
    let turn = 6.3 * scatter(sky, 1);
    (0..count)
        .map(|i| {
            let own = |n: usize| 2.0 * scatter(sky, 4 * i + n) - 1.0;
            let x = start + step * (i as f32 + 0.28 * own(2));
            let wave = (1.9 * i as f32 + turn).sin();
            let y = 0.5 + HEIGHT / 2.0 * (0.7 * wave + 0.3 * own(3));
            [x * width, y * height]
        })
        .collect()
}

/// A line between two stars that stops short of both.
fn joined(from: [f32; 2], to: [f32; 2], gap: f32, grown: f32) -> Vec<[f32; 2]> {
    let [dx, dy] = [to[0] - from[0], to[1] - from[1]];
    let length = dx.hypot(dy).max(1.0);
    let gap = (gap / length).min(0.4);
    let point = |share: f32| [from[0] + dx * share, from[1] + dy * share];
    vec![point(gap), point(gap + (1.0 - 2.0 * gap) * grown)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_stay_on_the_screen_and_apart() {
        for sky in 0..50 {
            for count in [1, 5, 14, 40] {
                let stars = places(sky, count, [1000.0, 600.0]);
                for [x, y] in &stars {
                    assert!((150.0..850.0).contains(x) && (150.0..450.0).contains(y));
                }
                for pair in stars.windows(2).filter(|_| count <= 14) {
                    let apart = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
                    assert!(apart > 15.0, "{apart} in sky {sky} of {count}");
                }
            }
        }
    }
}
