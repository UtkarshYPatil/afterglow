//! A centered stack of words with icons. The newest is in a box, and its icon hangs huge and
//! faint behind the stack.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Placed, WHITE, scatter, smooth,
    stack::{self, standing},
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 84.0;
const MOST_WORDS: usize = 4;
/// Size of little words such as "in" and "the".
const SHORT_SIZE: f32 = 0.74;
/// Height of a row, relative to its word's size.
const ROW: f32 = 1.2;
/// How far words stand from the middle at most, and how far they are tilted, in radians.
const STAGGER: f32 = 0.5;
const TILT: f32 = 0.04;
/// Longest a word may get, as a share of the screen's width.
const MAX_WIDTH: f32 = 0.5;
const BOX_PADDING: f32 = 0.06;

const ICON_SIZE: f32 = 0.95;
/// How many icons come after their word rather than before it.
const ICONS_AFTER: f32 = 0.35;
/// The icon behind the stack.
const GHOST_SIZE: f32 = 4.4;
const GHOST_ALPHA: f32 = 0.13;
const GHOST_FADE: f32 = 0.18;
/// Icons are drawn this large and made smaller or larger, to serve both sizes.
const DRAWN_SIZE: f32 = 2.2;

pub struct Visual {
    font: Font,
    icons: Font,
}

impl Visual {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        let size = FONT_SIZE * scale;
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, size)?,
            icons: ink.icon_font(DRAWN_SIZE * size)?,
        })
    }
}

impl Look for Visual {
    fn font(&self) -> &Font {
        &self.font
    }

    fn icons(&self) -> Option<&Font> {
        Some(&self.icons)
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
                self.draw_ghosts(frame, &block.words, level);
                self.draw_words(frame, visit.line, &block.words, level);
            }
        }
    }
}

impl Visual {
    fn draw_ghosts(&self, frame: &Frame, words: &[Placed], level: f32) {
        let since = |word: usize| frame.time - (words[word].start - stack::LEAD);
        let fade = |word: usize| smooth(since(word) / GHOST_FADE);
        // Each one leaves when the next one comes, or when its word leaves the stack.
        let with_icons: Vec<_> = (0..words.len())
            .filter_map(|i| Some((i, words[i].icon.as_ref()?)))
            .collect();
        for (n, (word, icon)) in with_icons.iter().enumerate() {
            let next = with_icons.get(n + 1).map_or(usize::MAX, |(next, _)| *next);
            let replaced = next.min(word + MOST_WORDS);
            let leaving = if replaced < words.len() {
                fade(replaced)
            } else {
                0.0
            };
            let alpha = GHOST_ALPHA * level * fade(*word) * (1.0 - leaving);
            let scale = GHOST_SIZE / DRAWN_SIZE * (0.9 + 0.1 * fade(*word));
            frame.stage.text(icon, WHITE, alpha, |[x, y]| {
                [
                    frame.size[0] / 2.0 + scale * x,
                    frame.size[1] / 2.0 + scale * y,
                ]
            });
        }
    }

    fn draw_words(&self, frame: &Frame, line: usize, words: &[Placed], level: f32) {
        let (stage, em) = (frame.stage, self.font.size);
        let sizes: Vec<f32> = words
            .iter()
            .map(|word| {
                let size = if word.short { SHORT_SIZE } else { 1.0 };
                size.min(MAX_WIDTH * frame.size[0] / word.sprite.width)
            })
            .collect();
        let heights: Vec<f32> = sizes.iter().map(|size| size * ROW * em).collect();
        let starts: Vec<f32> = words.iter().map(|w| w.start).collect();
        for word in standing(&starts, &heights, MOST_WORDS, frame.time) {
            let placed = &words[word.word];
            let own = |n: usize| 2.0 * scatter(line, 4 * word.word + n) - 1.0;
            let (sin, cos) = (own(1) * TILT).sin_cos();
            let scale = sizes[word.word] * word.scale;
            let place = |[x, y]: [f32; 2]| {
                [
                    frame.size[0] / 2.0 + own(0) * STAGGER * em + scale * (x * cos - y * sin),
                    frame.size[1] / 2.0 + word.y + scale * (x * sin + y * cos),
                ]
            };
            let alpha = word.alpha * level;
            let after = scatter(line, 4 * word.word + 2) < ICONS_AFTER;
            stack::draw_icon(
                stage,
                placed,
                em,
                ICON_SIZE / DRAWN_SIZE,
                after,
                alpha,
                place,
            );
            if word.current {
                stack::draw_boxed(stage, placed, em, BOX_PADDING, alpha, place);
            } else {
                stage.shadow(&placed.sprite, stack::SHADOW * alpha, place);
                stage.text(&placed.sprite, stack::tint(frame.accents[0]), alpha, place);
            }
        }
    }
}
