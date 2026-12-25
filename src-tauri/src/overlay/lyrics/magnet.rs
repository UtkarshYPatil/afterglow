//! A shape made of thousands of dots, a record or a rose. They fly into every word as it is sung,
//! and burst out again when the next words come.

use std::cell::RefCell;

use windows::{Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD, core::Result};

use super::{
    Font, Frame, Ink, Layout, Look, Placed, WHITE, appears,
    block::ICON_GAP,
    mix, scatter, shapes, smooth,
    stack::{self, SHADOW},
    stage::Tone,
};
use crate::overlay::{
    dots::{Cloud, Dot, LONG_AGO, NEVER, View},
    window,
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 56.0;
const MAX_ROW: f32 = 6.8;
const ROWS: usize = 3;
const ICON_SIZE: f32 = 1.15;
const DOT_SIZE: f32 = 0.023;
const DOTS_PER_WORD: usize = 300;
/// Dots make way for the mouse this close to it.
const POINTER_REACH: f32 = 1.3;

/// Dots set off this long before their word is sung, for one letter after another.
const LEAD: f32 = super::LEAD;
const LETTER_DELAY: f32 = 0.02;
/// The word itself appears this long after its dots set off, while they land.
const WORD_DELAY: f32 = 0.25;
const WORD_FADE: f32 = 0.12;
/// Words break up from their upper left to their lower right within this time.
const BREAK_TIME: f32 = 0.18;
const BREAK_FADE: f32 = 0.06;
const SUNG_ALPHA: f32 = 0.88;

/// How fast the record turns, in radians per second, and how far the rose sways, in radians.
const SPIN: f32 = 1.3;
const SWAY: f32 = 0.035;
/// Length of a streak. Must match `MOMENT` in dots.hlsl.
const MOMENT: f32 = 0.016;

#[derive(Clone, Copy, PartialEq)]
pub enum Shape {
    Record,
    Rose,
}

pub struct Magnet {
    font: Font,
    icons: Font,
    shape: Shape,
    spots: Vec<shapes::Spot>,
    /// The dots for the words on screen, with the line and the first row that they are for.
    cloud: RefCell<Option<([usize; 2], Cloud)>>,
}

/// Up to three rows of words that are shown together.
struct Page<'a> {
    words: &'a [Placed],
    /// The middle of its rows, from where its words are placed.
    middle: [f32; 2],
    /// When it comes up.
    start: f32,
}

impl Page<'_> {
    /// The middle of a word, from the middle of the page.
    fn place(&self, word: &Placed) -> [f32; 2] {
        [
            word.x + word.sprite.width / 2.0 - self.middle[0],
            word.y - self.middle[1],
        ]
    }

    /// When dots set off for a part of a word, given as a share of its width.
    fn goes(&self, word: &Placed, share: f32) -> f32 {
        let letters = word.sprite.letters.len() as f32;
        (word.start - LEAD + share * letters * LETTER_DELAY).max(self.start)
    }
}

impl Magnet {
    pub fn new(ink: &Ink, scale: f32, shape: Shape) -> Result<Self> {
        let families = ["Segoe UI Variable Display", "Segoe UI"];
        let size = FONT_SIZE * scale;
        let spots = match shape {
            Shape::Record => shapes::record(),
            Shape::Rose => shapes::rose(),
        };
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, size)?,
            icons: ink.icon_font(ICON_SIZE * size)?,
            shape,
            // In pixels from now on.
            spots: spots
                .into_iter()
                .map(|spot| shapes::Spot {
                    at: spot.at.map(|v| v * size),
                    ..spot
                })
                .collect(),
            cloud: RefCell::default(),
        })
    }
}

impl Look for Magnet {
    fn font(&self) -> &Font {
        &self.font
    }

    fn icons(&self) -> Option<&Font> {
        Some(&self.icons)
    }

    fn dots_per_word(&self) -> usize {
        DOTS_PER_WORD
    }

