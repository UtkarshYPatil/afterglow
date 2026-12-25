//! Lyrics typed as code. Each finished phrase turns into a call, a chain or a comment and moves
//! up out of focus. With or without icons.

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Placed, Rgb, Sprite, WHITE,
    block::is_rtl,
    letters::{self, Letter},
    rows::{Row, rows},
    scatter, smooth,
    stack::{self, LAND, LEAD, SHADOW, Spring},
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 56.0;
const MAX_ROW: f32 = 8.6;
const ICON_SIZE: f32 = 1.25;

const KEYWORD: Rgb = [1.0, 0.27, 0.23];
const COMMENT: Rgb = [0.66, 0.69, 0.74];
const ORANGE: Rgb = [1.0, 0.66, 0.3];
const CURSOR: Rgb = [1.0, 0.16, 0.13];
/// Share of phrases that become comments, and calls. The others become chains.
const COMMENTS: f32 = 0.28;
const CALLS: f32 = 0.4;

/// New letters are this much larger for a moment.
const LARGER: f32 = 0.5;
const SHRINK_TIME: f32 = 0.14;

/// The cursor stays solid for this long after typing, then blinks.
const SOLID_TIME: f32 = 0.7;
const BLINK_TIME: f32 = 1.1;

/// Older rows are this far apart, and look like this one by one.
const ROW: f32 = 1.3;
const OLDER_ALPHA: [f32; 4] = [1.0, 0.68, 0.34, 0.0];
const OLDER_BLUR: [f32; 4] = [0.0, 0.03, 0.085, 0.12];
const OLDER_SCALE: f32 = 0.17;
const SCROLL: Spring = Spring {
    pace: 42.0,
    damping: 0.9,
};
/// With a new line of the song, everything sweeps in from below.
const SWEEP: f32 = 1.7;
const SWEEP_TIME: f32 = 0.18;
const SWEEP_BLUR: f32 = 0.12;
/// The whole page rocks gently, in radians.
const TILT: f32 = 0.04;

pub struct Codestyle {
    font: Font,
    icons: Option<Font>,
    marks: Marks,
}

/// What turns words into code.
struct Marks {
    dot: Sprite,
    open: Sprite,
    close: Sprite,
    end: Sprite,
    comment: Sprite,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// one.two.three;
    Chain,
    /// one.two(three)
    Call,
    /// "// one two three"
    Comment,
    /// Left as it is: marks need spaces to stand in, and are read from left to right.
    Plain,
}

impl Codestyle {
    pub fn new(ink: &Ink, scale: f32, icons: bool) -> Result<Self> {
        let families = ["Cascadia Mono", "Consolas"];
        let size = FONT_SIZE * scale;
        // Marks take the place of spaces, which only works if all letters are as wide.
        let font = ink.exact_font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, size)?;
        let mark = |text: &str| ink.sprite(text, &font);
        Ok(Self {
            marks: Marks {
                dot: mark(".")?,
                open: mark("(")?,
                close: mark(")")?,
                end: mark(";")?,
                comment: mark("//")?,
            },
            icons: icons.then(|| ink.icon_font(ICON_SIZE * size)).transpose()?,
            font,
        })
    }
}

impl Look for Codestyle {
    fn font(&self) -> &Font {
        &self.font
    }

    fn icons(&self) -> Option<&Font> {
        self.icons.as_ref()
    }

