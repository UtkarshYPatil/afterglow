//! Short phrases in two centered rows. Letters rise into place one after another, and one word
//! gets a box or a passing light.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Placed, Stage, WHITE,
    letters::{self, Letter, lit},
    scatter, smooth,
    stack::{self, LEAD, SHADOW, SLIDE, Spring},
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 76.0;
const MAX_ROW: f32 = 12.5;
const ROWS: usize = 2;
const ROW: f32 = 1.2;
const ICON_SIZE: f32 = 1.2;
/// Words are a little out of line: how far they are shifted, and tilted in radians.
const SHIFT: f32 = 0.04;
const TILT: f32 = 0.022;

/// Letters start this far below their place and blurred, one after another.
const DEPTH: f32 = 0.55;
const BLUR: f32 = 0.09;
const LETTER_DELAY: f32 = 0.03;
const LETTER_FADE: f32 = 0.12;
const RISE: Spring = Spring {
    pace: 26.0,
    damping: 0.78,
};
const RISE_TIME: f32 = 0.4;

/// How long the box or the light takes to pass over the key word.
const PASS_TIME: f32 = 0.38;
const BOX_PADDING: f32 = 0.05;
/// A finished phrase dissolves from the middle, where the next one starts.
pub const DISSOLVE: f32 = 0.2;
const DISSOLVE_WIDTH: f32 = 4.0;

pub struct Butter {
    font: Font,
    icons: Font,
}

impl Butter {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        let size = FONT_SIZE * scale;
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, size)?,
            icons: ink.icon_font(ICON_SIZE * size)?,
        })
    }
}

impl Look for Butter {
    fn font(&self) -> &Font {
        &self.font
    }

    fn icons(&self) -> Option<&Font> {
        Some(&self.icons)
    }

    fn layout(&self) -> Layout {
        Layout {
            max_width: 0.7,
            max_ems: MAX_ROW,
            crossfade: DISSOLVE,
            inline_icons: true,
            ..Layout::stacked()
        }
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn draw(&self, frame: &Frame) {
        for visit in frame.visits {
            let Some(block) = frame.blocks.get(&visit.line) else {
                continue;
            };
            // Long lines come in several phrases.
            let mut phrases = block
                .words
                .chunk_by(|a, b| a.row / ROWS == b.row / ROWS)
                .peekable();
            let mut first = 0;
            while let Some(words) = phrases.next() {
                let replaced = phrases.peek().map_or(f32::INFINITY, |next| {
                    next[0].start - LEAD + DISSOLVE - frame.time
                });
                let phrase = Phrase {
                    words,
                    line: visit.line,
                    first,
                    key: block.key,
                    left: visit.left.min(replaced),
                };
                first += words.len();
                if phrase.left > 0.0 && words[0].start - LEAD <= frame.time {
                    self.draw_phrase(frame, &phrase);
                }
            }
        }
    }
}

struct Phrase<'a> {
    words: &'a [Placed],
    line: usize,
    /// The number of its first word in the line.
    first: usize,
    key: Option<usize>,
    /// Seconds until it is gone.
    left: f32,
}

impl Butter {
    fn draw_phrase(&self, frame: &Frame, phrase: &Phrase) {
        let em = self.font.size;
        let words = phrase.words;
        let (top, bottom) = (words[0].row, words[words.len() - 1].row);
        let middle_row = (top + bottom) as f32 / 2.0;
        // All shadows first, so none falls on a neighboring word.
        for shadow in [true, false] {
            let mut number = phrase.first;
            for row in words.chunk_by(|a, b| a.row == b.row) {
                let y = frame.size[1] / 2.0 + (row[0].row as f32 - middle_row) * ROW * em;
                let shift = frame.size[0] / 2.0 - row_middle(row, frame.time);
                for word in row {
                    if word.start - LEAD <= frame.time {
                        self.draw_word(frame, phrase, number, word, [shift, y], shadow);
                    }
                    number += 1;
                }
            }
        }
    }

    fn draw_word(
        &self,
        frame: &Frame,
        phrase: &Phrase,
        number: usize,
        word: &Placed,
        [shift, y]: [f32; 2],
        shadow: bool,
    ) {
        let em = self.font.size;
        let own = |n: usize| 2.0 * scatter(phrase.line, 4 * number + n) - 1.0;
        let since = frame.time - (word.start - LEAD);
        let middle = shift + word.x + word.sprite.width / 2.0;
        let from_center = (middle - frame.size[0] / 2.0).abs() / em;
        let staying = staying(phrase.left, from_center);

        let (sin, cos) = (own(0) * TILT).sin_cos();
        let y = y + own(1) * SHIFT * em;
        let place = |[px, py]: [f32; 2]| [middle + px * cos - py * sin, y + px * sin + py * cos];
        let next = phrase.words.get(number - phrase.first + 1);
        let rising = Rising {
            word,
            since,
            staying,
            alpha: frame.level * staying,
            passed: if phrase.key == Some(number) {
                passed(word, next, since)
            } else {
                0.0
            },
            boxed: is_boxed(phrase.line),
            inside: &|_| 1.0,
        };
        rising.draw(frame.stage, em, shadow, place);
    }
}

