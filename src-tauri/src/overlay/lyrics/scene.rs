//! Pictures that grow word by word, over one or more lines. What Constellation, Branches and Web
//! have in common.

use super::{
    Font, Frame, Placed, Rgb, Sprite, WHITE,
    block::ICON_GAP,
    ease_out, mix, smooth,
    stack::{self, LAND, LEAD, SHADOW},
};

/// How long pictures take to come and go.
pub const CROSSFADE: f32 = 0.35;
const FADE: f32 = 0.25;
/// Words stay bright a moment longer than they are sung, then shrink to a faint memory.
const HOLD: f32 = 0.12;
const FORGET_TIME: f32 = 0.28;
const OLD_SCALE: f32 = 0.6;
const OLD_ALPHA: f32 = 0.5;
/// Lines have a soft dark edge, to show on white.
const EDGE: f32 = 2.5;
const EDGE_ALPHA: f32 = 0.32;

pub struct Scene<'a> {
    /// Counts from the start of the song.
    pub number: usize,
    /// The words of all its lines, sung or not.
    pub words: Vec<Spot<'a>>,
    pub level: f32,
    /// Seconds until it is gone.
    pub left: f32,
}

pub struct Spot<'a> {
    pub word: &'a Placed,
    /// Seconds since it came up; negative before.
    pub since: f32,
    /// From 0 while it is sung to 1 when it is only a memory.
    pub old: f32,
}

impl Spot<'_> {
    pub fn alpha(&self) -> f32 {
        smooth(self.since / 0.1) * (1.0 + (OLD_ALPHA - 1.0) * self.old)
    }

    /// How large it is drawn. Words that are `large` times the size of others shrink like them.
    pub fn scale(&self, large: f32) -> f32 {
        let old = OLD_SCALE / large;
        (0.6 + 0.4 * LAND.at(self.since)) * (1.0 + (old - 1.0) * self.old)
    }
}

/// The scenes on screen, oldest first. Each shows `lines` lines of the song.
pub fn scenes<'a>(frame: &Frame<'a>, lines: usize) -> Vec<Scene<'a>> {
    let mut scenes: Vec<Scene> = Vec::new();
    for visit in frame.visits {
        let number = visit.line / lines;
        // Only a scene that already has words in it needs to fade in.
        let entering = if visit.line % lines == 0 {
            1.0
        } else {
            ease_out(visit.age / FADE)
        };
        let level = entering * smooth(visit.left / FADE);
        match scenes.last_mut() {
            Some(scene) if scene.number == number => {
                scene.level = (scene.level + level).min(1.0);
                scene.left = scene.left.max(visit.left);
            }
            _ => scenes.push(Scene {
                number,
                words: spots(frame, number * lines..(number + 1) * lines),
                level,
                left: visit.left,
            }),
        }
    }
    for scene in &mut scenes {
        scene.level *= frame.level;
    }
    scenes
}

fn spots<'a>(frame: &Frame<'a>, lines: std::ops::Range<usize>) -> Vec<Spot<'a>> {
    let mut spots: Vec<Spot> = Vec::new();
    for line in lines {
        let Some(block) = frame.blocks.get(&line) else {
            continue;
        };
        spots.extend(block.words.iter().map(|word| Spot {
            word,
            since: frame.time - (word.start - LEAD),
            old: 0.0,
        }));
    }
    for i in 1..spots.len() {
        spots[i - 1].old = smooth((spots[i].since - HOLD) / FORGET_TIME);
    }
    spots
}

/// Draws white lines through these points, with a soft edge.
pub fn stroke(frame: &Frame, paths: &[Vec<[f32; 2]>], width: f32, alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let softness = EDGE * frame.scale;
    for path in paths {
        let dark = EDGE_ALPHA * alpha;
        frame
            .stage
            .line(path, width + softness, softness, [0.0; 3], dark);
    }
    for path in paths {
        frame.stage.line(path, width, 0.0, WHITE, alpha);
    }
}

