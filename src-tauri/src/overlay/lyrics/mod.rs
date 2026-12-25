//! Shows the current line of lyrics in one of several animated styles.
//!
//! Styles draw purely from the song position, so seeking, pausing or adjusting the timing
//! can never leave an animation out of step.

mod constellation;
mod glass;
mod kinetic;
mod typewriter;
mod wall;

use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use windows::core::Result;

use super::{
    approach,
    gpu::{Gpu, Layers, Surface},
    ink::{Canvas, Font, Ink, Pose, Rgb, Sheet, Sprite, WHITE},
};
use crate::{
    lyrics::{Line, Lyrics, Word, is_unspaced},
    palette::Color,
};

/// A line appears this long before it is sung, in seconds.
const LEAD: f32 = 0.35;
/// Lines overlap for this long as one replaces the other.
const CROSSFADE: f32 = 0.25;
/// Fading the lyrics as a whole, for pausing or switching style.
const FADE_TIME: f32 = 0.12;
const INVISIBLE: f32 = 0.01;

/// The part of the screen used for lyrics.
const WIDTH_SHARE: f32 = 0.88;
const HEIGHT_SHARE: f32 = 0.42;
const BOTTOM_GAP_SHARE: f32 = 0.07;
/// Moves album colors toward white, so text stays readable.
const ACCENT_LIGHTENING: f32 = 0.18;

/// How small words are before they are sung.
const WAITING_SCALE: f32 = 0.96;
/// How long a sung word takes to turn from the album's color to white.
const COOL_TIME: f32 = 0.5;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// Words pop and light up as they are sung.
    Kinetic,
    /// Lyrics typed out as code.
    Typewriter,
    /// One quiet line on a translucent panel.
    Glass,
    /// Words hang from stars, joined up as they are sung.
    Constellation,
    /// The whole song on a tilted wall that rises line by line.
    Wall,
}

/// What to show right now.
#[derive(Clone)]
pub struct Song {
    pub lyrics: Arc<Lyrics>,
    /// Seconds into the song, with any delay already applied.
    pub time: f32,
}

/// A line that is on screen.
struct Visit {
    line: usize,
    /// Seconds since it appeared, and until it is gone.
    age: f32,
    left: f32,
}

impl Visit {
    fn entering(&self) -> f32 {
        ease_out(self.age / CROSSFADE)
    }

    /// 1 while the line stays, falling to 0 as it goes.
    fn staying(&self) -> f32 {
        smooth(self.left / CROSSFADE)
    }
}

/// Everything a style needs to draw one frame.
struct Frame<'a> {
    ink: &'a Ink,
    size: [f32; 2],
    /// Display scaling, 1.0 for 100%.
    scale: f32,
    time: f32,
    level: f32,
    accents: [Rgb; 2],
    lines: &'a [Line],
    /// Prepared words of every line a style may draw.
    blocks: &'a BTreeMap<usize, Block>,
    visits: &'a [Visit],
}

impl Frame<'_> {
    /// Opacity of whatever stays put while one line replaces another.
    fn presence(&self) -> f32 {
        self.level * presence(self.visits)
    }
}

/// Stays at 1 through a normal line change, and follows the lines out and in around a pause.
fn presence(visits: &[Visit]) -> f32 {
    // As one line leaves, the other arrives at least as fast, so together they stay above 1.
    visits
        .iter()
        .map(|v| v.entering() * v.staying())
        .sum::<f32>()
        .min(1.0)
}

/// How a style wants its lines arranged. Lengths are relative.
struct Layout {
    /// Share of the area's width that a line may fill before it wraps.
    max_width: f32,
    centered: bool,
    word_gap: f32,
    row_gap: f32,
    /// How many earlier and later lines the style draws, too.
    earlier: usize,
    later: usize,
    /// How long a line stays after it is sung, in seconds.
    linger: f32,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            max_width: 0.8,
            centered: true,
            word_gap: 1.0,
            row_gap: 1.02,
            earlier: 0,
            later: 0,
            linger: 1.2,
        }
    }
}

trait Look {
    fn font(&self) -> &Font;
    fn layout(&self) -> Layout;
    /// Shows the drawing turned around its vertical axis by this many degrees.
    fn tilt(&self, _time: f32) -> Option<f32> {
        None
    }
    fn draw(&self, frame: &Frame);
}

