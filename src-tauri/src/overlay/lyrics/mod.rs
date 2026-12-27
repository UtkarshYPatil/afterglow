//! Shows the current line of lyrics in one of several animated styles.
//!
//! Styles draw purely from the song position, so seeking, pausing or adjusting the timing
//! can never leave an animation out of step.

mod block;
mod branches;
mod bubbles;
mod butter;
mod codestyle;
mod constellation;
mod fisheye;
mod glass;
mod icons;
mod letters;
mod magnet;
mod pill;
#[cfg(test)]
mod preview;
mod rows;
mod scene;
mod shapes;
mod ship;
mod silk;
mod slot;
mod stack;
mod visual;
mod wall;
mod web;

use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::Arc,
};

use image::RgbImage;
use serde::{Deserialize, Serialize};
use windows::core::Result;

use super::{
    Tools, approach,
    dots::Dots,
    gpu::Surface,
    ink::{Canvas, Font, Ink, Picture, Pose, Rgb, Sprite, WHITE},
    stage::{self, Stage},
    window,
};
use crate::{
    lyrics::{Line, Lyrics, Word},
    palette::Color,
};
pub use block::is_rtl;
use block::{Block, Placed};

/// A line appears this long before it is sung, in seconds.
const LEAD: f32 = 0.35;
/// Lines overlap for this long as one replaces the other.
const CROSSFADE: f32 = 0.25;
/// Fading the lyrics as a whole, for pausing or switching style.
const FADE_TIME: f32 = 0.12;
const INVISIBLE: f32 = 0.01;

/// The part of the screen used by styles that don't fill it.
const WIDTH_SHARE: f32 = 0.88;
const HEIGHT_SHARE: f32 = 0.42;
const BOTTOM_GAP_SHARE: f32 = 0.07;
/// Unscaled pixels that the styles filling the screen need. On smaller screens, they shrink.
const STACK_SIZE: [f32; 2] = [1100.0, 700.0];
/// Moves album colors toward white, so text stays readable.
const ACCENT_LIGHTENING: f32 = 0.18;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// Big words stack up on a wall that drifts in 3D.
    #[serde(alias = "kinetic")]
    Ship,
    /// Three words behind a lens.
    Fisheye,
    /// A stack of words with icons.
    Visual,
    /// Fisheye with icons.
    FisheyeVisual,
    /// Short phrases that rise letter by letter.
    Butter,
    /// Letters drop into one row and push the old ones out.
    SlotMachine,
    /// Words come into focus where they stand.
    Silk,
    /// Lyrics typed out as code.
    #[serde(alias = "typewriter")]
    Codestyle,
    /// Codestyle with icons.
    CodestyleVisual,
    /// One quiet line on a translucent panel.
    Glass,
    /// One line beside the album cover, at the top of the screen.
    Pill,
    /// Every word is a star, and lines join them up.
    Constellation,
    /// Words grow on twigs from a line that draws itself.
    Branches,
    /// A spider spins a thread for every word.
    Web,
    /// The whole song as a rising wall of capitals.
    Wall,
    /// A chat, one bubble for each line.
    NativeDesign,
    /// A record made of dots that fly into the words.
    Record,
    /// The same with a rose.
    MagneticRose,
}

/// How the user wants the lyrics to look.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub style: Style,
    /// 1.0 is normal.
    pub size: f32,
    /// None for the style's own.
    pub font: Option<String>,
}