/// A dot with a glow around it, from 0 to 1.
pub fn dot(frame: &Frame, at: [f32; 2], radius: f32, glow: f32, alpha: f32) {
    if glow > 0.0 {
        for (size, share) in [(3.2, 0.1), (2.0, 0.2)] {
            frame
                .ink
                .dot(at, size * radius, WHITE, share * glow * alpha);
        }
    }
    frame.ink.dot(at, radius, WHITE, alpha);
}

pub fn ring(frame: &Frame, at: [f32; 2], radius: f32, width: f32, alpha: f32) {
    let turn = |i: u32| {
        let (sin, cos) = (i as f32 / 40.0 * std::f32::consts::TAU).sin_cos();
        [at[0] + radius * cos, at[1] + radius * sin]
    };
    stroke(frame, &[(0..=40).map(turn).collect()], width, alpha);
}

/// Points along a bend from one place to another, pulled toward `by`. Ends early while it grows.
pub fn bend(from: [f32; 2], by: [f32; 2], to: [f32; 2], grown: f32) -> Vec<[f32; 2]> {
    const STEPS: u32 = 8;
    (0..=STEPS)
        .map(|i| {
            let t = grown.clamp(0.0, 1.0) * i as f32 / STEPS as f32;
            std::array::from_fn(|k| {
                let (a, b) = (from[k] + (by[k] - from[k]) * t, by[k] + (to[k] - by[k]) * t);
                a + (b - a) * t
            })
        })
        .collect()
}

/// Writes a word and its icon around a point. `sprite` is the word in one of the style's fonts,
/// `icon_scale` how large its icon is drawn. Both are multiplied by `scale`.
pub fn write(
    frame: &Frame,
    spot: &Spot,
    sprite: &Sprite,
    middle: [f32; 2],
    [scale, icon_scale]: [f32; 2],
    alpha: f32,
) {
    let stage = frame.stage;
    let icon = spot.word.icon.as_ref();
    let gap = ICON_GAP * sprite.height;
    let indent = icon.map_or(0.0, |icon| icon.width * icon_scale + gap);
    let color: Rgb = mix(WHITE, stack::tint(frame.accents[0]), spot.old);
    let place = |[x, y]: [f32; 2]| {
        [
            middle[0] + scale * (x + indent / 2.0),
            middle[1] + scale * y,
        ]
    };
    stage.shadow(sprite, SHADOW * alpha, place);
    stage.text(sprite, color, alpha, place);
    if let Some(icon) = icon {
        let away = (sprite.width + icon.width * icon_scale) / 2.0 + gap;
        let place = |[x, y]: [f32; 2]| place([icon_scale * x - away, icon_scale * y]);
        stage.shadow(icon, SHADOW * alpha, place);
        stage.text(icon, color, alpha, place);
    }
}

/// How far a word reaches to each side of its middle when written.
pub fn reach(spot: &Spot, sprite: &Sprite, [scale, icon_scale]: [f32; 2]) -> f32 {
    let icon = spot.word.icon.as_ref();
    let indent = icon.map_or(0.0, |icon| {
        icon.width * icon_scale + ICON_GAP * sprite.height
    });
    scale * (sprite.width + indent) / 2.0
}

/// Keeps something this wide on the screen.
pub fn keep_inside(frame: &Frame, x: f32, reach: f32, font: &Font) -> f32 {
    let margin = reach + font.size;
    let (left, right) = (margin, frame.size[0] - margin);
    if left < right {
        x.clamp(left, right)
    } else {
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bends_start_and_end_where_they_should() {
        let (from, by, to) = ([0.0, 0.0], [10.0, 0.0], [10.0, 10.0]);
        let whole = bend(from, by, to, 1.0);
        assert_eq!((whole[0], whole[whole.len() - 1]), (from, to));
        let half = bend(from, by, to, 0.5);
        assert_eq!(half[half.len() - 1], [7.5, 2.5]);
        assert!(bend(from, by, to, 0.0).iter().all(|p| *p == from));
    }
}
