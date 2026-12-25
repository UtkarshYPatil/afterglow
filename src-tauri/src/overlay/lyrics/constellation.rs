//! Words hang from stars. As each word is sung its star lights up, and a line reaches out
//! to arrive at the next star just in time.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{Block, Font, Frame, Ink, Layout, Look, Visit, mix, smooth, sung_color};
use crate::{
    lyrics::{Word, is_unspaced},
    overlay::ink::{Rgb, WHITE},
};

const FONT_SIZE: f32 = 30.0;
const WAITING_ALPHA: f32 = 0.3;
/// How far stars stray from a straight row, relative to the font size.
const STRAY: f32 = 0.7;
/// Height of a star above its word.
const STAR_HEIGHT: f32 = 0.42;
const STAR_RADIUS: f32 = 0.09;
/// In scripts without spaces, only every few characters get a star.
const CHARACTERS_PER_STAR: usize = 4;
/// Faint stars in the background.
const DUST: usize = 34;

pub struct Constellation {
    font: Font,
}

impl Constellation {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, FONT_SIZE * scale)?,
        })
    }
}

/// A star and the words (or syllables) that hang from it.
struct Star {
    words: std::ops::Range<usize>,
    /// How far this star strays from its row, in pixels.
    stray: f32,
    /// Where it is on screen.
    at: [f32; 2],
    row: f32,
}

impl Look for Constellation {
    fn font(&self) -> &Font {
        &self.font
    }

    fn layout(&self) -> Layout {
        Layout {
            max_width: 0.72,
            word_gap: 3.2,
            row_gap: 2.3,
            linger: 1.6,
            ..Layout::default()
        }
    }

    fn draw(&self, frame: &Frame) {
        self.draw_dust(frame);
        for visit in frame.visits {
            let Some(block) = frame.blocks.get(&visit.line) else {
                continue;
            };
            self.draw_line(frame, visit, block);
        }
    }
}

impl Constellation {
    fn draw_line(&self, frame: &Frame, visit: &Visit, block: &Block) {
        let em = self.font.size;
        let ink = frame.ink;
        let words = &frame.lines[visit.line].words;
        let accent = frame.accents[visit.line % 2];
        // The old constellation sinks away before the new one appears.
        let entering = smooth((visit.age - 0.1) / 0.25);
        let staying = smooth((visit.left - 0.08) / 0.17);
        let alpha = entering * staying * frame.level;
        // The whole sky drifts very slowly.
        let left = (frame.size[0] - block.width) / 2.0 + 0.25 * em * (0.37 * frame.time).sin();
        let top = (frame.size[1] - block.height) / 2.0
            + 0.4 * em * ((1.0 - entering) - (1.0 - staying))
            + 0.12 * em * (0.53 * frame.time).cos();
        let stars = self.stars(visit.line, words, block, [left, top]);

        for pair in stars.windows(2).filter(|pair| pair[0].row == pair[1].row) {
            let [from, to] = [&pair[0], &pair[1]];
            let (start, end) = (words[from.words.start].start, words[to.words.start].start);
            let reached = smooth((frame.time - start) / (end - start).max(0.05));
            if reached > 0.0 {
                let tip = std::array::from_fn(|i| from.at[i] + (to.at[i] - from.at[i]) * reached);
                ink.line(from.at, tip, 0.16 * em, accent, 0.16 * alpha);
                ink.line(
                    from.at,
                    tip,
                    0.045 * em,
                    mix(accent, WHITE, 0.45),
                    0.85 * alpha,
                );
            }
        }
        let poses: Vec<_> = stars
            .iter()
            .flat_map(|star| star.words.clone().map(move |i| (i, star.stray)))
            .map(|(i, stray)| (i, block.words[i].at(left, top + stray, 1.0)))
            .collect();
        let lit = |word: &Word| {
            WAITING_ALPHA + (1.0 - WAITING_ALPHA) * smooth((frame.time - word.start) / 0.12)
        };
        for (i, pose) in &poses {
            ink.draw_shadow(&block.words[*i].sprite, *pose, alpha * lit(&words[*i]));
        }
        for (i, pose) in &poses {
            let color = sung_color(&words[*i], frame.time, accent);
            ink.draw_text(
                &block.words[*i].sprite,
                *pose,
                color,
                alpha * lit(&words[*i]),
            );
        }
        for star in &stars {
            self.draw_star(
                ink,
                star.at,
                frame.time - words[star.words.start].start,
                accent,
                alpha,
            );
        }
    }