/// The lyrics on one monitor.
pub struct LyricsLayer {
    canvas: Canvas,
    scale: f32,
    look: Option<(Style, Box<dyn Look>)>,
    /// Kept while a tilted style is in use.
    sheet: Option<Sheet>,
    song: Option<Song>,
    blocks: BTreeMap<usize, Block>,
    visits: Vec<Visit>,
    level: f32,
    blank: bool,
}

impl LyricsLayer {
    pub fn new(
        gpu: &Gpu,
        ink: &Ink,
        layers: &Layers,
        screen: [u32; 2],
        scale: f32,
    ) -> Result<Self> {
        let [width, height] = screen.map(|v| v as f32);
        let size = [(width * WIDTH_SHARE) as u32, (height * HEIGHT_SHARE) as u32];
        let bottom_gap = (height * BOTTOM_GAP_SHARE) as u32;
        let offset = [(screen[0] - size[0]) / 2, screen[1] - size[1] - bottom_gap];
        Ok(Self {
            canvas: ink.canvas(layers.add(gpu, offset, size)?)?,
            scale,
            look: None,
            sheet: None,
            song: None,
            blocks: BTreeMap::new(),
            visits: Vec::new(),
            level: 0.0,
            blank: true,
        })
    }

    pub fn surface(&self) -> &Surface {
        &self.canvas.surface
    }

    /// Moves to the given moment, fading out first if the song or style changed.
    /// Returns whether there is something new to draw.
    pub fn update(&mut self, ink: &Ink, wanted: Option<(Style, Song)>, step: f32) -> Result<bool> {
        let unchanged = wanted.as_ref().is_some_and(|(style, song)| {
            self.look.as_ref().is_some_and(|(s, _)| s == style)
                && self
                    .song
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(&s.lyrics, &song.lyrics))
        });
        self.level = approach(self.level, f32::from(u8::from(unchanged)), step, FADE_TIME);
        if !unchanged && (self.level < INVISIBLE || self.visits.is_empty()) {
            self.level = 0.0;
            match wanted {
                Some((style, song)) => self.switch_to(ink, style, song)?,
                // A song that stands still must not decide when to wake up next.
                None => self.song = None,
            }
        } else if unchanged {
            self.song = wanted.map(|(_, song)| song);
        }
        self.visits = match (&self.song, &self.look) {
            (Some(song), Some((_, look))) if self.level > 0.0 => {
                visits(&song.lyrics.lines, song.time, look.layout().linger)
            }
            _ => Vec::new(),
        };
        Ok(!self.visits.is_empty() || !self.blank)
    }

    fn switch_to(&mut self, ink: &Ink, style: Style, song: Song) -> Result<()> {
        if self.look.as_ref().is_none_or(|(s, _)| *s != style) {
            let look: Box<dyn Look> = match style {
                Style::Kinetic => Box::new(kinetic::Kinetic::new(ink, self.scale)?),
                Style::Typewriter => Box::new(typewriter::Typewriter::new(ink, self.scale)?),
                Style::Glass => Box::new(glass::Glass::new(ink, self.scale)?),
                Style::Constellation => {
                    Box::new(constellation::Constellation::new(ink, self.scale)?)
                }
                Style::Wall => Box::new(wall::Wall::new(ink, self.scale)?),
            };
            self.sheet = None;
            self.look = Some((style, look));
            self.blocks.clear();
        }
        if self
            .song
            .as_ref()
            .is_none_or(|s| !Arc::ptr_eq(&s.lyrics, &song.lyrics))
        {
            self.blocks.clear();
        }
        self.song = Some(song);
        Ok(())
    }

    /// Call only after waiting for the surface.
    pub fn draw(&mut self, ink: &Ink, colors: [Color; 2], vsyncs_per_frame: u32) -> Result<()> {
        let size = self.canvas.surface.size.map(|v| v as f32);
        self.prepare_lines(ink, size[0])?;
        let tilt = match (&self.look, &self.song) {
            (Some((_, look)), Some(song)) => look.tilt(song.time),
            _ => None,
        };
        if tilt.is_some() && self.sheet.is_none() {
            self.sheet = Some(ink.sheet(self.canvas.surface.size)?);
        }
        let draw = || {
            if let (Some((_, look)), Some(song)) = (&self.look, &self.song) {
                look.draw(&Frame {
                    ink,
                    size,
                    scale: self.scale,
                    time: song.time,
                    level: self.level,
                    accents: colors.map(accent),
                    lines: &song.lyrics.lines,
                    blocks: &self.blocks,
                    visits: &self.visits,
                });
            }
        };
        match (tilt, &self.sheet) {
            (Some(degrees), Some(sheet)) => ink.paint_tilted(&self.canvas, sheet, degrees, draw)?,
            _ => ink.paint(&self.canvas, draw)?,
        }
        self.blank = self.visits.is_empty();
        self.canvas.surface.present(vsyncs_per_frame)
    }

    /// Prepares the lines on screen, plus the next one so it doesn't cause a hitch later.
    fn prepare_lines(&mut self, ink: &Ink, width: f32) -> Result<()> {
        let (Some((_, look)), Some(song)) = (&self.look, &self.song) else {
            return Ok(());
        };
        let (Some(first), Some(last)) = (self.visits.first(), self.visits.last()) else {
            return Ok(());
        };
        let layout = look.layout();
        let end = (last.line + 2 + layout.later).min(song.lyrics.lines.len());
        let needed = first.line.saturating_sub(layout.earlier)..end;
        self.blocks.retain(|line, _| needed.contains(line));
        for i in needed {
            if let Entry::Vacant(slot) = self.blocks.entry(i) {
                let words = &song.lyrics.lines[i].words;
                slot.insert(Block::new(ink, look.font(), &layout, words, width)?);
            }
        }
        Ok(())
    }

    /// Seconds until the next line appears, if the song keeps playing.
    pub fn time_to_next_line(&self) -> Option<f32> {
        let song = self.song.as_ref()?;
        if self.level == 0.0 {
            // Just switched to this song: start fading in right away.
            return Some(0.0);
        }
        let lines = &song.lyrics.lines;
        let next = lines.partition_point(|l| l.start - LEAD <= song.time);
        lines.get(next).map(|l| l.start - LEAD - song.time)
    }
}

