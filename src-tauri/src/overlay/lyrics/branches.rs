//! A line draws itself across the screen, and every word grows from it on a twig. The last word
//! of a line is large.

use std::f32::consts::TAU;

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, scatter,
    scene::{self, Scene},
    smooth,
    stack::LAND,
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 34.0;
/// The last word of a line, relative to the others.
const LARGE: f32 = 2.5;
const ICON_SIZE: f32 = 1.15;
/// Share of the screen's width that the line crosses.
const WIDTH: f32 = 0.62;
const LINE_WIDTH: f32 = 0.075;
const WAVE_HEIGHT: f32 = 0.6;
const WAVES: f32 = 2.3;
/// How far the line runs beyond the place of the next word.
const AHEAD: f32 = 0.03;

const TWIG_WIDTH: f32 = 0.05;
const TWIG_TIME: f32 = 0.18;
/// Twigs start to grow this long before their words are there.
const TWIG_LEAD: f32 = 0.1;
/// Length of the shortest and the longest twig.
const TWIGS: [f32; 2] = [2.6, 5.0];
const OLD_TWIG_ALPHA: f32 = 0.4;
const LABEL_AWAY: f32 = 0.95;

pub struct Branches {
    font: Font,
    large: Font,
    icons: Font,
}

impl Branches {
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

impl Look for Branches {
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
        for scene in scene::scenes(frame, 1) {
            self.draw_branch(frame, &scene);
        }
    }
}

impl Branches {
    fn draw_branch(&self, frame: &Frame, scene: &Scene) {
        let (em, level) = (self.font.size, scene.level);
        let count = scene.words.len();
        let [width, height] = frame.size;
        let wave = |share: f32| {
            let turn = WAVES * share + 0.05 * frame.time + scatter(scene.number, 1);
            // Flat at the start, so that it seems to come from somewhere.
            WAVE_HEIGHT * em * (TAU * turn).sin() * smooth(4.0 * share)
        };
        let point = |share: f32| {
            [
                width * (0.5 + WIDTH * (share - 0.5)),
                height / 2.0 + wave(share),
            ]
        };
        // Where a word's twig starts.
        let root = |i: usize| (i as f32 + 0.4) / (count as f32 + 0.1);
        // How far the line has come once a word is there: past the place of the next one.
        let reached = |i: usize| {
            if i + 1 < count {
                root(i + 1) + AHEAD
            } else {
                1.0
            }
        };

        let mut tip = 0.0;
        for (i, spot) in scene.words.iter().enumerate() {
            let before = if i == 0 { 0.0 } else { reached(i - 1) };
            let step = reached(i) - before;
            let next = scene.words.get(i + 1);
            // In time for the next twig.
            let time = next.map_or(0.5, |next| spot.since - next.since - 0.1);
            tip += step * smooth((spot.since + TWIG_LEAD) / time.clamp(0.1, 0.8));
        }
        // At the end, the start of the line follows its tip.
        let tail = tip * smooth(1.0 - scene.left / scene::CROSSFADE);
        if tip > 0.0 {
            let points = 90.0 * (tip - tail);
            let line = (0..=points.ceil() as usize)
                .map(|i| point((tail + i as f32 / 90.0).min(tip)))
                .collect();
            scene::stroke(frame, &[line], LINE_WIDTH * em, level);
            scene::dot(frame, point(tip), 0.14 * em, 1.0, level);
            let gone = 1.0 - (scene.left / scene::CROSSFADE).min(1.0);
            scene::ring(
                frame,
                point(tip),
                em * (0.2 + 0.6 * gone),
                TWIG_WIDTH * em,
                level * smooth(6.0 * gone),
            );
        }

        for (i, spot) in scene.words.iter().enumerate() {
            let grown = smooth((spot.since + TWIG_LEAD) / TWIG_TIME);
            if grown <= 0.0 || tip < root(i) {
                break;
            }
            let own = |n: usize| scatter(scene.number, 4 * i + n);
            let side = if (i + scene.number) % 2 == 0 {
                -1.0
            } else {
                1.0
            };
            let start = point(root(i));
            let length = em * (TWIGS[0] + (TWIGS[1] - TWIGS[0]) * own(2));
            let end = [
                start[0] + em * 3.4 * (own(3) - 0.5),
                height / 2.0 + side * length,
            ];
            let by = [start[0], (start[1] + end[1]) / 2.0];
            let alpha = level * (1.0 + (OLD_TWIG_ALPHA - 1.0) * spot.old);
            let twig = scene::bend(start, by, end, grown);
            scene::stroke(frame, &[twig], TWIG_WIDTH * em, 0.8 * alpha);
            if spot.since < 0.0 {
                continue;
            }
            let new = (1.0 - spot.old) * level;
            let radius = 0.1 * em * spot.scale(1.0);
            scene::dot(frame, end, radius, 1.0 - spot.old, spot.alpha() * level);
            let ring = 0.32 * em * LAND.at(spot.since);
            scene::ring(frame, end, ring, 0.7 * TWIG_WIDTH * em, 0.7 * new);

            let (sprite, scales, away) = match &spot.word.second {
                Some(large) => {
                    let scale = spot.scale(LARGE);
                    (
                        large,
                        [scale, 1.0],
                        LABEL_AWAY * (0.35 + 0.5 * LARGE * scale),
                    )
                }
                None => (
                    &spot.word.sprite,
                    [spot.scale(1.0), 1.0 / LARGE],
                    LABEL_AWAY * (0.5 + 0.5 * spot.scale(1.0)),
                ),
            };
            let reach = scene::reach(spot, sprite, scales);
            let middle = [
                scene::keep_inside(frame, end[0], reach, &self.font),
                end[1] + side * away * em,
            ];
            scene::write(frame, spot, sprite, middle, scales, spot.alpha() * level);
        }
    }
}