/// What to show right now.
#[derive(Clone)]
pub struct Song {
    pub lyrics: Arc<Lyrics>,
    /// The album cover, square and small.
    pub cover: Option<Arc<RgbImage>>,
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
    /// Whatever is drawn here comes out on top of the ink.
    stage: &'a Stage,
    /// Whatever is drawn here comes out between the two.
    dots: &'a Dots,
    size: [f32; 2],
    /// Where the mouse is, in pixels from the top left of the monitor.
    pointer: [f32; 2],
    /// Display scaling, 1.0 for 100%.
    scale: f32,
    time: f32,
    level: f32,
    accents: [Rgb; 2],
    /// The album cover, if the style asks for it and there is one.
    cover: Option<&'a Picture>,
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
    /// Share of the area's width that a line may fill before it wraps, and the same relative to
    /// the font size.
    max_width: f32,
    max_ems: f32,
    centered: bool,
    word_gap: f32,
    row_gap: f32,
    /// How many earlier and later lines the style draws, too.
    earlier: usize,
    later: usize,
    /// How long a line shows before it is sung and stays afterwards, in seconds.
    lead: f32,
    linger: f32,
    /// How long a line overlaps with the next one, and how many lines there are at once at most.
    crossfade: f32,
    most_lines: usize,
    /// Joins the syllables of each word.
    whole_words: bool,
    /// Makes room for icons in front of their words.
    inline_icons: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            max_width: 0.8,
            max_ems: f32::INFINITY,
            centered: true,
            word_gap: 1.0,
            row_gap: 1.02,
            earlier: 0,
            later: 0,
            lead: LEAD,
            linger: 1.2,
            crossfade: CROSSFADE,
            most_lines: 2,
            whole_words: false,
            inline_icons: false,
        }
    }
}

impl Layout {
    /// For styles that place each word themselves, one after another.
    fn stacked() -> Self {
        Self {
            lead: stack::LEAD,
            linger: 1.5,
            crossfade: stack::FADE,
            whole_words: true,
            ..Self::default()
        }
    }
}

trait Look {
    fn font(&self) -> &Font;
    /// The font for icons, in styles that show them.
    fn icons(&self) -> Option<&Font> {
        None
    }
    /// A second font to prepare words in, for all of them or only the last one of each line.
    fn second_font(&self, _last: bool) -> Option<&Font> {
        None
    }
    /// How large to prepare the album cover, in styles that show it.
    fn cover_size(&self) -> Option<u32> {
        None
    }
    /// How many dots to make each word of, at most about.
    fn dots_per_word(&self) -> usize {
        0
    }
    /// How a word is written, such as in capitals.
    fn written(&self, word: &str) -> String {
        word.into()
    }
    fn layout(&self) -> Layout;
    /// Uses the whole screen, not just the strip near the bottom.
    fn fills_screen(&self) -> bool {
        false
    }
    fn draw(&self, frame: &Frame);
}

/// The lyrics on one monitor.
pub struct LyricsLayer {
    /// Covers the whole screen.
    canvas: Canvas,
    /// Position and size of the strip near the bottom.
    strip: ([f32; 2], [u32; 2]),
    /// Of the monitor, in pixels from the top left of the main one.
    position: [f32; 2],
    scale: f32,
    look: Option<(Choice, Box<dyn Look>)>,
    song: Option<Song>,
    blocks: BTreeMap<usize, Block>,
    cover: Option<(Arc<RgbImage>, Picture)>,
    visits: Vec<Visit>,
    level: f32,
    blank: bool,
}

