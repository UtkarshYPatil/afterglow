//! A spider spins its web around itself, one thread for every word. The last word of a line is
//! large.

use std::f32::consts::TAU;

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, WHITE, scatter,
    scene::{self, Scene, Spot},
    smooth,
    stack::{LAND, SLIDE},
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 36.0;
/// The last word of a line, relative to the others.
const LARGE: f32 = 2.4;
const ICON_SIZE: f32 = 1.15;
const LINES: usize = 3;

/// Words go around the spider in this many steps per turn, further out each time.
const SPOKES: usize = 11;
const FIRST_TURN: f32 = 4.0;
const TURN: f32 = 2.8;
/// The web never reaches further than this share of the screen's height.
const REACH: f32 = 0.38;
/// How much threads sag toward the spider.
const SAG: f32 = 0.82;
/// Size of the spider's body.
const BODY: f32 = 0.55;
const THREAD: f32 = 0.05;
const THREAD_TIME: f32 = 0.18;
/// Threads set off this long before their words are there.
const THREAD_LEAD: f32 = 0.1;
const OLD_THREAD_ALPHA: f32 = 0.38;
const LABEL_AWAY: f32 = 0.85;

pub struct Web {
    font: Font,
    large: Font,
    icons: Font,
}

impl Web {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        let size = FONT_SIZE * scale;
        let font = |size: f32| ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, size);
        Ok(Self {
            font: font(size)?,
            large: font(LARGE * size)?,
            icons: ink.icon_font(ICON_SIZE * LARGE * size)?,
        })
    }
}

impl Look for Web {
    fn font(&self) -> &Font {
        &self.font
    }

    fn second_font(&self, last: bool) -> Option<&Font> {
        last.then_some(&self.large)
    }

    fn icons(&self) -> Option<&Font> {
        Some(&self.icons)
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
            self.draw_web(frame, &scene);
        }
    }
}

/// A place on the web, seen from the spider.
#[derive(Clone, Copy)]
struct Knot {
    angle: f32,
    distance: f32,
}

impl Knot {
    fn at(&self, center: [f32; 2]) -> [f32; 2] {
        let (sin, cos) = self.angle.sin_cos();
        [
            center[0] + self.distance * cos,
            center[1] + self.distance * sin,
        ]
    }
}

/// Where the words of a web go, in a spiral. Lengths are relative to the font size.
fn knots(web: usize, count: usize, most: f32) -> Vec<Knot> {
    let start = TAU * scatter(web, 1);
    let outside = FIRST_TURN + TURN * count as f32 / SPOKES as f32;
    let fit = (most / outside).min(1.0);
    (0..count)
        .map(|i| {
            let turns = i as f32 / SPOKES as f32;
            // The same angle on every turn, or the spokes would not be straight.
            let spoke = i % SPOKES;
            Knot {
                angle: start + TAU * turns + 0.16 * (scatter(web, 10 + spoke) - 0.5),
                distance: fit * (FIRST_TURN + TURN * turns + 0.5 * (scatter(web, 40 + i) - 0.5)),
            }
        })
        .collect()
}

impl Web {
    fn draw_web(&self, frame: &Frame, scene: &Scene) {
        let (em, level) = (self.font.size, scene.level);
        let center = frame.size.map(|v| v / 2.0);
        let most = REACH * frame.size[1] / em;
        let knots: Vec<Knot> = knots(scene.number, scene.words.len(), most)
            .into_iter()
            .map(|knot| Knot {
                distance: knot.distance * em,
                ..knot
            })
            .collect();
        let points: Vec<[f32; 2]> = knots.iter().map(|knot| knot.at(center)).collect();

        let mut settled = Vec::new();
        for (i, spot) in scene.words.iter().enumerate() {
            let grown = smooth((spot.since + THREAD_LEAD) / THREAD_TIME);
            if grown <= 0.0 {
                continue;
            }
            // Outward from the spider or the knot before on this spoke, then on from the last word.
            let inner = i.checked_sub(SPOKES).map_or_else(
                || {
                    // Not from its middle, or the thread would cross its body.
                    let distance = BODY * em;
                    let angle = knots[i].angle;
                    Knot { angle, distance }.at(center)
                },
                |inner| points[inner],
            );
            let end = std::array::from_fn(|k| inner[k] + (points[i][k] - inner[k]) * grown);
            let mut threads = vec![vec![inner, end]];
            if let Some(before) = i.checked_sub(1).map(|i| points[i]) {
                let by = std::array::from_fn(|k| {
                    let half = (before[k] + points[i][k]) / 2.0;
                    center[k] + SAG * (half - center[k])
                });
                threads.push(scene::bend(before, by, points[i], grown));
            }
            if spot.old >= 1.0 {
                settled.append(&mut threads);
            } else {
                let alpha = 1.0 + (OLD_THREAD_ALPHA - 1.0) * spot.old;
                scene::stroke(frame, &threads, THREAD * em, alpha * level);
            }
        }
        scene::stroke(frame, &settled, THREAD * em, OLD_THREAD_ALPHA * level);

        for (i, spot) in scene.words.iter().enumerate() {
            // Lines can overlap, and then words are not in order.
            if spot.since >= 0.0 {
                self.draw_word(frame, spot, points[i], knots[i], level);
            }
        }
        self.draw_spider(frame, &scene.words, &knots, center, level);
    }

