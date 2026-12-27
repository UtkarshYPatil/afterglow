//! A pill at the top of the screen with the album cover and one line. It grows with every word that
//! is sung, and the words move like those of Butter.

use windows::{
    Win32::Graphics::{Direct2D::Common::D2D_RECT_F, DirectWrite::DWRITE_FONT_WEIGHT_SEMI_BOLD},
    core::Result,
};

use super::{
    Block, Font, Frame, Ink, Layout, Look, Pose, Sprite, Visit, appears,
    butter::{self, Rising},
    mix, smooth, stack,
};
use crate::{
    lyrics::Line,
    overlay::{
        black,
        ink::{Rgb, WHITE},
    },
};

/// Everything else is relative to this.
const FONT_SIZE: f32 = 21.0;
const HEIGHT: f32 = 2.4;
const COVER: f32 = 1.68;
const COVER_ROUND: f32 = 0.5;
/// Between the pill and the edge of the screen, the cover and the text, the text and the end.
const TOP_GAP: f32 = 0.6;
const GAP: f32 = 0.6;
const END_GAP: f32 = 1.1;
/// Share of the screen's width that the pill may take up. Longer lines shrink.
const MAX_WIDTH: f32 = 0.9;

/// The pill starts to make room for a word this long before it is sung, in seconds.
const LEAD: f32 = 0.3;
/// An old line keeps its room until this long before the next one is sung.
const LEAVE: f32 = 0.14;
/// How long it takes to make room. Longer than most words, so that the pill is still growing for one
/// word when it starts to grow for the next, and flows.
const GLIDE: f32 = 0.45;
/// The pill stays open this long after a line.
const LINGER: f32 = 3.0;
/// Letters go out of sight this close to the end of the pill or to the cover. Less than the gaps
/// there.
const END_FADE: f32 = 0.5;

const PANEL: Rgb = [0.03, 0.03, 0.045];
const PANEL_ALPHA: f32 = 0.94;
/// How much of the album's colors shows in the pill and its edge.
const PANEL_TINT: f32 = 0.08;

pub struct Pill {
    font: Font,
    /// Whole pixels keep the cover crisp.
    cover: f32,
    /// In place of a missing cover.
    note: Sprite,
}

impl Pill {
    pub fn new(ink: &Ink, scale: f32) -> Result<Self> {
        let size = FONT_SIZE * scale;
        let families = ["Segoe UI Variable Text", "Segoe UI"];
        Ok(Self {
            font: ink.font(&families, DWRITE_FONT_WEIGHT_SEMI_BOLD, size)?,
            cover: (COVER * size).round(),
            note: ink.icon("music-notes", &ink.icon_font(size)?)?,
        })
    }

    fn draw_cover(&self, frame: &Frame, [x, y]: [f32; 2], alpha: f32) {
        let area = D2D_RECT_F {
            left: x,
            top: y,
            right: x + self.cover,
            bottom: y + self.cover,
        };
        let radius = COVER_ROUND * self.font.size;
        if let Some(cover) = frame.cover {
            frame.ink.draw_picture(cover, area, radius, alpha);
            return;
        }
        frame
            .ink
            .fill_box(area, radius, frame.accents[0], 0.35 * alpha);
        let note = Pose {
            x: x + (self.cover - self.note.width) / 2.0,
            y: y + (self.cover - self.note.height) / 2.0,
            scale: 1.0,
        };
        frame
            .ink
            .draw_part(&self.note, note, WHITE, alpha, 0.0, 1.0);
    }

    /// Draws what has been sung of a line.
    fn draw_line(&self, frame: &Frame, line: usize, room: &Room) {
        let (em, block) = (self.font.size, &frame.blocks[&line]);
        let scale = shrink(block.width, room.most);
        // The last words are always at the end that moves away from the others.
        let rtl = is_rtl(block);
        let left = if rtl {
            room.left + room.text - (scale * block.width).round()
        } else {
            room.left
        };
        let left_for = leaving(frame.lines, line).0 + butter::DISSOLVE - frame.time;
        for (i, word) in block.words.iter().enumerate() {
            let since = frame.time - (word.start - stack::LEAD);
            if since < 0.0 {
                continue;
            }
            // Whole pixels from where the line starts, which keeps words crisp once they rest.
            let half = word.sprite.bitmap_size().map(|size| size / 2.0);
            let x = (word.x + word.sprite.width / 2.0 - half[0]).round() + half[0];
            let at = [left + scale * x, (room.middle - half[1]).round() + half[1]];
            let edge = |share: f32| at[0] + scale * (share - 0.5) * word.sprite.width;
            let inside = |share: f32| {
                let reach = if rtl {
                    edge(0.0) - room.cover
                } else {
                    room.end - edge(share)
                };
                smooth(reach / (END_FADE * em))
            };
            let staying = butter::staying(left_for, word.x / em);
            let rising = Rising {
                word,
                since,
                staying,
                alpha: frame.level * staying,
                passed: if block.key == Some(i) {
                    butter::passed(word, block.words.get(i + 1), since)
                } else {
                    0.0
                },
                boxed: butter::is_boxed(line),
                inside: &inside,
            };
            rising.draw(frame.stage, em, false, |[x, y]| {
                [at[0] + scale * x, at[1] + scale * y]
            });
        }
    }
}

