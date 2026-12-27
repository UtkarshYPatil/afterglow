//! The song as a wall of capitals that keeps rising. Lines stand left, right or spread out, thin
//! until each letter is sung.

use windows::{
    Win32::Graphics::DirectWrite::{DWRITE_FONT_WEIGHT_EXTRA_BOLD, DWRITE_FONT_WEIGHT_LIGHT},
    core::Result,
};

use super::{
    Block, Font, Frame, Ink, Layout, Line, Look, Placed, WHITE, appears,
    letters::{self, Letter},
    scatter, smooth,
    stack::{self, LEAD, SHADOW},
};

const FONT_SIZE: f32 = 44.0;
/// Width of the wall, relative to the font size.
const WIDTH: f32 = 17.0;
const LINE: f32 = 1.12;
/// Every few lines, there is a gap this high.
const GROUP: usize = 3;
const GROUP_GAP: f32 = 0.95;
/// Lines further than this from the middle fade out.
const REACH: f32 = 4.3;
const FADE_LENGTH: f32 = 1.3;

/// Lines yet to be sung.
const WAITING_ALPHA: f32 = 0.66;
/// New letters are this much larger for a moment.
const LARGER: f32 = 0.32;
const SHRINK_TIME: f32 = 0.2;

pub struct Wall {
    font: Font,
    thin: Font,
}

impl Wall {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        let size = FONT_SIZE * scale;
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_EXTRA_BOLD, size)?,
            thin: ink.font(&families, DWRITE_FONT_WEIGHT_LIGHT, size)?,
        })
    }
}

impl Look for Wall {
    fn font(&self) -> &Font {
        &self.font
    }

    fn second_font(&self, _last: bool) -> Option<&Font> {
        Some(&self.thin)
    }

    fn layout(&self) -> Layout {
        // Stays up through short pauses: a wall that keeps vanishing would be restless.
        Layout {
            max_width: 0.7,
            max_ems: WIDTH,
            row_gap: 0.86,
            centered: false,
            earlier: 4,
            later: 4,
            linger: 5.0,
            whole_words: true,
            ..Layout::default()
        }
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn written(&self, word: &str) -> String {
        word.to_uppercase()
    }

    fn draw(&self, frame: &Frame) {
        let Some(line) = frame.visits.last().map(|visit| visit.line) else {
            return;
        };
        let rise = risen(frame.lines, line, frame.time) * self.distance(frame, line);

        let middle = frame.size[1] / 2.0 - rise;
        self.draw_line(frame, line, middle);
        let mut y = middle;
        for i in (0..line).rev().take_while(|i| frame.blocks.contains_key(i)) {
            y -= self.distance(frame, i);
            self.draw_line(frame, i, y);
        }
        let mut y = middle;
        for i in line + 1..frame.lines.len() {
            if !frame.blocks.contains_key(&i) {
                break;
            }
            y += self.distance(frame, i - 1);
            self.draw_line(frame, i, y);
        }
    }
}

impl Wall {
    /// From the middle of a line to the middle of the next one.
    fn distance(&self, frame: &Frame, line: usize) -> f32 {
        let em = self.font.size;
        let height = |line: usize| frame.blocks.get(&line).map_or(0.0, |block| block.height);
        let gap = if line % GROUP == GROUP - 1 {
            GROUP_GAP * em
        } else {
            0.0
        };
        ((height(line) + height(line + 1)) / 2.0).max(LINE * em) + gap
    }

