//! Big words that pop and light up in the album's colors as they are sung.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_EXTRA_BOLD, core::Result};

use super::{Font, Frame, Ink, Look, mix, smooth};
use crate::overlay::ink::WHITE;

const FONT_SIZE: f32 = 54.0;
/// How faint words are before they are sung.
const WAITING_ALPHA: f32 = 0.34;
const WAITING_SCALE: f32 = 0.96;
/// How long a sung word takes to turn from the album's color to white.
const COOL_TIME: f32 = 0.5;

pub struct Kinetic {
    font: Font,
}

impl Kinetic {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_EXTRA_BOLD, FONT_SIZE * scale)?,
        })
    }
}

impl Look for Kinetic {
    fn font(&self) -> &Font {
        &self.font
    }

    fn max_width(&self) -> f32 {
        0.8
    }

    fn draw(&self, frame: &Frame) {
        for visit in frame.visits {
            let Some(block) = frame.blocks.get(&visit.line) else {
                continue;
            };
            let words = &frame.lines[visit.line].words;
            // The old line lifts away before the new one rises into the same spot.
            let entering = smooth((visit.age - 0.12) / 0.2);
            let staying = smooth((visit.left - 0.09) / 0.16);
            let alpha = entering * staying * frame.level;
            let drift = (1.0 - entering) * 0.35 - (1.0 - staying) * 0.8;
            let left = (frame.size[0] - block.width) / 2.0;
            let top = (frame.size[1] - block.height) / 2.0 + drift * self.font.size;
            // Lines take turns with the two album colors.
            let accent = frame.accents[visit.line % 2];

            let poses: Vec<_> = words
                .iter()
                .zip(&block.words)
                .map(|(word, placed)| {
                    let (scale, hop) = pop(frame.time - word.start);
                    placed.at(left.round(), top - hop * self.font.size, scale)
                })
                .collect();
            let lit = |since: f32| WAITING_ALPHA + (1.0 - WAITING_ALPHA) * smooth(since / 0.08);
            // All shadows first, so none falls on a neighboring word.
            for ((word, placed), pose) in words.iter().zip(&block.words).zip(&poses) {
                let since = frame.time - word.start;
                frame
                    .ink
                    .draw_shadow(&placed.sprite, *pose, alpha * lit(since));
            }
            for ((word, placed), pose) in words.iter().zip(&block.words).zip(&poses) {
                let since = frame.time - word.start;
                let warm =
                    smooth(since / 0.06) * (1.0 - smooth((frame.time - word.end) / COOL_TIME));
                let color = mix(WHITE, accent, warm);
                frame
                    .ink
                    .draw_text(&placed.sprite, *pose, color, alpha * lit(since));
            }
        }
    }
}

/// Size and upward hop of a word, `since` seconds after it is sung: a springy overshoot.
fn pop(since: f32) -> (f32, f32) {
    if since <= 0.0 {
        return (WAITING_SCALE, 0.0);
    }
    let spring = 1.0 - (-13.0 * since).exp() * (17.0 * since).cos();
    let hop = (-9.0 * since).exp() * (17.0 * since).sin().max(0.0);
    (
        WAITING_SCALE + (1.0 - WAITING_SCALE) * spring + 0.1 * hop,
        0.14 * hop,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_overshoot_then_settle_at_full_size() {
        assert_eq!(pop(-1.0), (WAITING_SCALE, 0.0));
        let peak = (0..60)
            .map(|ms10| pop(ms10 as f32 / 100.0).0)
            .fold(0.0, f32::max);
        assert!((1.03..1.12).contains(&peak), "{peak}");
        let (scale, hop) = pop(1.5);
        assert!((scale - 1.0).abs() < 0.001 && hop < 0.001);
    }
}