/// The current line and the one it is replacing, oldest first.
fn visits(lines: &[Line], time: f32, linger: f32) -> Vec<Visit> {
    // Never before the previous line starts, or fast lines would pile up.
    let appears = |i: usize| {
        let earliest = if i == 0 {
            f32::NEG_INFINITY
        } else {
            lines[i - 1].start
        };
        (lines[i].start - LEAD).max(earliest)
    };
    let current = (0..lines.len()).take_while(|&i| appears(i) <= time).count();
    (current.saturating_sub(2)..current)
        .filter_map(|line| {
            let replaced = if line + 1 < lines.len() {
                appears(line + 1)
            } else {
                f32::INFINITY
            };
            let gone = (lines[line].end + linger).min(replaced + CROSSFADE);
            (time < gone).then(|| Visit {
                line,
                age: time - appears(line),
                left: gone - time,
            })
        })
        .collect()
}

/// A line's words, drawn and arranged in rows.
struct Block {
    /// One for each word of the line.
    words: Vec<Placed>,
    width: f32,
    height: f32,
}

struct Placed {
    sprite: Sprite,
    x: f32,
    y: f32,
}

impl Placed {
    fn at(&self, x: f32, y: f32, scale: f32) -> Pose {
        Pose {
            x: self.x + x,
            y: self.y + y,
            scale,
        }
    }
}