    fn draw_line(&self, frame: &Frame, line: usize, middle: f32) {
        let em = self.font.size;
        let block = &frame.blocks[&line];
        // Lines of several rows count from closer to their edge, or they would fade while sung.
        let taller = (block.height / em - LINE).max(0.0) / 2.0;
        let away = (middle - frame.size[1] / 2.0).abs() / em - taller;
        let alpha = frame.presence() * smooth((REACH - away) / FADE_LENGTH);
        if alpha <= 0.0 {
            return;
        }
        let width = (WIDTH * em).min(frame.size[0] * self.layout().max_width);
        let left = (frame.size[0] - width) / 2.0;
        for shadow in [true, false] {
            for row in block.words.chunk_by(|a, b| a.row == b.row) {
                let shifts = shifts(row, width, scatter(line, 9), block);
                for (word, shift) in row.iter().zip(shifts) {
                    let at = [
                        left + word.x + shift + word.sprite.width / 2.0,
                        middle - block.height / 2.0 + word.y + word.sprite.height / 2.0,
                    ];
                    draw_word(frame, word, at, alpha, shadow);
                }
            }
        }
    }
}

/// How far the wall has moved from this line on to the next, from 0 to 1. It rises steadily, in
/// exactly the time from one line coming up to the next.
fn risen(lines: &[Line], line: usize, time: f32) -> f32 {
    let comes_up = |line: usize| appears(lines, line, super::LEAD);
    let here = comes_up(line);
    let next = if line + 1 < lines.len() {
        comes_up(line + 1)
    } else {
        lines[line].end
    };
    ((time - here) / (next - here).max(0.1)).clamp(0.0, 1.0)
}

/// How far to move each word of a row, to put the row left, right or spread it out.
fn shifts(row: &[Placed], width: f32, chance: f32, block: &Block) -> Vec<f32> {
    let last = &row[row.len() - 1];
    let ends = |word: &Placed| word.x + word.sprite.width;
    let room = (width - ends(last).max(ends(&row[0]))).max(0.0);
    let fits_one_row = last.row == 0 && block.words.len() == row.len();
    if chance < 0.35 {
        vec![0.0; row.len()]
    } else if chance < 0.6 || row.len() < 3 || !fits_one_row || ends(last) < ends(&row[0]) {
        vec![room; row.len()]
    } else {
        let gap = room / (row.len() - 1) as f32;
        (0..row.len()).map(|i| i as f32 * gap).collect()
    }
}

fn draw_word(frame: &Frame, word: &Placed, at: [f32; 2], alpha: f32, shadow: bool) {
    let since =
        |letter: usize| frame.time - (word.start - LEAD / 2.0) - letter as f32 * word.letter_time();
    let strength = alpha * if shadow { SHADOW } else { 1.0 };
    let sprite = &word.sprite;
    let count = sprite.letters.len();
    let sung = (0..count).take_while(|i| since(*i) >= 0.0).count();
    if sung > 0 {
        let letter = |i: usize, _| Letter {
            y: 0.0,
            scale: 1.0 + LARGER * (1.0 - smooth(since(i) / SHRINK_TIME)),
            alpha: if i < sung { strength } else { 0.0 },
            blur: 0.0,
        };
        let color: Option<&dyn Fn(f32) -> _> = if shadow { None } else { Some(&|_| WHITE) };
        let place = |[x, y]: [f32; 2]| [at[0] + x, at[1] + y];
        letters::draw(frame.stage, sprite, letter, color, place);
    }
    let Some(thin) = word.second.as_ref().filter(|_| sung < count) else {
        return;
    };
    // The thin letters are narrower, so they are spread to stand where the thick ones will.
    let stretch = sprite.width / thin.width.max(1.0);
    let from = sung
        .checked_sub(1)
        .map_or(0.0, |i| thin.letters[i.min(thin.letters.len() - 1)]);
    let place = |[x, y]: [f32; 2]| [at[0] + stretch * x, at[1] + y];
    let strength = strength * WAITING_ALPHA;
    if shadow {
        frame
            .stage
            .shadow_part(thin, [from, 1.0], |_| strength, place);
    } else {
        let tone = |_| super::stage::Tone::new(stack::tint(frame.accents[0]), strength);
        frame.stage.text_part(thin, [from, 1.0], tone, place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::lyrics::visits;

    #[test]
    fn rises_without_jumps_as_lines_change() {
        let line = |start: f32| Line {
            start,
            end: start + 0.5,
            words: Vec::new(),
        };
        // Slow, fast, and faster than a line's lead.
        let lines = [1.0, 4.0, 5.0, 5.2, 5.4, 9.0].map(line);
        let layout = Layout {
            linger: 5.0,
            ..Layout::default()
        };
        let height = |ms: i32| {
            let time = ms as f32 / 1000.0;
            let line = visits(&lines, time, &layout).last().unwrap().line;
            line as f32 + risen(&lines, line, time)
        };
        for ms in 700..8900 {
            let step = height(ms + 1) - height(ms);
            assert!((0.0..0.02).contains(&step), "{step} at {ms} ms");
        }
    }
}