/// 1 while a word stays, falling to 0 as its phrase dissolves. The first to go are those where the
/// next phrase starts. `away` is the distance from there, relative to the font size.
pub fn staying(left: f32, away: f32) -> f32 {
    let here = DISSOLVE * 0.4 * (1.0 - (away / DISSOLVE_WIDTH).min(1.0));
    smooth((left - here) / (DISSOLVE * 0.6))
}

/// How far the box or the light has passed over a key word, starting once it has been sung.
pub fn passed(word: &Placed, next: Option<&Placed>, since: f32) -> f32 {
    let sung = next.map_or(0.0, |next| next.start - word.start);
    let settled = word.sprite.letters.len() as f32 * LETTER_DELAY + LETTER_FADE;
    (since - sung.max(settled)) / PASS_TIME
}

/// Whether the key word of this line gets a box. Otherwise, it gets a light.
pub fn is_boxed(line: usize) -> bool {
    scatter(line, 1) < 0.5
}

/// A word whose letters rise into place one after another.
pub struct Rising<'a> {
    pub word: &'a Placed,
    /// Seconds since it appeared.
    pub since: f32,
    pub staying: f32,
    pub alpha: f32,
    /// How far the box or the light has passed over it. 0 for words that get neither.
    pub passed: f32,
    pub boxed: bool,
    /// How visible letters are that end this far across the word, if there may be no room for them.
    pub inside: &'a dyn Fn(f32) -> f32,
}

impl Rising<'_> {
    /// Draws the word or its shadow. `place` turns pixels around the word's middle into pixels on
    /// the screen, and `em` is the font size.
    pub fn draw(&self, stage: &Stage, em: f32, shadow: bool, place: impl Fn([f32; 2]) -> [f32; 2]) {
        let &Self { word, staying, .. } = self;
        let strength = self.alpha * if shadow { SHADOW } else { 1.0 };
        let rising = |letter: usize, end: f32| {
            let strength = strength * (self.inside)(end);
            let since = self.since - letter as f32 * LETTER_DELAY;
            if since > RISE_TIME && staying >= 1.0 {
                return Letter {
                    scale: 1.0,
                    y: 0.0,
                    alpha: strength,
                    blur: 0.0,
                };
            }
            Letter {
                scale: 1.0,
                y: DEPTH * em * (1.0 - RISE.at(since)),
                alpha: strength * (since / LETTER_FADE).clamp(0.0, 1.0),
                blur: BLUR * em * (1.0 - smooth(since / (1.5 * LETTER_FADE)) + 1.0 - staying),
            }
        };
        let color = lit(if self.boxed { 0.0 } else { self.passed });
        let color: Option<&dyn Fn(f32) -> _> = if shadow { None } else { Some(&color) };

        if let Some(icon) = &word.icon {
            let away = (word.sprite.width + icon.width) / 2.0 + super::block::ICON_GAP * em;
            let place = |[px, py]: [f32; 2]| place([px - away, py + stack::BOX_LOWER * em]);
            letters::draw(stage, icon, |_, _| rising(0, 0.0), color, place);
        }
        let first = usize::from(word.icon.is_some());
        letters::draw(
            stage,
            &word.sprite,
            |i, end| rising(first + i, end),
            color,
            &place,
        );
        if self.boxed && self.passed > 0.0 && !shadow {
            self.draw_box(stage, em, place);
        }
    }

    /// Covers the word from right to left with a box, and draws it again on top in black.
    fn draw_box(&self, stage: &Stage, em: f32, place: impl Fn([f32; 2]) -> [f32; 2]) {
        let alpha = self.alpha * (self.inside)(1.0);
        let (word, share) = (self.word, smooth(self.passed));
        let edge = word.sprite.width / 2.0 + BOX_PADDING * em;
        let half = [edge * share, stack::BOX_HEIGHT * em / 2.0];
        let middle = [edge * (1.0 - share), stack::BOX_LOWER * em];
        stage.fill(half, 0.0, WHITE, alpha, |[x, y]| {
            place([middle[0] + x, middle[1] + y])
        });
        let covered = ((middle[0] - half[0]) / word.sprite.width + 0.5).clamp(0.0, 1.0);
        let tone = |_| super::stage::Tone::new([0.0; 3], alpha);
        stage.text_part(&word.sprite, [covered, 1.0], tone, &place);
    }
}

/// The middle of the part of a row that has arrived, gliding on as more words do.
fn row_middle(row: &[Placed], time: f32) -> f32 {
    let mut edges = row[0].edges();
    let mut last = (edges[0] + edges[1]) / 2.0;
    let mut middle = last;
    for word in &row[1..] {
        let [left, right] = word.edges();
        edges = [edges[0].min(left), edges[1].max(right)];
        let next = (edges[0] + edges[1]) / 2.0;
        middle += (next - last) * SLIDE.at(time - (word.start - LEAD));
        last = next;
    }
    middle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases_dissolve_first_where_the_next_one_starts() {
        for away in [0.0, 2.0, 50.0] {
            assert_eq!(staying(DISSOLVE, away), 1.0);
            assert_eq!(staying(0.0, away), 0.0);
        }
        assert!(staying(DISSOLVE / 2.0, 0.0) < staying(DISSOLVE / 2.0, 2.0));
        assert!(staying(DISSOLVE / 2.0, 2.0) < staying(DISSOLVE / 2.0, 50.0));
    }
}