impl Block {
    fn new(ink: &Ink, font: &Font, layout: &Layout, words: &[Word], width: f32) -> Result<Self> {
        let sprites = words
            .iter()
            .map(|w| ink.sprite(&w.text, font))
            .collect::<Result<Vec<_>>>()?;
        let widths: Vec<f32> = sprites.iter().map(|s| s.width).collect();
        let (positions, width, rows) = arrange(
            words,
            &widths,
            font.space * layout.word_gap,
            width * layout.max_width,
            layout.centered,
        );
        let row_height = sprites.iter().map(|s| s.height).fold(0.0, f32::max) * layout.row_gap;
        let words = sprites
            .into_iter()
            .zip(positions)
            // Whole pixels keep text crisp while it rests.
            .map(|(sprite, (x, row))| Placed {
                sprite,
                x: x.round(),
                y: (row as f32 * row_height).round(),
            })
            .collect();
        Ok(Self {
            words,
            width,
            height: rows as f32 * row_height,
        })
    }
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
fn is_rtl(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}

/// How much of a word has been sung, 0 to 1.
fn progress(word: &Word, time: f32) -> f32 {
    if time >= word.end {
        1.0
    } else {
        ((time - word.start) / (word.end - word.start)).max(0.0)
    }
}

/// Size and upward hop of a word, `since` seconds after it is sung: a springy overshoot.
fn pop(since: f32) -> (f32, f32) {
    if since <= 0.0 {
        return (WAITING_SCALE, 0.0);
    }
    let spring = 1.0 - (-13.0 * since).exp() * (17.0 * since).cos();
    let hop = (-9.0 * since).exp() * (17.0 * since).sin().max(0.0);
    (
        WAITING_SCALE + (1.0 - WAITING_SCALE) * spring + 0.1 * hop,
        0.14 * hop,
    )
}

/// Lights up in the album's color while a word is sung, then cools to white.
fn sung_color(word: &Word, time: f32, accent: Rgb) -> Rgb {
    let warm = smooth((time - word.start) / 0.06) * (1.0 - smooth((time - word.end) / COOL_TIME));
    mix(WHITE, accent, warm)
}

/// Album colors arrive as linear light; the screen wants them gamma-encoded.
fn accent(color: Color) -> Rgb {
    mix(
        color.map(|v| v.powf(1.0 / 2.2)),
        [1.0; 3],
        ACCENT_LIGHTENING,
    )
}

fn mix(from: Rgb, to: Rgb, share: f32) -> Rgb {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * share)
}

/// Starts fast and settles gently. Limited to 0..1.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Starts and settles gently. Limited to 0..1.
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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

    fn line(start: f32, end: f32) -> Line {
        Line {
            start,
            end,
            words: vec![word("x", start, end)],
        }
    }

    fn shown(lines: &[Line], time: f32) -> Vec<usize> {
        visits(lines, time, 1.2).iter().map(|v| v.line).collect()
    }

    #[test]
    fn shows_lines_a_little_early_and_clears_them_in_long_pauses() {
        let lines = [line(10.0, 12.0), line(30.0, 32.0)];
        assert!(shown(&lines, 9.0).is_empty());
        assert_eq!(shown(&lines, 9.8), [0]);
        assert_eq!(shown(&lines, 13.0), [0]);
        assert!(shown(&lines, 14.0).is_empty());
        assert_eq!(shown(&lines, 29.7), [1]);
        assert!(shown(&lines, 40.0).is_empty());
    }

    #[test]
    fn overlaps_neighbors_briefly_and_never_shows_more_than_two() {
        let lines = [
            line(10.0, 12.0),
            line(12.0, 12.2),
            line(12.2, 12.4),
            line(12.4, 14.0),
        ];
        assert_eq!(shown(&lines, 11.7), [0, 1]);
        assert_eq!(shown(&lines, 11.95), [1]);
        for tenth in 90..160 {
            assert!(shown(&lines, tenth as f32 / 10.0).len() <= 2);
        }
    }

    #[test]
    fn whatever_stays_put_never_flashes_between_lines() {
        // From lines that touch, to pauses just shorter and longer than a line lingers.
        for pause in 0..30 {
            let next = 12.0 + pause as f32 / 10.0;
            let lines = [line(10.0, 12.0), line(next, next + 2.0)];
            let levels: Vec<f32> = (900..1500)
                .map(|t| presence(&visits(&lines, t as f32 / 100.0, 1.2)))
                .collect();
            let jump = levels
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max);
            assert!(
                jump < 0.15,
                "jumps by {jump} with a pause of {pause} tenths"
            );
            if pause < 10 {
                let during = &levels[150..300];
                assert!(
                    during.iter().all(|level| *level > 0.999),
                    "dips as lines change"
                );
            }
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
    fn words_overshoot_then_settle_at_full_size() {
        assert_eq!(pop(-1.0), (WAITING_SCALE, 0.0));
        let peak = (0..60)
            .map(|ms10| pop(ms10 as f32 / 100.0).0)
            .fold(0.0, f32::max);
        assert!((1.03..1.12).contains(&peak), "{peak}");
        let (scale, hop) = pop(1.5);
        assert!((scale - 1.0).abs() < 0.001 && hop < 0.001);
    }

    #[test]
    fn progress_handles_words_without_length() {
        assert_eq!(progress(&word("x", 1.0, 1.0), 0.9), 0.0);
        assert_eq!(progress(&word("x", 1.0, 1.0), 1.0), 1.0);
        assert_eq!(progress(&word("x", 1.0, 3.0), 2.0), 0.5);
    }
}
