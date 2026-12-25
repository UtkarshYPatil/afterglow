//! Lyrics as a chat. Each line flies in as a bubble that swings level, and its words pop in.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_NORMAL, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Rgb, Sprite, WHITE, appears, smooth,
    stack::{LAND, LEAD, SLIDE, standing},
    stage::Tone,
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 36.0;
/// Width of the chat, and of the text in the widest bubble.
const WIDTH: f32 = 19.0;
const MAX_ROW: f32 = 14.0;
const MOST_BUBBLES: usize = 4;
/// Of every few lines, the first is from the other side.
const SENDERS: usize = 4;
const RECEIVED: Rgb = [0.15, 0.15, 0.165];
const SENT: Rgb = [0.04, 0.5, 1.0];

/// Room around the text, and between bubbles of one side and of both.
const PADDING: [f32; 2] = [0.62, 0.2];
const GAP: f32 = 0.14;
const SIDE_GAP: f32 = 0.42;
const ROUND: f32 = 0.86;
const TAIL: f32 = 0.27;
const TITLE: &str = "Today";
const TITLE_SIZE: f32 = 0.62;

/// How a new bubble arrives: from this far below, turned this much in radians, swinging this fast.
const DEPTH: f32 = 2.4;
const TURN: f32 = 0.13;
const SWING: f32 = 9.5;
const SETTLE: f32 = 7.0;
const BLUR: f32 = 0.3;
const BLUR_TIME: f32 = 0.16;
/// Words come from this far below their place.
const WORD_DEPTH: f32 = 0.4;

pub struct Bubbles {
    font: Font,
    title: Sprite,
}

impl Bubbles {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Text", "Segoe UI"];
        let font = |size: f32| ink.font(&families, DWRITE_FONT_WEIGHT_NORMAL, size);
        let size = FONT_SIZE * scale;
        Ok(Self {
            font: font(size)?,
            title: ink.sprite(TITLE, &font(TITLE_SIZE * size)?)?,
        })
    }
}

impl Look for Bubbles {
    fn font(&self) -> &Font {
        &self.font
    }

