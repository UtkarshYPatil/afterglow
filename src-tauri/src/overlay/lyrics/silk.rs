//! Words come into focus where they stand, like a lens finding them. Gold follows the voice, and
//! the line before goes soft.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Placed, WHITE,
    letters::gold,
    mix, scatter, smooth,
    stack::{self, LEAD, SHADOW, SLIDE},
    stage::Tone,
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 70.0;
const MAX_ROW: f32 = 8.0;
const ROW: f32 = 1.15;
const ICON_SIZE: f32 = 1.2;
/// Words are a little out of line: how far they are shifted, and tilted in radians.
const SHIFT: f32 = 0.03;
const TILT: f32 = 0.02;

/// How long a letter takes to come into focus, and how long after the one before.
const FOCUS_TIME: f32 = 0.18;
const LETTER_DELAY: f32 = 0.036;
const BLUR: f32 = 0.16;
/// Gold passes this long after a letter is there. Then the letter takes the album's color.
const GOLD_DELAY: f32 = 0.24;
const GOLD_RISE: f32 = 0.09;
const GOLD_FALL: f32 = 0.2;
/// How much of the album's color sung words take.
const SUNG_TINT: f32 = 0.75;

/// A new row starts below the old one. After this long the old one leaves, and it moves up.
const WAIT: f32 = 0.22;
const LEAVE_TIME: f32 = 0.15;
const LEAVE_HEIGHT: f32 = 0.85;

pub struct Silk {
    font: Font,
    icons: Font,
}

impl Silk {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        let size = FONT_SIZE * scale;
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, size)?,
            icons: ink.icon_font(ICON_SIZE * size)?,
        })
    }
}

impl Look for Silk {
    fn font(&self) -> &Font {
        &self.font
    }

    fn icons(&self) -> Option<&Font> {
        Some(&self.icons)
    }

    fn layout(&self) -> Layout {
        Layout {
            max_ems: MAX_ROW,
            inline_icons: true,
            // Until the new row has settled in its place.
            crossfade: WAIT + 0.4,
            ..Layout::stacked()
        }
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn draw(&self, frame: &Frame) {
        let mut rows = Vec::new();
        for visit in frame.visits {
            let Some(block) = frame.blocks.get(&visit.line) else {
                continue;
            };
            let level = frame.level * smooth(visit.left / stack::FADE);
            let mut first = 0;
            for words in block.words.chunk_by(|a, b| a.row == b.row) {
                if words[0].start - LEAD <= frame.time {
                    rows.push((words, block.width / 2.0, visit.line, first, level));
                }
                first += words.len();
            }
        }
        for shadow in [true, false] {
            for (i, (words, middle, line, first, level)) in rows.iter().enumerate() {
                let moved = |row: &[Placed]| frame.time - (row[0].start - LEAD) - WAIT;
                let old_level = i.checked_sub(1).map_or(0.0, |old| rows[old].4);
                let up = height_reached(moved(words), old_level / frame.level);
                let leaving = rows
                    .get(i + 1)
                    .map_or(0.0, |next| smooth(moved(next.0) / LEAVE_TIME));
                if leaving >= 1.0 {
                    continue;
                }
                let row = Row {
                    y: frame.size[1] / 2.0
                        + self.font.size * ((1.0 - up) * ROW - leaving * LEAVE_HEIGHT),
                    shift: frame.size[0] / 2.0 - middle,
                    leaving,
                    level: *level,
                };
                for (number, word) in words.iter().enumerate() {
                    if word.start - LEAD <= frame.time {
                        self.draw_word(frame, &row, word, [*line, first + number], shadow);
                    }
                }
            }
        }
    }
}

/// How far a new row has moved up into its place, from 0 to 1. It takes the place at once if there
/// is no old row, or as the old one fades by itself.
fn height_reached(since: f32, old_level: f32) -> f32 {
    1.0 - (1.0 - SLIDE.at(since)) * old_level.clamp(0.0, 1.0)
}

struct Row {
    y: f32,
    shift: f32,
    /// From 0 to 1 as it goes.
    leaving: f32,
    level: f32,
}

impl Silk {
    fn draw_word(&self, frame: &Frame, row: &Row, word: &Placed, id: [usize; 2], shadow: bool) {
        let em = self.font.size;
        let own = |n: usize| 2.0 * scatter(id[0], 4 * id[1] + n) - 1.0;
        let (sin, cos) = (own(0) * TILT).sin_cos();
        let middle = [
            row.shift + word.x + word.sprite.width / 2.0,
            row.y + own(1) * SHIFT * em,
        ];
        let place =
            |[x, y]: [f32; 2]| [middle[0] + x * cos - y * sin, middle[1] + x * sin + y * cos];
        let sung = mix(WHITE, stack::tint(frame.accents[0]), SUNG_TINT);
        let since = frame.time - (word.start - LEAD);
        let tone = |letter: f32| {
            let since = since - letter * LETTER_DELAY;
            let focus = smooth(since / FOCUS_TIME);
            let after = since - GOLD_DELAY;
            let faded = smooth((after - GOLD_RISE) / GOLD_FALL);
            let golden = smooth(after / GOLD_RISE) * (1.0 - faded);
            Tone {
                rgb: gold(golden, mix(WHITE, sung, faded)),
                alpha: focus * (1.0 - row.leaving) * row.level,
                blur: BLUR * em * (1.0 - focus + row.leaving),
            }
        };
        let letters = word.sprite.letters.len() as f32;
        let across = |at: f32| tone(at * letters);
        if let Some(icon) = &word.icon {
            let away = (word.sprite.width + icon.width) / 2.0 + super::block::ICON_GAP * em;
            let place = |[x, y]: [f32; 2]| place([x - away, y + stack::BOX_LOWER * em]);
            if shadow {
                let alpha = SHADOW * tone(0.0).alpha;
                frame.stage.shadow(icon, alpha, place);
            } else {
                let whole = [0.0, 1.0];
                frame.stage.text_part(icon, whole, |_| tone(0.0), place);
            }
        }
        if shadow {
            let alpha = |at: f32| SHADOW * across(at).alpha;
            frame
                .stage
                .shadow_part(&word.sprite, [0.0, 1.0], alpha, place);
        } else {
            frame
                .stage
                .text_part(&word.sprite, [0.0, 1.0], across, place);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_row_never_jumps_when_the_old_one_fades_first() {
        assert_eq!(height_reached(-0.1, 1.0), 0.0, "waits below the old row");
        assert_eq!(height_reached(-0.1, 0.0), 1.0, "nothing to wait for");
        assert!((height_reached(1.0, 1.0) - 1.0).abs() < 0.001);
        // The old row runs out before the new one has moved.
        let heights: Vec<f32> = (0..=15)
            .map(|ms10| height_reached(-0.05, smooth((15 - ms10) as f32 / 15.0)))
            .collect();
        assert!(heights.windows(2).all(|w| (w[1] - w[0]).abs() < 0.15));
        assert_eq!(heights[15], 1.0);
    }
}