impl LyricsLayer {
    /// `surface` covers the monitor at this position, whose display scaling is `scale`.
    pub fn new(tools: &Tools, surface: Surface, position: [f32; 2], scale: f32) -> Result<Self> {
        let [width, height] = surface.size.map(|v| v as f32);
        let strip = [(width * WIDTH_SHARE) as u32, (height * HEIGHT_SHARE) as u32];
        // Whole pixels keep text crisp.
        let left = ((width - strip[0] as f32) / 2.0).floor();
        let top = (height * (1.0 - BOTTOM_GAP_SHARE)).floor() - strip[1] as f32;
        Ok(Self {
            canvas: tools.ink.canvas(&tools.gpu, surface)?,
            strip: ([left, top], strip),
            position,
            scale,
            look: None,
            song: None,
            blocks: BTreeMap::new(),
            cover: None,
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
    pub fn update(&mut self, ink: &Ink, wanted: Option<(Choice, Song)>, step: f32) -> Result<bool> {
        let unchanged = wanted.as_ref().is_some_and(|(choice, song)| {
            self.look.as_ref().is_some_and(|(c, _)| c == choice)
                && self
                    .song
                    .as_ref()
                    .is_some_and(|s| Arc::ptr_eq(&s.lyrics, &song.lyrics))
        });
        self.level = approach(self.level, f32::from(u8::from(unchanged)), step, FADE_TIME);
        if !unchanged && (self.level < INVISIBLE || self.visits.is_empty()) {
            self.level = 0.0;
            match wanted {
                Some((choice, song)) => self.switch_to(ink, choice, song)?,
                // A song that stands still must not decide when to wake up next.
                None => self.song = None,
            }
        } else if unchanged {
            self.song = wanted.map(|(_, song)| song);
        }
        self.visits = match (&self.song, &self.look) {
            (Some(song), Some((_, look))) if self.level > 0.0 => {
                visits(&song.lyrics.lines, song.time, &look.layout())
            }
            _ => Vec::new(),
        };
        Ok(!self.visits.is_empty() || !self.blank)
    }

    fn switch_to(&mut self, ink: &Ink, choice: Choice, song: Song) -> Result<()> {
        let same_song = self
            .song
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&s.lyrics, &song.lyrics));
        // Anew for every song, as styles may remember things about its lines.
        if !same_song || self.look.as_ref().is_none_or(|(c, _)| *c != choice) {
            let [width, height] = self.canvas.surface.size.map(|v| v as f32);
            let scale = self.scale * choice.size;
            // The user's size comes last, or it would do nothing on small screens.
            let fits = (width / STACK_SIZE[0]).min(height / STACK_SIZE[1]);
            let stack_scale = self.scale.min(fits) * choice.size;
            ink.set_family(choice.font.clone());
            let look: Box<dyn Look> = match choice.style {
                Style::Ship => Box::new(ship::Ship::new(ink, stack_scale)?),
                Style::Fisheye => Box::new(fisheye::Fisheye::new(ink, stack_scale, false)?),
                Style::FisheyeVisual => Box::new(fisheye::Fisheye::new(ink, stack_scale, true)?),
                Style::Visual => Box::new(visual::Visual::new(ink, stack_scale)?),
                Style::Butter => Box::new(butter::Butter::new(ink, stack_scale)?),
                Style::SlotMachine => Box::new(slot::SlotMachine::new(ink, stack_scale)?),
                Style::Silk => Box::new(silk::Silk::new(ink, stack_scale)?),
                Style::Codestyle => Box::new(codestyle::Codestyle::new(ink, stack_scale, false)?),
                Style::CodestyleVisual => {
                    Box::new(codestyle::Codestyle::new(ink, stack_scale, true)?)
                }
                Style::Branches => Box::new(branches::Branches::new(ink, stack_scale)?),
                Style::Web => Box::new(web::Web::new(ink, stack_scale)?),
                Style::Glass => Box::new(glass::Glass::new(ink, scale)?),
                Style::Pill => Box::new(pill::Pill::new(ink, scale)?),
                Style::Constellation => {
                    Box::new(constellation::Constellation::new(ink, stack_scale)?)
                }
                Style::Wall => Box::new(wall::Wall::new(ink, stack_scale)?),
                Style::NativeDesign => Box::new(bubbles::Bubbles::new(ink, stack_scale)?),
                Style::Record => Box::new(magnet::Magnet::new(
                    ink,
                    stack_scale,
                    magnet::Shape::Record,
                )?),
                Style::MagneticRose => {
                    Box::new(magnet::Magnet::new(ink, stack_scale, magnet::Shape::Rose)?)
                }
            };
            self.look = Some((choice, look));
            self.blocks.clear();
            self.cover = None;
        }
        self.song = Some(song);
        Ok(())
    }

    /// Call only after waiting for the surface.
    pub fn draw(&mut self, tools: &Tools, colors: [Color; 2], vsyncs_per_frame: u32) -> Result<()> {
        self.paint(tools, colors)?;
        self.canvas.surface.present(vsyncs_per_frame)
    }

    fn paint(&mut self, tools: &Tools, colors: [Color; 2]) -> Result<()> {
        let Tools {
            ink, stage, dots, ..
        } = tools;
        let (origin, size) = match &self.look {
            Some((_, look)) if look.fills_screen() => ([0.0; 2], self.canvas.surface.size),
            _ => self.strip,
        };
        let size = size.map(|v| v as f32);
        self.prepare_lines(ink, size[0])?;
        self.prepare_cover(ink)?;
        let pointer = window::pointer();
        let pointer = std::array::from_fn(|i| pointer[i] - self.position[i]);
        let draw = || {
            if let (Some((_, look)), Some(song)) = (&self.look, &self.song) {
                look.draw(&Frame {
                    ink,
                    stage,
                    dots,
                    size,
                    pointer,
                    scale: self.scale,
                    time: song.time,
                    level: self.level,
                    accents: colors.map(accent),
                    cover: self.cover.as_ref().map(|(_, picture)| picture),
                    lines: &song.lyrics.lines,
                    blocks: &self.blocks,
                    visits: &self.visits,
                });
            }
        };
        ink.paint(&self.canvas, origin, draw)?;
        dots.paint(&tools.gpu, &self.canvas);
        stage.paint(&tools.gpu, &self.canvas)?;
        self.blank = self.visits.is_empty();
        Ok(())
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
                slot.insert(Block::new(ink, look.as_ref(), words, width)?);
            }
        }
        Ok(())
    }

    fn prepare_cover(&mut self, ink: &Ink) -> Result<()> {
        let size = self.look.as_ref().and_then(|(_, look)| look.cover_size());
        let cover = self.song.as_ref().and_then(|song| song.cover.as_ref());
        let Some((size, cover)) = size.zip(cover) else {
            self.cover = None;
            return Ok(());
        };
        let ready = self.cover.as_ref().map(|(ready, _)| ready);
        if !ready.is_some_and(|ready| Arc::ptr_eq(ready, cover)) {
            self.cover = Some((cover.clone(), ink.picture(cover, size)?));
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
        let lead = self.look.as_ref().map_or(LEAD, |(_, l)| l.layout().lead);
        let next = lines.partition_point(|l| l.start - lead <= song.time);
        lines.get(next).map(|l| l.start - lead - song.time)
    }
}