    fn layout(&self) -> Layout {
        Layout {
            max_width: 0.5,
            max_ems: MAX_ROW,
            row_gap: 0.86,
            earlier: 1,
            linger: 2.5,
            whole_words: true,
            inline_icons: true,
            ..Layout::default()
        }
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn draw(&self, frame: &Frame) {
        let Some(line) = frame.visits.last().map(|visit| visit.line) else {
            return;
        };
        let pages = self.pages(frame, line);
        let come_up = pages.iter().rposition(|page| page.start <= frame.time);
        let now = come_up.unwrap_or(0);
        let Some(page) = pages.get(now) else {
            return;
        };
        let old_pages;
        let old = match now.checked_sub(1) {
            Some(before) => Some(&pages[before]),
            // The last page of the line before, if it was still there when this line came up.
            None => {
                old_pages = match line.checked_sub(1) {
                    Some(before) if self.stays_until(frame, before, page.start) => {
                        self.pages(frame, before)
                    }
                    _ => Vec::new(),
                };
                // Not one that this line cut off before it came up.
                old_pages.iter().rfind(|old| old.start <= page.start)
            }
        };
        self.draw_dots(frame, line, page, old);
        if let Some(old) = old {
            self.draw_words(frame, old, Some(page.start));
        }
        self.draw_words(frame, page, None);
    }
}

impl Magnet {
    fn pages<'a>(&self, frame: &Frame<'a>, line: usize) -> Vec<Page<'a>> {
        let Some(block) = frame.blocks.get(&line) else {
            return Vec::new();
        };
        let pages = block
            .words
            .chunk_by(|a, b| a.row / ROWS == b.row / ROWS)
            .enumerate()
            .map(|(i, words)| Page {
                words,
                middle: [
                    block.width / 2.0,
                    (words[0].y + words[words.len() - 1].y) / 2.0,
                ],
                start: if i == 0 {
                    appears(frame.lines, line, LEAD)
                } else {
                    words[0].start - LEAD
                },
            });
        pages.collect()
    }

    /// Whether a line has not even begun to fade by this time.
    fn stays_until(&self, frame: &Frame, line: usize, time: f32) -> bool {
        frame.lines[line].end + self.layout().linger >= time + super::CROSSFADE
    }

    /// The middle of the words, from the middle of the shape.
    fn words_at(&self) -> [f32; 2] {
        match self.shape {
            Shape::Record => [0.0; 2],
            Shape::Rose => shapes::BLOOM.map(|v| v * self.font.size),
        }
    }

    fn turn(&self, time: f32) -> f32 {
        match self.shape {
            Shape::Record => SPIN * time,
            Shape::Rose => SWAY * (0.9 * time).sin(),
        }
    }

    fn pivot(&self) -> [f32; 2] {
        match self.shape {
            Shape::Record => [0.0; 2],
            Shape::Rose => shapes::ROOT.map(|v| v * self.font.size),
        }
    }

    fn draw_dots(&self, frame: &Frame, line: usize, page: &Page, old: Option<&Page>) {
        let key = [line, page.words[0].row];
        let mut cached = self.cloud.borrow_mut();
        if cached.as_ref().is_none_or(|(k, _)| *k != key) {
            // Fails only if the graphics card is gone, which showing the picture reports.
            let Ok(cloud) = frame.dots.cloud(&self.dots(page, old)) else {
                return;
            };
            *cached = Some((key, cloud));
        }
        let Some((_, cloud)) = cached.as_ref() else {
            return;
        };
        let em = self.font.size;
        frame.dots.show(
            cloud,
            View {
                screen: frame.size,
                middle: frame.size.map(|v| v / 2.0),
                pivot: self.pivot(),
                pointer: window::pointer(),
                color: mix(WHITE, stack::tint(frame.accents[0]), 0.5),
                level: frame.presence(),
                time: frame.time,
                turn: self.turn(frame.time),
                turn_before: self.turn(frame.time - MOMENT),
                size: DOT_SIZE * em,
                shine: f32::from(u8::from(self.shape == Shape::Record)),
                reach: POINTER_REACH * em,
                unused: [0.0; 2],
            },
        );
    }

    /// Decides which dots go where. Depends on nothing but the words, so that seeking works.
    fn dots(&self, page: &Page, old: Option<&Page>) -> Vec<Dot> {
        let mut dots: Vec<Dot> = self
            .spots
            .iter()
            .enumerate()
            .map(|(i, spot)| Dot {
                home: spot.at,
                old: spot.at,
                next: spot.at,
                comes: LONG_AGO,
                leaves: LONG_AGO,
                goes: NEVER,
                light: spot.light,
                chance: scatter(i, 5),
            })
            .collect();
        for flight in old.map(|old| self.flights(old)).unwrap_or_default() {
            let dot = &mut dots[flight.dot];
            dot.old = flight.to;
            dot.comes = flight.goes;
            dot.leaves = page.start + self.break_delay(flight.to);
        }
        for flight in self.flights(page) {
            let dot = &mut dots[flight.dot];
            dot.next = flight.to;
            dot.goes = flight.goes;
        }
        dots
    }

    /// The dots that make up the words of a page: for each word, most of those that are near.
    /// Taking all of them would leave holes in the shape.
    fn flights(&self, page: &Page) -> Vec<Flight> {
        let offset = self.words_at();
        let mut free: Vec<usize> = (0..self.spots.len()).collect();
        let mut flights = Vec::new();
        for word in page.words {
            let middle = page.place(word);
            let middle = [middle[0] + offset[0], middle[1] + offset[1]];
            let wanted = word.dots.len().min(free.len());
            if wanted == 0 {
                continue;
            }
            let turn = self.turn(page.goes(word, 0.5)).sin_cos();
            let mut near: Vec<(f32, [f32; 2], usize)> = free
                .iter()
                .map(|&dot| {
                    let at = turned(self.spots[dot].at, self.pivot(), turn);
                    let away = (at[0] - middle[0]).hypot(at[1] - middle[1]);
                    (away * (0.4 + scatter(dot, 6)), at, dot)
                })
                .collect();
            near.select_nth_unstable_by(wanted - 1, |a, b| a.0.total_cmp(&b.0));
            free = near.split_off(wanted).into_iter().map(|n| n.2).collect();
            // From left to right on both sides, so that paths rarely cross.
            near.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
            let near = near.into_iter().map(|n| n.2);
            flights.extend(near.zip(&word.dots).map(|(dot, [x, y])| Flight {
                dot,
                to: [middle[0] + x, middle[1] + y],
                goes: page.goes(word, x / word.sprite.width + 0.5),
            }));
        }
        flights
    }

    /// How long after a new page comes up the old one breaks up here.
    fn break_delay(&self, at: [f32; 2]) -> f32 {
        let (offset, em) = (self.words_at(), self.font.size);
        let across = ((at[0] - offset[0]) / (MAX_ROW * em) + 0.5).clamp(0.0, 1.0);
        let down = ((at[1] - offset[1]) / (ROWS as f32 * em) + 0.5).clamp(0.0, 1.0);
        BREAK_TIME * (0.5 * across + 0.5 * down)
    }

    /// Draws the words themselves, which take over from the dots. `broken` is when they are
    /// replaced.
    fn draw_words(&self, frame: &Frame, page: &Page, broken: Option<f32>) {
        let (em, level) = (self.font.size, frame.presence());
        let offset = self.words_at();
        let sung = stack::tint(frame.accents[0]);
        for shadow in [true, false] {
            for (i, word) in page.words.iter().enumerate() {
                let middle = page.place(word);
                let middle = [middle[0] + offset[0], middle[1] + offset[1]];
                let old = page
                    .words
                    .get(i + 1)
                    .map_or(0.0, |next| smooth((frame.time - next.start) / 0.35));
                let tone = |share: f32| {
                    let there = (frame.time - page.goes(word, share) - WORD_DELAY) / WORD_FADE;
                    let x = middle[0] + (share - 0.5) * word.sprite.width;
                    let gone = broken.map_or(0.0, |start| {
                        let start = start + self.break_delay([x, middle[1]]);
                        smooth((frame.time - start) / BREAK_FADE)
                    });
                    let alpha = level * smooth(there) * (1.0 - gone);
                    Tone::new(
                        mix(WHITE, sung, old),
                        alpha * (1.0 + (SUNG_ALPHA - 1.0) * old),
                    )
                };
                let place = |[x, y]: [f32; 2]| {
                    [
                        frame.size[0] / 2.0 + middle[0] + x,
                        frame.size[1] / 2.0 + middle[1] + y,
                    ]
                };
                let icon = word.icon.as_ref().map(|icon| {
                    let away = (word.sprite.width + icon.width) / 2.0 + ICON_GAP * em;
                    (icon, move |[x, y]: [f32; 2]| {
                        place([x - away, y + stack::BOX_LOWER * em])
                    })
                });
                let whole = [0.0, 1.0];
                if shadow {
                    let alpha = |share: f32| SHADOW * tone(share).alpha;
                    frame.stage.shadow_part(&word.sprite, whole, alpha, place);
                    if let Some((icon, place)) = icon {
                        frame.stage.shadow(icon, alpha(0.0), place);
                    }
                } else {
                    frame.stage.text_part(&word.sprite, whole, tone, place);
                    if let Some((icon, place)) = icon {
                        frame.stage.text_part(icon, whole, |_| tone(0.0), place);
                    }
                }
            }
        }
    }
}

struct Flight {
    dot: usize,
    to: [f32; 2],
    goes: f32,
}

fn turned([x, y]: [f32; 2], pivot: [f32; 2], (sin, cos): (f32, f32)) -> [f32; 2] {
    let (x, y) = (x - pivot[0], y - pivot[1]);
    [pivot[0] + x * cos - y * sin, pivot[1] + x * sin + y * cos]
}