/// Where words may be inside the pill, in pixels.
struct Room {
    /// Right end of the cover, and of the pill.
    cover: f32,
    end: f32,
    /// Where the text starts, how wide it is now, and how wide it may get.
    left: f32,
    text: f32,
    most: f32,
    middle: f32,
}

impl Look for Pill {
    fn font(&self) -> &Font {
        &self.font
    }

    fn cover_size(&self) -> Option<u32> {
        Some(self.cover as u32)
    }

    fn layout(&self) -> Layout {
        layout()
    }

    fn fills_screen(&self) -> bool {
        true
    }

    fn draw(&self, frame: &Frame) {
        let (ink, em) = (frame.ink, self.font.size);
        let height = (HEIGHT * em).round();
        let edge = ((height - self.cover) / 2.0).round();
        let gaps = edge + self.cover + ((GAP + END_GAP) * em).round();
        let most = MAX_WIDTH * frame.size[0] - gaps;
        let words = |line: usize| {
            let block = &frame.blocks[&line];
            let (scale, rtl) = (shrink(block.width, most), is_rtl(block));
            let words = block.words.iter().map(move |word| {
                let so_far = if rtl {
                    block.width - word.x
                } else {
                    word.x + word.sprite.width
                };
                // With the gaps, it comes out even. So the pill rests on whole pixels, which keeps
                // the cover and the text crisp.
                let width = ((gaps + scale * so_far) / 2.0).ceil() * 2.0 - gaps;
                (word.start, width)
            });
            words.collect()
        };
        let [open, text] = opening(frame.lines, frame.visits, words, frame.time);
        // Shows up around the cover first, then opens.
        let alpha = frame.level * (4.0 * open).min(1.0);
        let closed = edge + self.cover + edge;
        let width = closed + (gaps - closed) * open + text;

        let mut top = (TOP_GAP * em).round();
        if black::is_on() {
            top += (black::CLOCK_BOTTOM * frame.size[1]).round();
        }
        let left = (frame.size[0] - width) / 2.0;
        let pill = D2D_RECT_F {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        let tint = mix(frame.accents[0], frame.accents[1], 0.5);
        let round = height / 2.0;
        ink.fill_box(
            pill,
            round,
            mix(PANEL, tint, PANEL_TINT),
            PANEL_ALPHA * alpha,
        );
        ink.outline_box(pill, round, mix(WHITE, tint, 0.6), 0.3 * alpha, frame.scale);
        self.draw_cover(frame, [left + edge, top + edge], alpha);

        let cover = left + edge + self.cover;
        let room = Room {
            cover,
            end: pill.right,
            left: cover + (GAP * em).round(),
            text,
            most,
            middle: top + round,
        };
        for visit in frame.visits {
            self.draw_line(frame, visit.line, &room);
        }
    }
}

fn layout() -> Layout {
    Layout {
        // Always a single row.
        max_width: f32::INFINITY,
        lead: LEAD,
        // Until the pill has moved on. Dropping a line earlier would make its width jump.
        linger: LINGER + LEAD,
        crossfade: LEAD - LEAVE + GLIDE,
        most_lines: 8,
        whole_words: true,
        ..Layout::default()
    }
}

/// When the words of a line start to leave, and whether the pill closes, as in a long pause.
fn leaving(lines: &[Line], line: usize) -> (f32, bool) {
    let closing = lines[line].end + LINGER - GLIDE;
    if line + 1 < lines.len() && appears(lines, line + 1, LEAD) <= closing {
        (appears(lines, line + 1, LEAVE), false)
    } else {
        (closing, true)
    }
}

/// How far the pill is open, from 0 to 1, and how wide its text is. `words` says when each word of a
/// line is sung, and how wide the line is up to there.
///
/// Every word makes the pill glide on to a new width, and these glides add up. As they all take
/// equally long and start one after another, the pill never jumps or overshoots.
fn opening(
    lines: &[Line],
    visits: &[Visit],
    words: impl Fn(usize) -> Vec<(f32, f32)>,
    time: f32,
) -> [f32; 2] {
    let mut now = [0.0; 2];
    let (mut last_start, mut last) = (f32::NEG_INFINITY, [0.0; 2]);
    let mut glide = |start: f32, goal: [f32; 2]| {
        last_start = start.max(last_start);
        let share = smooth((time - last_start) / GLIDE);
        now = std::array::from_fn(|i| now[i] + (goal[i] - last[i]) * share);
        last = goal;
    };
    let mut widest = 0.0;
    for line in visits.iter().map(|visit| visit.line) {
        let next = if line + 1 < lines.len() {
            appears(lines, line + 1, LEAD)
        } else {
            f32::INFINITY
        };
        let (leaves, closes) = leaving(lines, line);
        for (i, (start, width)) in words(line).into_iter().enumerate() {
            // Where voices overlap, the last words of a line never show.
            if i > 0 && start - stack::LEAD >= leaves {
                break;
            }
            let start = match i {
                // Closes in a little later than it makes room, as old words may still be sung.
                0 if width < widest => appears(lines, line, LEAVE),
                0 => appears(lines, line, LEAD),
                _ => (start - LEAD).min(next),
            };
            glide(start, [1.0, width]);
            widest = width;
        }
        if closes {
            glide(leaves, [0.0; 2]);
            widest = 0.0;
        }
    }
    now
}

/// Whether a line is written from right to left.
fn is_rtl(block: &Block) -> bool {
    let words = &block.words;
    words.first().map(|word| word.x) > words.last().map(|word| word.x)
}

/// How much smaller a line has to be to fit.
fn shrink(width: f32, room: f32) -> f32 {
    (room / width).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        lyrics::Word,
        overlay::lyrics::{scatter, visits},
    };