/// When a line comes up: `lead` seconds before it is sung, but never before the previous one
/// starts, or fast lines would pile up.
fn appears(lines: &[Line], line: usize, lead: f32) -> f32 {
    let earliest = match line.checked_sub(1) {
        Some(before) => lines[before].start,
        None => f32::NEG_INFINITY,
    };
    (lines[line].start - lead).max(earliest)
}

/// The current line and those it is replacing, oldest first.
fn visits(lines: &[Line], time: f32, layout: &Layout) -> Vec<Visit> {
    let appears = |i: usize| appears(lines, i, layout.lead);
    let current = (0..lines.len()).take_while(|&i| appears(i) <= time).count();
    (current.saturating_sub(layout.most_lines)..current)
        .filter_map(|line| {
            let replaced = if line + 1 < lines.len() {
                appears(line + 1)
            } else {
                f32::INFINITY
            };
            let gone = (lines[line].end + layout.linger).min(replaced + layout.crossfade);
            (time < gone).then(|| Visit {
                line,
                age: time - appears(line),
                left: gone - time,
            })
        })
        .collect()
}

/// Random-looking but always the same for the same numbers. From 0 to 1.
fn scatter(a: usize, b: usize) -> f32 {
    let mut n = (a as u32).wrapping_mul(0x9e37_79b1) ^ (b as u32).wrapping_mul(0x85eb_ca77);
    n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
    n = (n ^ (n >> 12)).wrapping_mul(0x297a_2d39);
    ((n ^ (n >> 15)) >> 8) as f32 / (1 << 24) as f32
}

/// How much of a word has been sung, 0 to 1.
fn progress(word: &Word, time: f32) -> f32 {
    if time >= word.end {
        1.0
    } else {
        ((time - word.start) / (word.end - word.start)).max(0.0)
    }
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
        visits(lines, time, &Layout::default())
            .iter()
            .map(|v| v.line)
            .collect()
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
                .map(|t| presence(&visits(&lines, t as f32 / 100.0, &Layout::default())))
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
    fn progress_handles_words_without_length() {
        assert_eq!(progress(&word("x", 1.0, 1.0), 0.9), 0.0);
        assert_eq!(progress(&word("x", 1.0, 1.0), 1.0), 1.0);
        assert_eq!(progress(&word("x", 1.0, 3.0), 2.0), 0.5);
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
