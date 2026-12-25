//! Three words behind a lens: the newest in a box below, swelling as it passes the middle.
//! With or without icons.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Placed, scatter, smooth,
    stack::{self, standing},
};

/// In the middle of the lens. Everything else is relative to this.
const FONT_SIZE: f32 = 120.0;
const MOST_WORDS: usize = 3;
/// Distance between rows, before the lens squeezes them.
const ROW: f32 = 1.2;
/// How far words stand from the middle at most, and how far they are tilted, in radians.
const STAGGER: f32 = 0.3;
const TILT: f32 = 0.045;
/// Longest a word may get, as a share of the screen's width.
const MAX_WIDTH: f32 = 0.6;

const BOX_PADDING: f32 = 0.1;
const ICON_SIZE: f32 = 1.05;
/// How many icons come after their word rather than before it.
const ICONS_AFTER: f32 = 0.35;

/// How fast whole words get smaller away from the middle, and how much the lens bends them.
const SHRINK: f32 = 0.21;
const PINCH: f32 = 0.16;
/// Rows never reach further than this from the middle.
const RIM: f32 = 1.6;
/// The sides of long words count less, or only their middle would be readable.
const SIDE: f32 = 0.16;

pub struct Fisheye {
    font: Font,
    icons: Option<Font>,
}

impl Fisheye {
    pub fn new(ink: &Ink, scale: f32, icons: bool) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, FONT_SIZE * scale)?,
            icons: icons
                .then(|| ink.icon_font(ICON_SIZE * FONT_SIZE * scale))
                .transpose()?,
        })
    }
}

impl Look for Fisheye {
    fn font(&self) -> &Font {
        &self.font
    }

    fn icons(&self) -> Option<&Font> {
        self.icons.as_ref()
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
                self.draw_line(frame, visit.line, &block.words, level);
            }
        }
    }
}

impl Fisheye {
    fn draw_line(&self, frame: &Frame, line: usize, words: &[Placed], level: f32) {
        let (stage, em) = (frame.stage, self.font.size);
        let starts: Vec<f32> = words.iter().map(|w| w.start).collect();
        let heights = vec![ROW; words.len()];
        for word in standing(&starts, &heights, MOST_WORDS, frame.time) {
            let sprite = &words[word.word].sprite;
            let own = |n: usize| 2.0 * scatter(line, 4 * word.word + n) - 1.0;
            let (sin, cos) = (own(1) * TILT).sin_cos();
            let fits = (MAX_WIDTH * frame.size[0] / sprite.width).min(1.0);
            let scale = word.scale * fits * size_at(word.y) / em;
            let place = |[x, y]: [f32; 2]| {
                let [x, y] = lens([
                    own(0) * STAGGER + scale * (x * cos - y * sin),
                    word.y + scale * (x * sin + y * cos),
                ]);
                [frame.size[0] / 2.0 + x * em, frame.size[1] / 2.0 + y * em]
            };
            let alpha = word.alpha * level;
            let after = scatter(line, 4 * word.word + 2) < ICONS_AFTER;
            let placed = &words[word.word];
            stack::draw_icon(stage, placed, em, 1.0, after, alpha, place);
            if word.current {
                stack::draw_boxed(stage, placed, em, BOX_PADDING, alpha, place);
            } else {
                stage.shadow(sprite, stack::SHADOW * alpha, place);
                stage.text(sprite, stack::tint(frame.accents[0]), alpha, place);
            }
        }
    }
}

/// How large a word is at this height, before the lens bends it.
fn size_at(y: f32) -> f32 {
    1.0 / (1.0 + SHRINK * y * y)
}

/// Bends words smaller and flatter toward the edge. Lengths are relative to the font.
fn lens([x, y]: [f32; 2]) -> [f32; 2] {
    let side = SIDE * x;
    let shrink = 1.0 / (1.0 + PINCH * (y * y + side * side));
    [
        x * shrink,
        RIM * (y / RIM).tanh() / (1.0 + PINCH * side * side),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lens_enlarges_the_middle_and_never_folds() {
        // How wide and high something small looks at this height.
        let size = |y: f32| {
            let half = 0.05 * size_at(y);
            let ([x0, y0], [x1, y1]) = (lens([-half, y - half]), lens([half, y + half]));
            [(x1 - x0) * 10.0, (y1 - y0) * 10.0]
        };
        assert!(size(0.0).iter().all(|s| *s > 0.99));
        let [width, height] = size(ROW);
        assert!((0.55..0.7).contains(&width) && (0.4..0.55).contains(&height));
        for step in -40..40 {
            let at = step as f32 / 10.0;
            assert!(lens([0.0, at + 0.1])[1] > lens([0.0, at])[1]);
            assert!(lens([at + 0.1, 0.0])[0] > lens([at, 0.0])[0]);
        }
    }
}