    /// A line whose words are sung at these times, and are each 100 wide.
    fn line(starts: &[f32], end: f32) -> Line {
        let words = starts.iter().map(|start| Word {
            text: "x".into(),
            start: *start,
            end,
            space_after: true,
        });
        Line {
            start: starts[0],
            end,
            words: words.collect(),
        }
    }

    fn opening_at(lines: &[Line], time: f32) -> [f32; 2] {
        let words = |line: usize| {
            let words = lines[line].words.iter().zip(1..);
            words.map(|(w, i)| (w.start, 100.0 * i as f32)).collect()
        };
        opening(lines, &visits(lines, time, &layout()), words, time)
    }

    #[test]
    fn is_exactly_as_wide_as_the_words_so_far() {
        let lines = [
            line(&[5.0, 6.0, 7.0], 8.0),
            line(&[8.0, 9.0], 10.0),
            line(&[30.0], 31.0),
        ];
        for (time, expected) in [
            (4.6, [0.0, 0.0]),
            (5.5, [1.0, 100.0]),
            (6.5, [1.0, 200.0]),
            (7.5, [1.0, 300.0]),
            (8.5, [1.0, 100.0]),
            (9.5, [1.0, 200.0]),
            (12.5, [1.0, 200.0]),
            (13.1, [0.0, 0.0]),
            (30.5, [1.0, 100.0]),
        ] {
            assert_eq!(opening_at(&lines, time), expected, "at {time}");
        }
    }

    #[test]
    fn has_room_for_words_in_time_and_for_old_ones_until_the_end() {
        let lines = [line(&[5.0, 5.3, 5.6], 8.0), line(&[8.0, 8.5], 10.0)];
        // Words land about 0.1 seconds after they are sung.
        for (time, needed) in [(5.1, 90.0), (5.4, 190.0), (5.7, 290.0), (7.9, 290.0)] {
            let [_, text] = opening_at(&lines, time);
            assert!(text > needed, "{text} at {time}");
        }
    }

    #[test]
    fn flows_without_jumps_or_overshooting_whatever_the_lines_are_like() {
        // Long pauses, touching lines, lines faster than any rap, and voices that overlap.
        for seed in 0..200 {
            let mut start = 1.0;
            let lines: Vec<Line> = (0..12)
                .map(|n| {
                    let dice = |k: usize| scatter(seed, 10 * n + k);
                    start += 0.05 + 4.0 * dice(0).powi(3) + if dice(1) < 0.1 { 5.0 } else { 0.0 };
                    let pace = 0.05 + 0.5 * dice(2);
                    let words = 1 + (6.0 * dice(3)) as usize;
                    let starts: Vec<f32> = (0..words).map(|i| start + i as f32 * pace).collect();
                    line(&starts, start + words as f32 * pace)
                })
                .collect();
            let mut last = opening_at(&lines, 0.0);
            for frame in 1..12_000 {
                let now = opening_at(&lines, frame as f32 / 200.0);
                assert!(
                    (now[0] - last[0]).abs() < 0.02,
                    "song {seed}, frame {frame}"
                );
                assert!(
                    (now[1] - last[1]).abs() < 12.0,
                    "song {seed}, frame {frame}"
                );
                assert!(
                    (-0.01..=600.01).contains(&now[1]),
                    "song {seed}, frame {frame}"
                );
                last = now;
            }
        }
    }

    #[test]
    fn makes_no_room_for_words_that_another_voice_cuts_off() {
        let lines = [
            line(&[5.0, 5.3, 5.6, 9.0, 9.3, 9.6], 10.0),
            line(&[7.0], 8.0),
        ];
        for hundredths in 500..1000 {
            let [_, text] = opening_at(&lines, hundredths as f32 / 100.0);
            assert!(text <= 300.0, "{text} at {hundredths}");
        }
    }

    #[test]
    fn long_lines_shrink_to_fit_and_others_stay_as_they_are() {
        assert_eq!(shrink(500.0, 1000.0), 1.0);
        assert_eq!(shrink(4000.0, 1000.0), 0.25);
        assert_eq!(shrink(0.0, 1000.0), 1.0, "a line without letters");
    }
}
