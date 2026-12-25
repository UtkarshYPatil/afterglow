//! The words of a line: which belong together, which one stands out, and where they go.

use windows::core::Result;

use super::{Ink, Look, Pose, Sprite, icons::icon_for};
use crate::lyrics::{Word, is_unspaced};

/// Between an icon and the word it belongs to, relative to the font size.
pub const ICON_GAP: f32 = 0.12;
/// Lines have a handful of icons. A hostile lyrics file could ask for far more.
const MAX_ICONS: usize = 12;
/// Longest time from one letter to the next, and how much of a word's time its letters may take.
const LETTER_TIME: f32 = 0.045;
const TYPING_SHARE: f32 = 0.85;
/// Words with no more letters than this are little ones such as "in" and "the".
const SHORT_WORD: usize = 3;
/// Lines with fewer words have no key word.
const KEY_WORD_LINE: usize = 4;
/// Longest pieces to make from syllables, and from scripts written without spaces.
const MAX_JOINED: usize = 40;
const MAX_JOINED_UNSPACED: usize = 4;

/// A line's words, drawn and arranged in rows.
pub struct Block {
    /// One for each word of the line, or fewer if the style joins syllables.
    pub words: Vec<Placed>,
    /// The word that stands out, if any.
    pub key: Option<usize>,
    pub width: f32,
    pub height: f32,
}

pub struct Placed {
    pub sprite: Sprite,
    pub x: f32,
    pub y: f32,
    pub row: usize,
    /// Beside the word, if the style has icons and there is one for it.
    pub icon: Option<Sprite>,
    /// The same word in the style's second font, if it has one.
    pub second: Option<Sprite>,
    /// Places in the word's letters, from its middle and from left to right, if the style makes
    /// words of dots.
    pub dots: Vec<[f32; 2]>,
    /// As the style writes it.
    pub text: String,
    /// When it is sung.
    pub start: f32,
    pub end: f32,
    /// Whether it is a little word such as "in".
    pub short: bool,
}

impl Placed {
    /// Seconds from one letter to the next, for styles that show them one by one.
    pub fn letter_time(&self) -> f32 {
        let letters = self.sprite.letters.len() as f32;
        ((self.end - self.start) * TYPING_SHARE / letters).clamp(0.0, LETTER_TIME)
    }

    /// How far the word reaches on both sides, with its icon.
    pub fn edges(&self) -> [f32; 2] {
        let icon = self.icon.as_ref().map_or(0.0, |icon| icon.width);
        [self.x - icon, self.x + self.sprite.width]
    }

    pub fn at(&self, x: f32, y: f32, scale: f32) -> Pose {
        Pose {
            x: self.x + x,
            y: self.y + y,
            scale,
        }
    }
}

impl Block {
    pub fn new(ink: &Ink, look: &dyn Look, words: &[Word], width: f32) -> Result<Self> {
        let (font, layout) = (look.font(), look.layout());
        let joined;
        let words = if layout.whole_words {
            joined = join_syllables(words);
            &joined
        } else {
            words
        };
        let key = key_word(words);
        let texts: Vec<String> = words.iter().map(|w| look.written(&w.text)).collect();
        let sprites = texts
            .iter()
            .map(|text| ink.sprite(text, font))
            .collect::<Result<Vec<_>>>()?;
        let seconds = texts
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let font = look.second_font(i + 1 == texts.len());
                font.map(|font| ink.sprite(text, font)).transpose()
            })
            .collect::<Result<Vec<_>>>()?;
        let dots = sprites
            .iter()
            .map(|sprite| match look.dots_per_word() {
                0 => Ok(Vec::new()),
                most => ink.dots(sprite, most),
            })
            .collect::<Result<Vec<_>>>()?;
        let mut icons_left = MAX_ICONS;
        let icons = words
            .iter()
            .map(|w| {
                let Some((font, name)) = look.icons().zip(icon_for(&w.text)) else {
                    return Ok(None);
                };
                if icons_left == 0 {
                    return Ok(None);
                }
                icons_left -= 1;
                ink.icon(name, font).map(Some)
            })
            .collect::<Result<Vec<_>>>()?;
        // Room that icons take up in front of their words.
        let indents: Vec<f32> = icons
            .iter()
            .map(|icon| match icon {
                Some(icon) if layout.inline_icons => icon.width + ICON_GAP * font.size,
                _ => 0.0,
            })
            .collect();
        let widths: Vec<f32> = sprites
            .iter()
            .zip(&indents)
            .map(|(sprite, indent)| indent + sprite.width)
            .collect();
        let (positions, width, rows) = arrange(
            words,
            &widths,
            font.space * layout.word_gap,
            (width * layout.max_width).min(layout.max_ems * font.size),
            layout.centered,
        );
        let row_height = sprites.iter().map(|s| s.height).fold(0.0, f32::max) * layout.row_gap;
        let words = sprites
            .into_iter()
            .zip(icons.into_iter().zip(seconds).zip(dots))
            .zip(positions.into_iter().zip(indents))
            .zip(words.iter().zip(texts))
            // Whole pixels keep text crisp while it rests.
            .map(
                |(((sprite, ((icon, second), dots)), ((x, row), indent)), (word, text))| Placed {
                    sprite,
                    x: (x + indent).round(),
                    y: (row as f32 * row_height).round(),
                    row,
                    icon,
                    second,
                    dots,
                    text,
                    start: word.start,
                    end: word.end,
                    short: is_short(&word.text),
                },
            )
            .collect();
        Ok(Self {
            words,
            key,
            width,
            height: rows as f32 * row_height,
        })
    }
}