    fn stars(&self, line: usize, words: &[Word], block: &Block, origin: [f32; 2]) -> Vec<Star> {
        let em = self.font.size;
        let new_row = |i: usize| i > 0 && block.words[i].y != block.words[i - 1].y;
        let starts: Vec<usize> = (0..words.len())
            .filter(|&i| gets_star(words, i) || new_row(i))
            .collect();
        let ends = starts.iter().skip(1).copied().chain([words.len()]);
        starts
            .iter()
            .zip(ends)
            .enumerate()
            .map(|(n, (&start, end))| {
                let (first, last) = (&block.words[start], &block.words[end - 1]);
                // Alternating up and down with a random amount makes a lively zigzag.
                let side = if n % 2 == 0 { 1.0 } else { -1.0 };
                let stray = side * STRAY * em * (0.35 + 0.65 * scatter(line, n));
                // Right-to-left scripts put the last syllable on the left.
                let left = first.x.min(last.x);
                let right = (first.x + first.sprite.width).max(last.x + last.sprite.width);
                let x = origin[0] + (left + right) / 2.0;
                let y = origin[1] + first.y + stray - STAR_HEIGHT * em;
                Star {
                    words: start..end,
                    stray,
                    at: [x, y],
                    row: first.y,
                }
            })
            .collect()
    }

    /// A star flares up when its word is sung, then keeps glowing.
    fn draw_star(&self, ink: &Ink, at: [f32; 2], since: f32, accent: Rgb, alpha: f32) {
        let radius = STAR_RADIUS * self.font.size;
        if since <= 0.0 {
            ink.dot(at, 0.7 * radius, WHITE, 0.35 * alpha);
            return;
        }
        let flare = (-5.0 * since).exp();
        let size = radius * (1.0 + 1.3 * flare);
        ink.dot(at, 3.6 * size, accent, 0.12 * alpha);
        ink.dot(at, 2.1 * size, accent, 0.28 * alpha);
        ink.dot(at, size, WHITE, alpha);
        let ray = radius * (2.4 + 9.0 * flare);
        for [dx, dy] in [[ray, 0.0], [0.0, ray]] {
            let ends = [[at[0] - dx, at[1] - dy], [at[0] + dx, at[1] + dy]];
            ink.line(
                ends[0],
                ends[1],
                0.35 * radius,
                WHITE,
                (0.25 + 0.6 * flare) * alpha,
            );
        }
    }

    /// Dim, twinkling stars that stay while the constellations come and go.
    fn draw_dust(&self, frame: &Frame) {
        for n in 0..DUST {
            let across = scatter(n, 1);
            let at = [
                frame.size[0] * (0.08 + 0.84 * across),
                frame.size[1] * (0.08 + 0.84 * scatter(n, 2)),
            ];
            let twinkle = 0.5 + 0.5 * (frame.time * (0.6 + scatter(n, 3)) + 6.3 * across).sin();
            // Fades out toward the sides, so the sky has no visible edge.
            let edge = smooth((0.5 - (across - 0.5).abs()) * 4.0);
            let radius = frame.scale * (0.7 + 0.9 * scatter(n, 4));
            frame.ink.dot(
                at,
                radius,
                WHITE,
                frame.presence() * edge * (0.12 + 0.4 * twinkle),
            );
        }
    }
}

fn gets_star(words: &[Word], i: usize) -> bool {
    let Some(before) = i.checked_sub(1).map(|i| &words[i]) else {
        return true;
    };
    before.space_after
        || (before.text.ends_with(is_unspaced) && i.is_multiple_of(CHARACTERS_PER_STAR))
}

/// Random-looking but always the same for the same numbers. From 0 to 1.
fn scatter(a: usize, b: usize) -> f32 {
    let mut n = (a as u32).wrapping_mul(0x9e37_79b1) ^ (b as u32).wrapping_mul(0x85eb_ca77);
    n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
    n = (n ^ (n >> 12)).wrapping_mul(0x297a_2d39);
    ((n ^ (n >> 15)) >> 8) as f32 / (1 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, space_after: bool) -> Word {
        Word {
            text: text.into(),
            start: 0.0,
            end: 1.0,
            space_after,
        }
    }

    fn stars(words: &[Word]) -> Vec<usize> {
        (0..words.len()).filter(|&i| gets_star(words, i)).collect()
    }

    #[test]
    fn syllables_share_a_star() {
        let words = [
            word("Good", true),
            word("to", false),
            word("night", true),
            word("moon", true),
        ];
        assert_eq!(stars(&words), [0, 1, 3]);
    }

    #[test]
    fn scripts_without_spaces_get_a_star_every_few_characters() {
        let words: Vec<_> = "君の名前を呼ぶ声"
            .chars()
            .map(|c| word(&c.to_string(), false))
            .collect();
        assert_eq!(stars(&words), [0, 4]);
    }

    #[test]
    fn scatter_is_steady_and_well_spread() {
        assert_eq!(scatter(3, 7), scatter(3, 7));
        let values: Vec<f32> = (0..1000).map(|n| scatter(n, 1)).collect();
        assert!(values.iter().all(|v| (0.0..1.0).contains(v)));
        let mean = values.iter().sum::<f32>() / 1000.0;
        assert!((0.45..0.55).contains(&mean), "{mean}");
    }
}