    fn layout(&self) -> Layout {
        let stacked = Layout::stacked();
        Layout {
            max_ems: MAX_ROW,
            // Old rows stay to be seen above the new ones, even if lines come fast.
            crossfade: stacked.linger,
            most_lines: OLDER_ALPHA.len(),
            ..stacked
        }
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn written(&self, word: &str) -> String {
        let trimmed = word.trim_matches(|c: char| !c.is_alphanumeric());
        // Some lines are nothing but "...".
        if trimmed.is_empty() { word } else { trimmed }.to_lowercase()
    }

    fn draw(&self, frame: &Frame) {
        let rows = rows(frame);
        let Some(newest) = rows.last() else {
            return;
        };
        let sweep = rows
            .iter()
            .rfind(|row| row.line == newest.line && row.first == 0)
            .map_or(1.0, |row| row.since(frame.time) / SWEEP_TIME);
        let oldest = rows.len().saturating_sub(OLDER_ALPHA.len());
        for (i, row) in rows.iter().enumerate().skip(oldest) {
            // How many rows have come since. Grows smoothly, from below 0 while the row comes up.
            let come: f32 = rows[i..]
                .iter()
                .map(|newer| SCROLL.at(newer.since(frame.time)))
                .sum();
            let age = come - 1.0;
            let page = Page {
                age,
                sweep: 1.0 - smooth(sweep),
                newest: i + 1 == rows.len(),
                alpha: row.level * between(&OLDER_ALPHA, age) * smooth(2.5 * sweep),
            };
            self.draw_row(frame, row, &page);
        }
    }
}

/// How a row looks on the page.
struct Page {
    age: f32,
    /// From 1 to 0 as everything sweeps in.
    sweep: f32,
    newest: bool,
    alpha: f32,
}

impl Codestyle {
    fn draw_row(&self, frame: &Frame, row: &Row, page: &Page) {
        let em = self.font.size;
        let scale = 1.0 - OLDER_SCALE * page.age.max(0.0);
        let y = em * (0.8 - ROW * page.age + SWEEP * page.sweep);
        let blur = em * (between(&OLDER_BLUR, page.age) + SWEEP_BLUR * page.sweep);
        let (sin, cos) = (TILT * (0.45 * frame.time).sin()).sin_cos();
        // From pixels around the middle of the row to pixels on the screen.
        let place = |[px, py]: [f32; 2]| {
            let (px, py) = (scale * px, y + scale * py);
            [
                frame.size[0] / 2.0 + px * cos - py * sin,
                frame.size[1] / 2.0 + px * sin + py * cos,
            ]
        };

        let kind = kind(row);
        let words = row.words;
        let last = words.len() - 1;
        let latest_icon = words
            .iter()
            .rposition(|w| w.icon.is_some() && typed(w, 0, frame.time) >= 0.0);
        for shadow in [true, false] {
            let strength = page.alpha * if shadow { SHADOW } else { 1.0 };
            let letter = |since: f32| Letter {
                y: 0.0,
                scale: 1.0 + LARGER * (1.0 - smooth(since / SHRINK_TIME)),
                alpha: if since >= 0.0 { strength } else { 0.0 },
                blur,
            };
            let draw = |sprite: &Sprite, x: f32, color: Rgb, since: &dyn Fn(usize) -> f32| {
                let middle = x - row.middle + sprite.width / 2.0;
                let color: Option<&dyn Fn(f32) -> Rgb> =
                    if shadow { None } else { Some(&|_| color) };
                let place = |[px, py]: [f32; 2]| place([middle + px, py]);
                letters::draw(frame.stage, sprite, |i, _| letter(since(i)), color, place);
            };
            for (i, word) in words.iter().enumerate() {
                let color = match kind {
                    Kind::Comment => COMMENT,
                    _ if word.text == "i" => KEYWORD,
                    _ if latest_icon == Some(i) => ORANGE,
                    Kind::Call if i == last => WHITE,
                    _ => stack::tint(frame.accents[0]),
                };
                draw(&word.sprite, word.x, color, &|n| typed(word, n, frame.time));
                // A mark takes the place of the space, once the next word is there.
                let done = finished(&words[(i + 1).min(last)], frame.time);
                let mark = match kind {
                    Kind::Comment | Kind::Plain => None,
                    Kind::Call if i == last => Some(&self.marks.close),
                    Kind::Call if i + 1 == last => Some(&self.marks.open),
                    _ if i == last => Some(&self.marks.end),
                    _ => Some(&self.marks.dot),
                };
                if let Some(mark) = mark {
                    let color = stack::tint(frame.accents[0]);
                    draw(mark, word.x + word.sprite.width, color, &|_| done);
                }
            }
            if kind == Kind::Comment {
                let x = words[0].x - self.marks.comment.width - self.font.space;
                let done = finished(&words[0], frame.time);
                draw(&self.marks.comment, x, COMMENT, &|_| done);
            }
        }
        if page.newest {
            self.draw_cursor(frame, row, kind, page.alpha, place);
        }
        if let Some(icon) = latest_icon.and_then(|i| Some((words[i].icon.as_ref()?, &words[i]))) {
            let (icon, word) = icon;
            let grown = 0.4 + 0.6 * LAND.at(typed(word, 0, frame.time));
            let indent = match kind {
                Kind::Comment => self.marks.comment.width + self.font.space,
                _ => 0.0,
            };
            let left = words.iter().map(|w| w.x).fold(f32::INFINITY, f32::min);
            let x = left - row.middle - indent - 0.6 * em - icon.width / 2.0;
            let alpha = page.alpha * (1.0 - page.age).clamp(0.0, 1.0);
            let place =
                |[px, py]: [f32; 2]| place([x + grown * px, grown * py + stack::BOX_LOWER * em]);
            frame.stage.shadow(icon, SHADOW * alpha, place);
            frame.stage.text(icon, ORANGE, alpha, place);
        }
    }