/// Puts words back together that are timed by syllable. Scripts written without spaces become
/// short groups.
fn join_syllables(words: &[Word]) -> Vec<Word> {
    let mut joined: Vec<Word> = Vec::with_capacity(words.len());
    for word in words {
        match joined.last_mut() {
            Some(last) if !last.space_after && fits_together(&last.text, &word.text) => {
                last.text.push_str(&word.text);
                last.end = word.end;
                last.space_after = word.space_after;
            }
            _ => joined.push(Word {
                text: word.text.clone(),
                ..*word
            }),
        }
    }
    joined
}

fn fits_together(first: &str, second: &str) -> bool {
    let most = if first.ends_with(is_unspaced) {
        MAX_JOINED_UNSPACED
    } else {
        MAX_JOINED
    };
    first.chars().chain(second.chars()).count() <= most
}

fn is_short(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphanumeric()).count() <= SHORT_WORD
        && !text.contains(is_unspaced)
}

/// The word inside a line that is sung longest, unless it is a little one.
fn key_word(words: &[Word]) -> Option<usize> {
    if words.len() < KEY_WORD_LINE {
        return None;
    }
    (1..words.len() - 1)
        .filter(|i| !is_short(&words[*i].text))
        .max_by(|a, b| {
            let length = |i: usize| words[i].end - words[i].start;
            // The earlier one if both are as long.
            length(*a).total_cmp(&length(*b)).then(b.cmp(a))
        })
}

/// Places words in rows. Returns each word's x and row, the total width, and the row count.
fn arrange(
    words: &[Word],
    widths: &[f32],
    space: f32,
    max_width: f32,
    centered: bool,
) -> (Vec<(f32, usize)>, f32, usize) {
    let mut rows: Vec<(Vec<f32>, f32)> = vec![(Vec::new(), 0.0)];
    let mut gap = 0.0;
    for (i, width) in widths.iter().enumerate() {
        // Syllables of one word stay together.
        let may_break =
            i > 0 && (words[i - 1].space_after || words[i - 1].text.ends_with(is_unspaced));
        let last = rows.len() - 1;
        let fits = rows[last].1 + gap + width <= max_width;
        if may_break && !fits {
            rows.push((vec![0.0], *width));
        } else {
            let (positions, row_width) = &mut rows[last];
            positions.push(*row_width + gap);
            *row_width += gap + width;
        }
        gap = if words[i].space_after { space } else { 0.0 };
    }
    let total = rows.iter().map(|r| r.1).fold(0.0, f32::max);
    let right_to_left = words
        .iter()
        .flat_map(|w| w.text.chars())
        .find(|c| c.is_alphabetic())
        .is_some_and(is_rtl);
    let mut widths = widths.iter();
    let mut placed = Vec::with_capacity(words.len());
    for (row, (positions, row_width)) in rows.iter().enumerate() {
        let indent = match (centered, right_to_left) {
            (true, _) => (total - row_width) / 2.0,
            (false, true) => total - row_width,
            (false, false) => 0.0,
        };
        for (x, width) in positions.iter().zip(widths.by_ref()) {
            let x = if right_to_left {
                row_width - x - width
            } else {
                *x
            };
            placed.push((indent + x, row));
        }
    }
    (placed, total, rows.len())
}

/// Hebrew, Arabic and related scripts.
pub fn is_rtl(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start: f32, end: f32) -> Word {
        Word {
            text: text.into(),
            start,
            end,
            space_after: true,
        }
    }

    #[test]
    fn wraps_and_centers_rows_but_keeps_syllables_together() {
        let mut words = vec![
            word("aa", 0.0, 1.0),
            word("bb", 1.0, 2.0),
            word("cc", 2.0, 3.0),
        ];
        let widths = [40.0, 40.0, 30.0];
        let (placed, width, rows) = arrange(&words, &widths, 10.0, 95.0, true);
        assert_eq!(
            (placed, width, rows),
            (vec![(0.0, 0), (50.0, 0), (30.0, 1)], 90.0, 2)
        );
        words[1].space_after = false;
        let (placed, ..) = arrange(&words, &widths, 10.0, 95.0, false);
        assert_eq!(placed[2], (90.0, 0), "syllables overflow rather than split");
    }

    #[test]
    fn lays_out_right_to_left_scripts_from_the_right() {
        let words = [word("שלום", 0.0, 1.0), word("עולם", 1.0, 2.0)];
        let (placed, ..) = arrange(&words, &[40.0, 30.0], 10.0, 500.0, true);
        assert_eq!(placed, [(40.0, 0), (0.0, 0)]);
    }

    #[test]
    fn joins_syllables_into_whole_words() {
        let syllable = |text: &str, start: f32, space_after| Word {
            space_after,
            ..word(text, start, start + 1.0)
        };
        let joined = |words: &[Word]| -> Vec<(String, f32, f32)> {
            join_syllables(words)
                .into_iter()
                .map(|w| (w.text, w.start, w.end))
                .collect()
        };
        assert_eq!(
            joined(&[
                syllable("coun", 1.0, false),
                syllable("ting", 2.0, true),
                syllable("on", 3.0, true),
            ]),
            [("counting".into(), 1.0, 3.0), ("on".into(), 3.0, 4.0)]
        );
        let kana: Vec<Word> = (0..6).map(|i| syllable("あ", i as f32, false)).collect();
        assert_eq!(
            joined(&kana),
            [("ああああ".into(), 0.0, 4.0), ("ああ".into(), 4.0, 6.0)]
        );
    }

    #[test]
    fn key_word_is_the_longest_sung_one_inside_the_line() {
        let line = [
            word("Streetlights", 0.0, 5.0),
            word("hum", 5.0, 9.0),
            word("when", 9.0, 9.5),
            word("walking", 9.5, 10.5),
            word("home", 10.5, 15.0),
        ];
        assert_eq!(key_word(&line), Some(3));
        assert_eq!(key_word(&line[..3]), None);
    }
}
