//! One row that keeps changing: new letters drop in from above and push the old ones out below.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Placed, WHITE,
    letters::{self, Letter, lit},
    smooth,
    stack::{self, LEAD, SHADOW, Spring},
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 76.0;
const MAX_ROW: f32 = 7.5;
/// Where every row starts, measured from the middle of the screen.
const LEFT: f32 = -2.9;
const ICON_SIZE: f32 = 1.25;
const ICON_GAP: f32 = 0.3;

/// Letters drop from this far above, one after another.
const HEIGHT: f32 = 1.1;
const LETTER_DELAY: f32 = 0.028;
const LETTER_FADE: f32 = 0.08;
const BLUR: f32 = 0.05;
const DROP: Spring = Spring {
    pace: 24.0,
    damping: 0.62,
};
const DROP_TIME: f32 = 0.5;
/// Old letters fall this far, almost together, and are gone by then.
const DEPTH: f32 = 0.9;
const FALL_TIME: f32 = 0.13;
const FALL_DELAY: f32 = 0.012;
/// How a new icon grows.
const POP: Spring = Spring {
    pace: 20.0,
    damping: 0.6,
};
const POP_SCALE: f32 = 0.35;

/// When light passes over the key word after its row is complete, and how long that takes.
const LIGHT_DELAY: f32 = 0.3;
const LIGHT_TIME: f32 = 0.4;

pub struct SlotMachine {
    font: Font,
    icons: Font,
}

impl SlotMachine {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        let size = FONT_SIZE * scale;
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, size)?,
            icons: ink.icon_font(ICON_SIZE * size)?,
        })
    }
}

impl Look for SlotMachine {
    fn font(&self) -> &Font {
        &self.font
    }

    fn icons(&self) -> Option<&Font> {
        Some(&self.icons)
    }

    fn layout(&self) -> Layout {
        let stacked = Layout::stacked();
        Layout {
            max_ems: MAX_ROW,
            centered: false,
            // An old row stays until new letters push it out, however long that takes.
            crossfade: stacked.linger,
            ..stacked
        }
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn draw(&self, frame: &Frame) {
        let rows = rows(frame);
        for shadow in [true, false] {
            for (i, row) in rows.iter().enumerate() {
                self.draw_row(frame, row, rows.get(i + 1), shadow);
            }
        }
        self.draw_icon(frame, &rows);
    }
}

/// A row that has come up.
struct Row<'a> {
    words: &'a [Placed],
    /// The number of the key word, if it is in this row.
    key: Option<usize>,
    level: f32,
}

/// All rows of the lines on screen that have come up, oldest first.
fn rows<'a>(frame: &Frame<'a>) -> Vec<Row<'a>> {
    let mut rows = Vec::new();
    for visit in frame.visits {
        let Some(block) = frame.blocks.get(&visit.line) else {
            continue;
        };
        let level = frame.level * smooth(visit.left / stack::FADE);
        let mut first = 0;
        for words in block.words.chunk_by(|a, b| a.row == b.row) {
            if words[0].start - LEAD <= frame.time {
                let key = block.key.and_then(|key| key.checked_sub(first));
                rows.push(Row {
                    words,
                    key: key.filter(|key| *key < words.len()),
                    level,
                });
            }
            first += words.len();
        }
    }
    rows
}

/// When a letter starts to drop in.
fn drops_at(word: &Placed, letter: usize) -> f32 {
    word.start - LEAD + letter as f32 * LETTER_DELAY
}

/// How far each letter of a row reaches, and when it starts to drop in.
fn letters_of(row: &[Placed]) -> impl Iterator<Item = (f32, f32)> {
    row.iter().flat_map(|word| {
        let ends = word.sprite.letters.iter().enumerate();
        ends.map(move |(i, end)| (word.x + end * word.sprite.width, drops_at(word, i)))
    })
}

/// When new letters reach this far. If they never do, the last one pushes out everything beyond.
fn reaches(letters: impl Iterator<Item = (f32, f32)>, x: f32) -> f32 {
    let mut last = f32::INFINITY;
    for (end, time) in letters {
        last = time;
        if end >= x {
            break;
        }
    }
    last
}

impl SlotMachine {
    fn draw_row(&self, frame: &Frame, row: &Row, next: Option<&Row>, shadow: bool) {
        let em = self.font.size;
        let strength = row.level * if shadow { SHADOW } else { 1.0 };
        let complete = row.words[row.words.len() - 1].start + LIGHT_DELAY;
        for (number, word) in row.words.iter().enumerate() {
            let pushed = next.map_or(f32::INFINITY, |next| {
                reaches(letters_of(next.words), word.x)
            });
            let letter = |i: usize, _| {
                let since = frame.time - drops_at(word, i);
                let since_pushed = frame.time - pushed - i as f32 * FALL_DELAY;
                let falling = (since_pushed / FALL_TIME).clamp(0.0, 1.0);
                let above = if since < DROP_TIME {
                    HEIGHT * (1.0 - DROP.at(since))
                } else {
                    0.0
                };
                Letter {
                    y: em * (DEPTH * falling * falling - above),
                    alpha: strength * (since / LETTER_FADE).clamp(0.0, 1.0) * (1.0 - falling),
                    blur: BLUR * em * (1.0 - smooth(since / (2.0 * LETTER_FADE)) + falling),
                }
            };
            let passed = if row.key == Some(number) {
                (frame.time - complete) / LIGHT_TIME
            } else {
                0.0
            };
            let color = lit(passed);
            let color: Option<&dyn Fn(f32) -> _> = if shadow { None } else { Some(&color) };
            let middle = [
                frame.size[0] / 2.0 + LEFT * em + word.x + word.sprite.width / 2.0,
                frame.size[1] / 2.0,
            ];
            let place = |[x, y]: [f32; 2]| [middle[0] + x, middle[1] + y];
            letters::draw(frame.stage, &word.sprite, letter, color, place);
        }
    }

    /// The icon of the latest word that has one, in front of the row.
    fn draw_icon(&self, frame: &Frame, rows: &[Row]) {
        let latest = rows.iter().rev().find_map(|row| {
            let words = row.words.iter().rev();
            words
                .filter(|word| word.start - LEAD <= frame.time)
                .find_map(|word| Some((word.icon.as_ref()?, word.start, row.level)))
        });
        let Some((icon, start, level)) = latest else {
            return;
        };
        let scale = POP_SCALE + (1.0 - POP_SCALE) * POP.at(frame.time - (start - LEAD));
        let em = self.font.size;
        let middle = [
            frame.size[0] / 2.0 + (LEFT - ICON_GAP) * em - icon.width / 2.0,
            frame.size[1] / 2.0 + stack::BOX_LOWER * em,
        ];
        let place = |[x, y]: [f32; 2]| [middle[0] + scale * x, middle[1] + scale * y];
        frame.stage.shadow(icon, SHADOW * level, place);
        frame.stage.text(icon, WHITE, level, place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_letters_push_out_old_words_as_they_reach_them() {
        let letters = [(10.0, 1.0), (20.0, 1.1), (50.0, 3.0)];
        let pushed = |x: f32| reaches(letters.into_iter(), x);
        assert_eq!(pushed(0.0), 1.0);
        assert_eq!(pushed(15.0), 1.1);
        assert_eq!(pushed(30.0), 3.0, "waits for the next word");
        assert_eq!(
            pushed(90.0),
            3.0,
            "goes with the last one if none gets there"
        );
        assert_eq!(reaches([].into_iter(), 0.0), f32::INFINITY);
    }
}