    /// The cursor follows the last letter that was typed.
    fn draw_cursor(
        &self,
        frame: &Frame,
        row: &Row,
        kind: Kind,
        alpha: f32,
        place: impl Fn([f32; 2]) -> [f32; 2],
    ) {
        let (space, em) = (self.font.space, self.font.size);
        let last = &row.words[row.words.len() - 1];
        let mut x = row.words[0].x;
        for word in row.words {
            for (i, end) in word.sprite.letters.iter().enumerate() {
                if typed(word, i, frame.time) < 0.0 {
                    continue;
                }
                x = if word.text.contains(is_rtl) {
                    word.x - 1.2 * space
                } else {
                    word.x + end * word.sprite.width
                };
            }
        }
        let done = finished(last, frame.time);
        if done >= 0.0 && matches!(kind, Kind::Chain | Kind::Call) {
            x += space;
        }
        let blink = (done - SOLID_TIME).max(0.0) / BLINK_TIME * std::f32::consts::TAU;
        let half = [0.42 * space, 0.56 * em];
        let middle = [x - row.middle + 0.6 * space, 0.04 * em];
        let alpha = alpha * (0.55 + 0.45 * blink.cos());
        frame.stage.fill(half, 0.0, CURSOR, alpha, |[px, py]| {
            place([middle[0] + px, middle[1] + py])
        });
    }
}

fn kind(row: &Row) -> Kind {
    let chance = scatter(row.line, 7 * row.first + 3);
    let touches = |pair: &[Placed]| pair[1].x <= pair[0].x + pair[0].sprite.width + 1.0;
    if row.words.windows(2).any(touches) || row.words[0].text.contains(is_rtl) {
        Kind::Plain
    } else if row.words.len() < 2 {
        Kind::Chain
    } else if chance < COMMENTS {
        Kind::Comment
    } else if chance < COMMENTS + CALLS {
        Kind::Call
    } else {
        Kind::Chain
    }
}

/// Seconds since a letter was typed; negative before.
fn typed(word: &Placed, letter: usize, time: f32) -> f32 {
    time - (word.start - LEAD) - letter as f32 * word.letter_time()
}

/// Seconds since the whole word was typed.
fn finished(word: &Placed, time: f32) -> f32 {
    typed(word, word.sprite.letters.len(), time)
}

/// The value at a point between the entries of a list, counting from 0.
fn between(values: &[f32], at: f32) -> f32 {
    let at = at.clamp(0.0, (values.len() - 1) as f32);
    let low = at as usize;
    let high = (low + 1).min(values.len() - 1);
    values[low] + (values[high] - values[low]) * at.fract()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_values_between_entries() {
        let values = [1.0, 0.5, 0.0];
        assert_eq!(between(&values, 0.0), 1.0);
        assert_eq!(between(&values, 1.5), 0.25);
        assert_eq!(between(&values, 9.0), 0.0);
        assert_eq!(between(&values, -1.0), 1.0);
    }
}
