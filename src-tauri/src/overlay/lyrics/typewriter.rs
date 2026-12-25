//! Lyrics typed out as lines of code, with a blinking cursor and the last lines above.

use windows::{
    Win32::Graphics::{Direct2D::Common::D2D_RECT_F, DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD},
    core::Result,
};

use super::{Font, Frame, Ink, Layout, Look, ease_out, progress};
use crate::overlay::ink::{Pose, Rgb, Sprite, WHITE};

const FONT_SIZE: f32 = 32.0;
const PROMPT: &str = "❯";
/// Opacity of the previous line and the one before it.
const HISTORY_ALPHA: [f32; 2] = [0.42, 0.2];
/// Letters are typed at this pace at most, so long notes don't type in slow motion.
const SECONDS_PER_LETTER: f32 = 0.055;
const BLINKS_PER_SECOND: f32 = 1.6;
/// The cursor stays solid for this long after typing.
const BLINK_PAUSE: f32 = 0.4;

pub struct Typewriter {
    font: Font,
    prompt: Sprite,
}

impl Typewriter {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Cascadia Code", "Consolas"];
        let font = ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, FONT_SIZE * scale)?;
        let prompt = ink.sprite(PROMPT, &font)?;
        Ok(Self { font, prompt })
    }
}

impl Look for Typewriter {
    fn font(&self) -> &Font {
        &self.font
    }

    fn layout(&self) -> Layout {
        let earlier = HISTORY_ALPHA.len();
        Layout {
            max_width: 0.86,
            centered: false,
            earlier,
            ..Layout::default()
        }
    }

    fn draw(&self, frame: &Frame) {
        // The line being replaced is already part of the history above the current one.
        let Some(visit) = frame.visits.last() else {
            return;
        };
        let Some(block) = frame.blocks.get(&visit.line) else {
            return;
        };
        let level = frame.presence();
        // A line on its own already fades in with everything else.
        let appearing = if frame.visits.len() == 1 {
            1.0
        } else {
            visit.entering()
        };
        let left = (2.0 * self.font.size).round();
        let bottom = frame.size[1] * 0.86;
        // Older lines scroll up to make room.
        let scroll = (1.0 - ease_out(visit.age / 0.3)) * block.height;
        let mut top = bottom - block.height + scroll;

        self.draw_line(frame, visit.line, left, top, level * appearing, true);
        for (back, alpha) in HISTORY_ALPHA.iter().enumerate() {
            let Some(line) = visit.line.checked_sub(back + 1) else {
                break;
            };
            let Some(block) = frame.blocks.get(&line) else {
                break;
            };
            top -= block.height;
            // Each line dims from the brightness it had one step ago.
            let before = if back == 0 {
                1.0
            } else {
                HISTORY_ALPHA[back - 1]
            };
            let dimmed = before + (alpha - before) * ease_out(visit.age / 0.3);
            self.draw_line(frame, line, left, top, level * dimmed, false);
        }
    }
}

impl Typewriter {
    fn draw_line(&self, frame: &Frame, line: usize, x: f32, y: f32, alpha: f32, current: bool) {
        let block = &frame.blocks[&line];
        let words = &frame.lines[line].words;
        let ink = frame.ink;
        let y = y.round();
        let prompt = Pose {
            x: x - 1.5 * self.font.size,
            y,
            scale: 1.0,
        };
        ink.draw_shadow(&self.prompt, prompt, alpha);
        ink.draw_text(&self.prompt, prompt, frame.accents[0], alpha);

        let mut cursor = (x, y);
        let mut idle = f32::INFINITY;
        for (word, placed) in words.iter().zip(&block.words) {
            let letters = word.text.chars().count() as f32;
            let typed = if current {
                let quick = (word.end - word.start).min(letters * SECONDS_PER_LETTER);
                let shown = ((frame.time - word.start) / quick.max(0.001)).clamp(0.0, 1.0);
                // Whole letters, as if a key had been pressed.
                (shown * letters).ceil() / letters
            } else {
                1.0
            };
            if typed <= 0.0 {
                break;
            }
            let pose = placed.at(x, y, 1.0);
            // The shadow covers the whole word, so it waits until most of it is there.
            ink.draw_shadow(&placed.sprite, pose, alpha * typed * typed);
            ink.draw_part(
                &placed.sprite,
                pose,
                tint(&word.text, frame.accents),
                alpha,
                0.0,
                typed,
            );
            cursor = (pose.x + placed.sprite.width * typed, pose.y);
            idle = if progress(word, frame.time) < 1.0 {
                0.0
            } else {
                frame.time - word.end
            };
        }
        let blink_on = idle < BLINK_PAUSE || (frame.time * BLINKS_PER_SECOND).fract() < 0.55;
        if current && blink_on {
            let left = cursor.0 + 0.12 * self.font.size;
            let area = D2D_RECT_F {
                left,
                top: cursor.1 + 0.16 * self.font.size,
                right: left + 0.55 * self.font.size,
                bottom: cursor.1 + 1.2 * self.font.size,
            };
            ink.fill_box(area, 2.0 * frame.scale, frame.accents[1], alpha * 0.9);
        }
    }
}

/// Colors words as an editor would: the same word always gets the same color, most stay white.
fn tint(word: &str, accents: [Rgb; 2]) -> Rgb {
    let sum: u32 = word.to_lowercase().bytes().map(u32::from).sum();
    match sum % 5 {
        0 | 1 => accents[(sum % 5) as usize],
        _ => WHITE,
    }
}