    fn draw_word(&self, frame: &Frame, spot: &Spot, at: [f32; 2], knot: Knot, level: f32) {
        let em = self.font.size;
        let alpha = spot.alpha() * level;
        let radius = 0.1 * em * spot.scale(1.0);
        scene::dot(frame, at, radius, 1.0 - spot.old, alpha);
        let ring = 0.32 * em * LAND.at(spot.since);
        let new = 0.7 * (1.0 - spot.old) * level;
        scene::ring(frame, at, ring, 0.7 * THREAD * em, new);

        let (sprite, scales, away) = match &spot.word.second {
            Some(large) => {
                let scale = spot.scale(LARGE);
                (
                    large,
                    [scale, 1.0],
                    LABEL_AWAY * (0.45 + 0.75 * LARGE * scale),
                )
            }
            None => (
                &spot.word.sprite,
                [spot.scale(1.0), 1.0 / LARGE],
                LABEL_AWAY * (0.5 + 0.5 * spot.scale(1.0)),
            ),
        };
        // Outside the web: above or below the knot, and aside where the web is steep.
        let (sin, cos) = knot.angle.sin_cos();
        let reach = scene::reach(spot, sprite, scales);
        let aside = cos * (reach + 0.4 * em);
        let middle = [
            scene::keep_inside(frame, at[0] + aside, reach, &self.font),
            at[1] + sin.signum() * (0.25 + 0.75 * sin.abs()) * away * em,
        ];
        scene::write(frame, spot, sprite, middle, scales, alpha);
    }

    /// The spider turns to every new word, and walks as it turns.
    fn draw_spider(
        &self,
        frame: &Frame,
        words: &[Spot],
        knots: &[Knot],
        center: [f32; 2],
        level: f32,
    ) {
        let em = self.font.size;
        let mut heading = knots[0].angle;
        for (pair, spot) in knots.windows(2).zip(&words[1..]) {
            heading += (pair[1].angle - pair[0].angle) * SLIDE.at(spot.since);
        }
        let alpha = level * smooth(words[0].since / 0.2);
        // Ahead of the spider and to its right, in units of the font size.
        let place = |ahead: f32, right: f32| {
            let (sin, cos) = heading.sin_cos();
            [
                center[0] + em * (ahead * cos - right * sin),
                center[1] + em * (ahead * sin + right * cos),
            ]
        };
        let mut legs = Vec::new();
        for side in [-1.0, 1.0] {
            for leg in 0..4 {
                // Neighboring legs take turns.
                let turn = heading * 5.0 + (leg as f32 + (side + 1.0) / 2.0) * TAU / 2.0;
                let step = 0.16 * turn.sin() + 0.03 * (1.7 * frame.time + leg as f32).sin();
                let spread = 0.62 + 0.62 * leg as f32 + step;
                let foot = [1.75 * spread.cos(), side * 1.75 * spread.sin()];
                let knee = [
                    1.15 * spread.cos() + 0.15,
                    side * (1.25 * spread.sin() + 0.2),
                ];
                let hip = [0.32 - 0.2 * leg as f32, side * 0.22];
                legs.push(scene::bend(
                    place(hip[0], hip[1]),
                    place(knee[0] * 1.3, knee[1] * 1.3),
                    place(foot[0], foot[1]),
                    1.0,
                ));
            }
        }
        // Legs, body and head, with an edge to show on white. The threads are drawn over them.
        for (width, color, share) in [(0.2, [0.0; 3], 0.3), (0.11, WHITE, 1.0)] {
            frame.ink.paths(&legs, width * em, color, share * alpha);
        }
        for (edge, color, share) in [(0.09, [0.0; 3], 0.3), (0.0, WHITE, 1.0)] {
            for (ahead, radius) in [(-0.62, 0.52), (-0.28, 0.42), (0.2, 0.3)] {
                let radius = em * (radius + edge);
                frame
                    .ink
                    .dot(place(ahead, 0.0), radius, color, share * alpha);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webs_grow_outward_and_never_outgrow_the_screen() {
        for count in [1, 11, 25, 180] {
            let knots = knots(3, count, 10.0);
            assert!(knots.iter().all(|k| k.distance > 0.0 && k.distance < 10.5));
            for i in SPOKES..count {
                let (inner, outer) = (knots[i - SPOKES], knots[i]);
                assert!(outer.distance > inner.distance || count > 100);
                let turned = (outer.angle - inner.angle - TAU).abs();
                assert!(turned < 1e-3, "spokes are straight");
            }
        }
    }
}
