//! The whole song on a tilted wall that floats up line by line.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_BOLD, core::Result};

use super::{CROSSFADE, Font, Frame, Ink, Layout, Look, pop, smooth, sung_color};

const FONT_SIZE: f32 = 32.0;
/// Opacity of lines already sung, and of those to come.
const SUNG_ALPHA: f32 = 0.4;
const WAITING_ALPHA: f32 = 0.24;
/// How long the wall takes to rise by one line.
const RISE_TIME: f32 = 0.6;
/// Gap between lines, relative to the font size.
const LINE_GAP: f32 = 0.3;
/// The wall turns gently between these angles, in degrees.
const TILT: f32 = 32.0;
const SWAY: f32 = 2.5;

pub struct Wall {
    font: Font,
}

impl Wall {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_BOLD, FONT_SIZE * scale)?,
        })
    }
}

impl Look for Wall {
    fn font(&self) -> &Font {
        &self.font
    }

    fn layout(&self) -> Layout {
        // Enough lines to fill a 4K screen without scaling, where more of them fit.
        // Stays up through short pauses: a wall that keeps vanishing would be restless.
        Layout {
            max_width: 0.56,
            centered: false,
            earlier: 6,
            later: 6,
            linger: 5.0,
            ..Layout::default()
        }
    }

    fn tilt(&self, time: f32) -> Option<f32> {
        Some(TILT + SWAY * (0.4 * time).sin())
    }

    fn draw(&self, frame: &Frame) {
        let Some(visit) = frame.visits.last() else {
            return;
        };
        let Some(current) = frame.blocks.get(&visit.line) else {
            return;
        };
        let gap = LINE_GAP * self.font.size;
        // Fast lines leave less time: the rise must finish before the next one starts.
        let time_as_current = visit.age + visit.left - CROSSFADE;
        let rise = smooth(visit.age / time_as_current.clamp(0.01, RISE_TIME));
        // Distances are measured from the top of the current line.
        let before = visit.line.checked_sub(1).and_then(|i| frame.blocks.get(&i));
        let here = current.height / 2.0;
        let there = before.map_or(here, |b| -gap - b.height / 2.0);
        let origin = frame.size[1] / 2.0 - (there + (here - there) * rise);

        let mut top = origin;
        for line in (0..visit.line).rev() {
            let Some(block) = frame.blocks.get(&line) else {
                break;
            };
            top -= gap + block.height;
            // The line just sung dims as the next one takes over.
            let share = if line + 1 == visit.line { rise } else { 1.0 };
            self.draw_line(frame, line, top, 1.0 + (SUNG_ALPHA - 1.0) * share);
        }
        let mut top = origin;
        for line in visit.line..frame.lines.len() {
            let Some(block) = frame.blocks.get(&line) else {
                break;
            };
            self.draw_line(frame, line, top, 1.0);
            top += block.height + gap;
        }
    }
}

impl Wall {
    /// `sung_alpha` is the opacity of words that have been sung.
    fn draw_line(&self, frame: &Frame, line: usize, top: f32, sung_alpha: f32) {
        let block = &frame.blocks[&line];
        let half = frame.size[1] / 2.0;
        // Lines dissolve toward the top and bottom, before the wall's near side, which looks
        // larger, would be cut off.
        let from_middle = (top + block.height / 2.0 - half).abs() / half;
        let alpha = frame.presence() * smooth((0.78 - from_middle) * 2.8);
        if alpha <= 0.0 {
            return;
        }
        let left = frame.size[0] * 0.23;
        let accent = frame.accents[line % 2];
        let drawn: Vec<_> = frame.lines[line]
            .words
            .iter()
            .zip(&block.words)
            .map(|(word, placed)| {
                let since = frame.time - word.start;
                let lit = WAITING_ALPHA + (sung_alpha - WAITING_ALPHA) * smooth(since / 0.08);
                let (scale, _) = pop(since);
                (
                    word,
                    &placed.sprite,
                    placed.at(left, top, scale),
                    alpha * lit,
                )
            })
            .collect();
        for (_, sprite, pose, alpha) in &drawn {
            frame.ink.draw_shadow(sprite, *pose, *alpha);
        }
        for (word, sprite, pose, alpha) in &drawn {
            let color = sung_color(word, frame.time, accent);
            frame.ink.draw_text(sprite, *pose, color, *alpha);
        }
    }
}