    fn layout(&self) -> Layout {
        Layout {
            max_width: 0.5,
            max_ems: MAX_ROW,
            centered: false,
            earlier: MOST_BUBBLES + 1,
            lead: LEAD,
            linger: 3.0,
            whole_words: true,
            ..Layout::default()
        }
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn draw(&self, frame: &Frame) {
        let Some(last) = frame.visits.last().map(|visit| visit.line) else {
            return;
        };
        let em = self.font.size;
        let first = last.saturating_sub(MOST_BUBBLES + 1);
        let lines: Vec<usize> = (first..=last)
            .filter(|line| frame.blocks.contains_key(line))
            .collect();
        let gap = |line: usize| {
            let turns = received(line) != received(line + 1);
            em * if turns { SIDE_GAP } else { GAP }
        };
        let heights: Vec<f32> = lines
            .iter()
            .map(|line| frame.blocks[line].height + (2.0 * PADDING[1]) * em + gap(*line))
            .collect();
        let starts: Vec<f32> = lines
            .iter()
            .map(|line| appears(frame.lines, *line, LEAD) + LEAD)
            .collect();
        let up = standing(&starts, &heights, MOST_BUBBLES, frame.time);
        // Long lines can make the chat higher than the screen. The newest bubble has to be on it.
        let most = frame.size[1] - 3.0 * em;
        let newest = lines.len() - 1;
        let needed = |newest: usize| lift(&heights[..=newest], most);
        let before = newest.checked_sub(1).map_or(needed(newest), needed);
        let glide = SLIDE.at(frame.time - (starts[newest] - LEAD));
        let lift = before + (needed(newest) - before) * glide;
        let level = frame.presence();
        for bubble in &up {
            let line = lines[bubble.word];
            let next = starts
                .get(bubble.word + 1)
                .map_or(-1.0, |start| frame.time - (start - LEAD));
            // Only the last bubble of a side has a tail.
            let tail = if received(line) == received(line + 1) {
                1.0 - smooth(next / 0.1)
            } else {
                1.0
            };
            self.draw_bubble(
                frame,
                line,
                bubble.y - gap(line) / 2.0 - lift,
                frame.time - (starts[bubble.word] - LEAD),
                tail,
                bubble.alpha * level,
            );
        }

        // The title stays above the oldest bubble, and glides on when that one leaves.
        let top = |i: usize| up[i].y - heights[up[i].word] / 2.0;
        let leaving = up.len() > MOST_BUBBLES;
        let y = if leaving {
            let glide = SLIDE.at(frame.time - (starts[up[up.len() - 1].word] - LEAD));
            top(0) + (top(1) - top(0)) * glide
        } else {
            up.first().map_or(0.0, |_| top(0))
        };
        let middle = [
            frame.size[0] / 2.0,
            frame.size[1] / 2.0 + y - lift - 0.55 * em,
        ];
        let place = |[x, y]: [f32; 2]| [middle[0] + x, middle[1] + y];
        let alpha = 0.75 * level;
        frame.stage.shadow(&self.title, alpha, place);
        frame.stage.text(&self.title, WHITE, alpha, place);
    }
}

/// How far the chat has to move up for its last bubble to be on the screen.
fn lift(heights: &[f32], most: f32) -> f32 {
    let height: f32 = heights.iter().rev().take(MOST_BUBBLES).sum();
    ((height - most) / 2.0).max(0.0)
}

fn received(line: usize) -> bool {
    line.is_multiple_of(SENDERS)
}

impl Bubbles {
    fn draw_bubble(&self, frame: &Frame, line: usize, y: f32, since: f32, tail: f32, alpha: f32) {
        let (stage, em) = (frame.stage, self.font.size);
        let block = &frame.blocks[&line];
        let half = [
            block.width / 2.0 + PADDING[0] * em,
            block.height / 2.0 + PADDING[1] * em,
        ];
        let side = if received(line) { -1.0 } else { 1.0 };
        let swing = (-SETTLE * since).exp() * (SWING * since).cos();
        let (sin, cos) = (TURN * swing).sin_cos();
        let middle = [
            frame.size[0] / 2.0 + side * (WIDTH / 2.0 * em - half[0]),
            frame.size[1] / 2.0 + y + DEPTH * em * swing,
        ];
        let place =
            |[x, y]: [f32; 2]| [middle[0] + x * cos - y * sin, middle[1] + x * sin + y * cos];
        let blur = BLUR * em * (1.0 - smooth(since / BLUR_TIME));
        let color = if received(line) { RECEIVED } else { SENT };
        let round = (ROUND * em).min(half[0]).min(half[1]);

        stage.rounded(half, round, 0.7 * em, [0.0; 3], 0.35 * alpha, |[x, y]| {
            place([x, y + 0.12 * em])
        });
        // A small square on its corner, half hidden, makes the tail.
        let tail_half = TAIL * em;
        let tail_at = [side * (half[0] - 0.62 * em), half[1] - 0.16 * em];
        let tail_place = |[x, y]: [f32; 2]| {
            let (sin, cos) = (0.35 * side).sin_cos();
            // Slanted outward, like a drop.
            let [x, y] = [x * cos - y * sin, x * sin + y * cos];
            place([tail_at[0] + x + side * 0.35 * y, tail_at[1] + y])
        };
        stage.rounded(
            [tail_half; 2],
            0.3 * tail_half,
            blur,
            color,
            alpha * tail,
            tail_place,
        );
        stage.rounded(half, round, blur, color, alpha, place);

        for word in &block.words {
            let since = frame.time - (word.start - LEAD);
            if since < 0.0 {
                continue;
            }
            let there = LAND.at(since);
            let scale = 0.55 + 0.45 * there;
            let at = [
                word.x + word.sprite.width / 2.0 - block.width / 2.0,
                word.y + word.sprite.height / 2.0 - block.height / 2.0
                    + WORD_DEPTH * em * (1.0 - there),
            ];
            let tone = Tone {
                rgb: WHITE,
                alpha: alpha * smooth(since / 0.1),
                blur: 0.5 * blur,
            };
            stage.text_part(
                &word.sprite,
                [0.0, 1.0],
                |_| tone,
                |[x, y]| place([at[0] + scale * x, at[1] + scale * y]),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_chat_that_is_too_high_moves_up() {
        assert_eq!(lift(&[100.0; 9], 500.0), 0.0, "only the last few count");
        assert_eq!(lift(&[100.0, 100.0, 300.0, 300.0], 500.0), 150.0);
    }
}
