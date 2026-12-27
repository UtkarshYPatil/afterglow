//! The overlay: decides when the glow shows and animates it on its own thread.

pub mod black;
mod dots;
mod glow;
mod gpu;
mod ink;
mod lyrics;
mod stage;
mod window;

use std::{
    collections::VecDeque,
    f32::consts::TAU,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use image::RgbImage;
use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        System::Threading::INFINITE,
        UI::WindowsAndMessaging::{MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT},
    },
    core::Result,
};

use crate::{
    audio::Listener,
    event::Event,
    lyrics::{Lyrics, SongClock},
    media,
    palette::{self, Color},
};
use dots::Dots;
use glow::{Glow, Look, Shader};
use gpu::{Gpu, Layers};
use ink::Ink;
pub use ink::font_families;
pub use lyrics::{Choice, Style};
use lyrics::{LyricsLayer, Song};
use stage::Stage;
use window::{Blocked, Monitor, Window};

const RETRY_DELAY: Duration = Duration::from_secs(2);
/// After this long without anything to show, everything on the graphics card is let go. It can
/// then sleep, which matters on laptops. Starting again takes a fraction of a second.
const RELEASE_DELAY: Duration = Duration::from_secs(20);
/// How often to look for full-screen apps and come back above the taskbar.
const CHECK_INTERVAL: Duration = Duration::from_millis(500);
/// Windows announces a new front window before it has finished moving up, so look twice.
const FRONT_RECHECK: Duration = Duration::from_millis(60);
/// Longest animation step, so waking from sleep doesn't jump.
const MAX_STEP: f32 = 0.1;
const GLOW_FPS: u32 = 60;
/// Moving text needs more frames than a soft glow. High enough to use every refresh up to 165 Hz:
/// laptops with variable refresh tick unevenly, and skipping ticks there doubles the longest gaps.
const LYRICS_FPS: u32 = 120;

/// Seconds to cover about two thirds of a fade.
const FADE_TIME: f32 = 0.25;
const COLOR_TIME: f32 = 0.6;
const INVISIBLE: f32 = 0.004;

/// A beat rises almost at once and dies away softly, in seconds.
const BEAT_RISE_TIME: f32 = 0.015;
const BEAT_FALL_TIME: f32 = 0.22;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Pulses with the beat of the music.
    Sync,
    /// Colors flow smoothly around the screen.
    Flow,
    /// The same, very slowly.
    Idle,
    Off,
}

#[derive(Clone, Copy)]
struct Motion {
    /// Radians per second around the screen edge.
    speed: f32,
    /// Share of the glow's maximum reach.
    extent: f32,
    brightness: f32,
}

/// What a full-strength beat adds to the resting motion.
const BEAT: Motion = Motion {
    speed: 1.0,
    extent: 0.5,
    brightness: 0.25,
};

impl Mode {
    /// How the glow moves between beats.
    fn at_rest(self) -> Motion {
        match self {
            // Leaves room to grow on each beat.
            Self::Sync => Motion {
                speed: 0.3,
                extent: 0.5,
                brightness: 0.75,
            },
            Self::Flow => Motion {
                speed: 0.45,
                extent: 0.73,
                brightness: 1.0,
            },
            Self::Idle | Self::Off => Motion {
                speed: 0.06,
                extent: 0.73,
                brightness: 1.0,
            },
        }
    }
}

impl Motion {
    fn approach(self, target: Self, step: f32) -> Self {
        Self {
            speed: approach(self.speed, target.speed, step, COLOR_TIME),
            extent: approach(self.extent, target.extent, step, COLOR_TIME),
            brightness: approach(self.brightness, target.brightness, step, COLOR_TIME),
        }
    }
}

/// What the user chose.
#[derive(Clone)]
pub struct Config {
    pub mode: Mode,
    /// From 0 to 1.5, where 1.0 is normal.
    pub strength: f32,
    pub thickness: f32,
    /// None for those of the album cover.
    pub glow_colors: Option<[Color; 2]>,
    /// None hides the lyrics.
    pub lyrics: Option<Choice>,
    pub lyrics_color: Option<Color>,
    pub delays: Delays,
    /// Names of monitors. If none of them is connected, the glow is on all monitors and the
    /// lyrics are on the main one.
    pub glow_on: Vec<String>,
    pub lyrics_on: Vec<String>,
    pub hide_in_full_screen: bool,
}

impl Config {
    /// Whether the windows for this can stay as they are for another configuration.
    fn fits(&self, other: &Self) -> bool {
        self.thickness == other.thickness
            && self.glow_on == other.glow_on
            && self.lyrics_on == other.lyrics_on
    }
}

#[derive(Clone)]
struct Wanted {
    playing: bool,
    /// Of the album.
    colors: [Color; 2],
    cover: Option<Arc<RgbImage>>,
    lyrics: Option<Arc<Lyrics>>,
    clock: Option<SongClock>,
    config: Config,
}

/// How much later to show things than the player says, in seconds.
#[derive(Clone, Copy, Default)]
pub struct Delays {
    pub lyrics: f32,
    /// Beats can only be held back, so a negative delay counts as none.
    pub beats: f32,
}

/// Controls the overlay from any thread.
#[derive(Clone)]
pub struct Overlay(Arc<Shared>);

struct Shared {
    wanted: Mutex<Wanted>,
    /// Wakes the overlay thread, which sleeps while there is nothing to draw.
    changed: Event,
}

impl Overlay {
    pub fn start(config: Config) -> Result<Self> {
        let shared = Arc::new(Shared {
            wanted: Mutex::new(Wanted {
                playing: false,
                colors: palette::DEFAULT,
                cover: None,
                lyrics: None,
                clock: None,
                config,
            }),
            changed: Event::new()?,
        });
        let for_thread = shared.clone();
        thread::spawn(move || {
            let _listener = Window::listener()
                .inspect_err(|e| eprintln!("the glow won't notice the screen locking: {e}"));
            loop {
                rest(&for_thread);
                // Returns normally when there is nothing to show for a while, or when the monitors
                // changed and the windows need rebuilding.
                if let Err(e) = run(&for_thread) {
                    eprintln!("overlay stopped, restarting: {e}");
                    thread::sleep(RETRY_DELAY);
                }
            }
        });
        Ok(Self(shared))
    }

    /// Forgets the old song, before anything about the new one is known.
    pub fn new_song(&self) {
        self.update(|w| (w.lyrics, w.clock) = (None, None));
    }

    pub fn stop(&self) {
        self.update(|w| w.playing = false);
    }

    pub fn set_clock(&self, report: &media::Clock) {
        let now = Instant::now();
        self.update(|w| {
            w.playing = report.playing;
            w.clock = Some(match w.clock {
                Some(clock) => clock.update(report, now),
                None => SongClock::new(report, now),
            });
        });
    }

    pub fn set_lyrics(&self, lyrics: Option<Arc<Lyrics>>) {
        self.update(|w| w.lyrics = lyrics);
    }

    /// The colors and a small, square picture of the album cover.
    pub fn set_cover(&self, colors: [Color; 2], picture: Option<RgbImage>) {
        let picture = picture.map(Arc::new);
        self.update(|w| (w.colors, w.cover) = (colors, picture));
    }

    pub fn configure(&self, config: Config) {
        self.update(|w| w.config = config);
    }

    fn update(&self, change: impl FnOnce(&mut Wanted)) {
        change(&mut self.0.wanted.lock().unwrap_or_else(PoisonError::into_inner));
        self.0.changed.set();
    }
}

impl Shared {
    fn wanted(&self) -> Wanted {
        self.wanted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The tools for drawing, shared by all monitors.
struct Tools {
    gpu: Gpu,
    shader: Shader,
    ink: Ink,
    stage: Stage,
    dots: Dots,
}

impl Tools {
    fn new() -> Result<Self> {
        let gpu = Gpu::new()?;
        Ok(Self {
            shader: Shader::new(&gpu)?,
            ink: Ink::new(&gpu)?,
            stage: Stage::new(&gpu)?,
            dots: Dots::new(&gpu)?,
            gpu,
        })
    }
}

/// One monitor's window and what is in it.
struct Screen {
    // Fields drop in order: the contents go before the window they are attached to.
    glow: Option<Glow>,
    lyrics: Option<LyricsLayer>,
    _layers: Layers,
    window: Window,
    monitor: Monitor,
    glow_level: f32,
    shown: bool,
}

/// What to draw in one frame.
struct Frame {
    look: Look,
    glow: bool,
    lyrics: Option<(Choice, Song)>,
    lyrics_colors: [Color; 2],
    /// Seconds since the last frame.
    step: f32,
}

/// Which of the monitors were chosen by name. If none was, `usual` decides.
fn chosen(monitors: &[Monitor], names: &[String], usual: impl Fn(&Monitor) -> bool) -> Vec<bool> {
    let named = |monitor: &Monitor| names.contains(&monitor.name);
    let any = monitors.iter().any(named);
    monitors
        .iter()
        .map(|monitor| if any { named(monitor) } else { usual(monitor) })
        .collect()
}

/// A monitor for the user to choose, and what is on it now.
#[derive(Serialize)]
pub struct Display {
    name: String,
    label: String,
    glow: bool,
    lyrics: bool,
}

/// The connected monitors, from left to right.
pub fn displays(config: &Config) -> Vec<Display> {
    let mut monitors = window::monitors();
    monitors.sort_by_key(|m| (m.bounds.left, m.bounds.top));
    let glow_on = chosen(&monitors, &config.glow_on, |_| true);
    let lyrics_on = chosen(&monitors, &config.lyrics_on, Monitor::is_primary);
    monitors
        .iter()
        .zip(glow_on.into_iter().zip(lyrics_on))
        .enumerate()
        .map(|(i, (monitor, (glow, lyrics)))| Display {
            name: monitor.name.clone(),
            label: format!(
                "Screen {}, {} × {}{}",
                i + 1,
                monitor.bounds.right - monitor.bounds.left,
                monitor.bounds.bottom - monitor.bounds.top,
                if monitor.is_primary() { " (main)" } else { "" }
            ),
            glow,
            lyrics,
        })
        .collect()
}

/// Makes the windows that a configuration needs.
fn screens(tools: &Tools, monitors: Vec<Monitor>, config: &Config) -> Result<Vec<Screen>> {
    let glow_on = chosen(&monitors, &config.glow_on, |_| true);
    let lyrics_on = chosen(&monitors, &config.lyrics_on, Monitor::is_primary);
    monitors
        .into_iter()
        .zip(glow_on.into_iter().zip(lyrics_on))
        .filter(|(_, (glow, lyrics))| *glow || *lyrics)
        .map(|(monitor, (glow, lyrics))| {
            let thickness = glow.then_some(config.thickness);
            Screen::new(tools, monitor, thickness, lyrics)
        })
        .collect()
}

impl Screen {
    /// Without a thickness, there is no glow.
    fn new(tools: &Tools, monitor: Monitor, thickness: Option<f32>, lyrics: bool) -> Result<Self> {
        let window = Window::new(monitor.bounds)?;
        let size = [
            (monitor.bounds.right - monitor.bounds.left) as u32,
            (monitor.bounds.bottom - monitor.bounds.top) as u32,
        ];
        let layers = Layers::new(&tools.gpu, window.0)?;
        let glow = thickness
            .map(|thickness| Glow::new(&tools.gpu, &layers, size, monitor.scale, thickness))
            .transpose()?;
        let lyrics = lyrics
            .then(|| {
                let surface = layers.add(&tools.gpu, [0, 0], size)?;
                let position = [monitor.bounds.left as f32, monitor.bounds.top as f32];
                LyricsLayer::new(tools, surface, position, monitor.scale)
            })
            .transpose()?;
        layers.apply(&tools.gpu)?;
        Ok(Self {
            glow,
            lyrics,
            _layers: layers,
            window,
            monitor,
            glow_level: 0.0,
            shown: false,
        })
    }

    /// Sleeps until Windows can take the next frame. False if the monitor is asleep.
    fn wait(&self, gpu: &Gpu) -> Result<bool> {
        let glow = self.glow.iter().flat_map(|g| g.surfaces());
        let lyrics = self.lyrics.iter().map(|l| l.surface());
        gpu.wait_for(glow.chain(lyrics))
    }

    /// Draws a frame. Does nothing, without waiting, while there is nothing to show.
    fn draw(&mut self, tools: &Tools, frame: &Frame, visible: bool) -> Result<()> {
        let target = f32::from(u8::from(visible && frame.glow && self.glow.is_some()));
        self.glow_level = approach(self.glow_level, target, frame.step, FADE_TIME);
        if target == 0.0 && self.glow_level < INVISIBLE {
            self.glow_level = 0.0;
        }
        let song = frame.lyrics.clone().filter(|_| visible);
        let mut lyrics = None;
        if let Some(layer) = &mut self.lyrics
            && layer.update(&tools.ink, song, frame.step)?
        {
            lyrics = Some(layer);
        }
        let glow = self.glow.as_ref().filter(|_| self.glow_level > 0.0);
        if glow.is_none() && lyrics.is_none() {
            if self.shown {
                self.shown = false;
                self.window.hide();
            }
            return Ok(());
        }
        if !self.shown {
            // Before drawing: Windows takes no frames from a hidden window.
            self.shown = true;
            self.window.raise();
        }
        let glow_surfaces = glow.iter().flat_map(|g| g.surfaces());
        let lyrics_surface = lyrics.iter().map(|l| l.surface());
        if !tools.gpu.wait_for(glow_surfaces.chain(lyrics_surface))? {
            return Ok(());
        }
        let fps = if lyrics.is_some() {
            LYRICS_FPS
        } else {
            GLOW_FPS
        };
        let vsyncs = vsyncs_per_frame(self.monitor.refresh_hz, fps);
        if let Some(glow) = glow {
            glow.draw(
                &tools.gpu,
                &tools.shader,
                frame.look,
                self.glow_level,
                vsyncs,
            )?;
        }
        if let Some(layer) = lyrics {
            layer.draw(tools, frame.lyrics_colors, vsyncs)?;
        }
        Ok(())
    }
}

/// Sleeps until there is something to show.
fn rest(shared: &Shared) {
    loop {
        window::pump_messages();
        if shared.wanted().is_active(Instant::now()) {
            return;
        }
        wait(shared, INFINITE);
    }
}

fn run(shared: &Shared) -> Result<()> {
    let connected = window::monitors();
    let monitors = connected.clone();
    if monitors.is_empty() {
        thread::sleep(RETRY_DELAY);
        return Ok(());
    }
    let tools = Tools::new()?;
    let mut config = shared.wanted().config;
    let mut screens = screens(&tools, monitors, &config)?;
    let mut colors = shared.wanted().glow_colors();
    let mut lyrics_colors = shared.wanted().lyrics_colors();
    let mut motion = config.mode.at_rest();
    let mut idle_since = None;
    let mut phase = 0.0;
    let mut beat = 0.0;
    let mut listener: Option<Listener> = None;
    let mut delayed_beats = VecDeque::new();
    let mut blocked = Blocked::Nowhere;
    let mut last_frame = Instant::now();
    let mut next_check = last_frame;

    loop {
        // Before looking at the clock, or things would move by the time since the frame before.
        // Windows doesn't always take frames evenly, so that would show as jitter.
        for screen in screens.iter().filter(|s| s.shown) {
            screen.wait(&tools.gpu)?;
        }
        window::pump_messages();
        // Compare, because Windows also sends these messages when nothing we use has changed.
        if window::take_displays_changed() && window::monitors() != connected {
            return Ok(());
        }
        let wanted = shared.wanted();
        if !wanted.config.fits(&config) {
            // The old windows go first.
            screens.clear();
            screens = self::screens(&tools, connected.clone(), &wanted.config)?;
        }
        config = wanted.config.clone();
        let now = Instant::now();
        let step = (now - last_frame).as_secs_f32().min(MAX_STEP);
        last_frame = now;

        let active = wanted.is_active(now);
        let glow = active && config.mode != Mode::Off;
        let lyrics = wanted.song(now).filter(|_| active);
        let front_changed = window::take_front_changed();
        if active && (front_changed || now >= next_check) {
            next_check = now
                + if front_changed {
                    FRONT_RECHECK
                } else {
                    CHECK_INTERVAL
                };
            blocked = window::blocked();
            screens
                .iter()
                .filter(|s| s.shown)
                .for_each(|s| s.window.raise());
        }

        let glowing = screens.iter().any(|s| s.glow_level > 0.0);
        let shown = screens.iter().any(|s| s.shown);
        if !shown {
            colors = wanted.glow_colors();
            lyrics_colors = wanted.lyrics_colors();
        }
        // Listen only while there is a glow to move.
        let listen = glow && glowing && config.mode == Mode::Sync;
        if listen != listener.is_some() {
            listener = listen.then(Listener::start).transpose()?;
            delayed_beats.clear();
        }
        let heard = listener.as_ref().map_or(0.0, Listener::take_beat);
        let heard = hold_back(&mut delayed_beats, heard, now, config.delays.beats);
        beat = beat_envelope(beat, heard, step);

        colors = blend(colors, wanted.glow_colors(), step);
        lyrics_colors = blend(lyrics_colors, wanted.lyrics_colors(), step);
        motion = motion.approach(config.mode.at_rest(), step);
        phase = (phase + (motion.speed + BEAT.speed * beat) * step) % TAU;
        let look = Look {
            colors,
            phase,
            extent: (motion.extent + BEAT.extent * beat).min(1.0),
            brightness: (motion.brightness + BEAT.brightness * beat).min(1.0) * config.strength,
        };

        let frame = Frame {
            look,
            glow,
            lyrics,
            lyrics_colors,
            step,
        };
        for screen in &mut screens {
            let visible = match blocked {
                Blocked::Monitor(_) => {
                    !config.hide_in_full_screen || !blocked.includes(screen.monitor.handle)
                }
                _ => !blocked.includes(screen.monitor.handle),
            };
            screen.draw(&tools, &frame, visible)?;
        }

        // While something is showing, the next frame is waited for above.
        if screens.iter().any(|s| s.shown) {
            idle_since = None;
            continue;
        }
        let pause = if active {
            idle_since = None;
            let next_line = screens
                .iter()
                .filter_map(|s| s.lyrics.as_ref()?.time_to_next_line());
            next_line
                .fold(CHECK_INTERVAL.as_secs_f32(), f32::min)
                .max(0.0)
        } else {
            let idle = now - *idle_since.get_or_insert(now);
            match RELEASE_DELAY.checked_sub(idle) {
                Some(left) if !left.is_zero() => left.as_secs_f32(),
                _ => return Ok(()),
            }
        };
        wait(shared, (pause * 1000.0).ceil() as u32);
    }
}

impl Wanted {
    /// Whether there is anything to show, and anyone to see it.
    fn is_active(&self, now: Instant) -> bool {
        self.playing
            && !window::nobody_can_see()
            && (self.config.mode != Mode::Off || self.song(now).is_some())
    }

    fn glow_colors(&self) -> [Color; 3] {
        palette::with_bridge(self.config.glow_colors.unwrap_or(self.colors))
    }

    fn lyrics_colors(&self) -> [Color; 2] {
        self.config
            .lyrics_color
            .map_or(self.colors, |color| [color; 2])
    }

    /// The lyrics to show at this moment. None if they are hidden or unknown.
    fn song(&self, now: Instant) -> Option<(Choice, Song)> {
        let time = self.clock?.position(now) as f32 - self.config.delays.lyrics;
        Some((
            self.config.lyrics.clone()?,
            Song {
                lyrics: self.lyrics.clone()?,
                cover: self.cover.clone(),
                time,
            },
        ))
    }
}

/// Moves colors smoothly toward others.
fn blend<const N: usize>(from: [Color; N], to: [Color; N], step: f32) -> [Color; N] {
    std::array::from_fn(|i| {
        std::array::from_fn(|c| approach(from[i][c], to[i][c], step, COLOR_TIME))
    })
}

/// Holds each beat back by `delay` seconds, and returns the strongest one now due.
fn hold_back(waiting: &mut VecDeque<(Instant, f32)>, heard: f32, now: Instant, delay: f32) -> f32 {
    if delay <= 0.0 {
        waiting.clear();
        return heard;
    }
    if heard > 0.0 {
        waiting.push_back((now, heard));
    }
    let mut due = 0.0_f32;
    while let Some((at, strength)) = waiting.front()
        && now.saturating_duration_since(*at).as_secs_f32() >= delay
    {
        due = due.max(*strength);
        waiting.pop_front();
    }
    due
}

/// Sleeps until something changes, Windows sends a message, or time runs out.
fn wait(shared: &Shared, timeout_ms: u32) {
    let changed = [shared.changed.handle()];
    unsafe {
        MsgWaitForMultipleObjectsEx(Some(&changed), timeout_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
    };
}

/// Moves smoothly toward a target at the same pace on any refresh rate.
fn approach(current: f32, target: f32, step: f32, time: f32) -> f32 {
    target + (current - target) * (-step / time).exp()
}

/// Follows beats up quickly and falls back slowly.
fn beat_envelope(current: f32, heard: f32, step: f32) -> f32 {
    let fallen = approach(current, 0.0, step, BEAT_FALL_TIME);
    if heard > fallen {
        approach(fallen, heard, step, BEAT_RISE_TIME)
    } else {
        fallen
    }
}

/// Whole refreshes per frame, closest to the wanted rate: uneven spacing would look jerky.
fn vsyncs_per_frame(refresh_hz: u32, fps: u32) -> u32 {
    ((refresh_hz + fps / 2) / fps).clamp(1, 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rests_unless_there_is_something_to_show() {
        let wanted = |playing: bool, mode: Mode, lyrics: bool| Wanted {
            playing,
            colors: palette::DEFAULT,
            cover: None,
            lyrics: lyrics.then(|| Arc::new(Lyrics { lines: Vec::new() })),
            clock: Some(SongClock::new(
                &media::Clock {
                    playing,
                    position: 0.0,
                    duration: 200.0,
                    rate: 1.0,
                    coarse: false,
                },
                Instant::now(),
            )),
            config: Config {
                mode,
                strength: 1.0,
                thickness: 1.0,
                glow_colors: None,
                lyrics: Some(Choice {
                    style: Style::Ship,
                    size: 1.0,
                    font: None,
                }),
                lyrics_color: None,
                delays: Delays::default(),
                glow_on: Vec::new(),
                lyrics_on: Vec::new(),
                hide_in_full_screen: true,
            },
        };
        let active = |wanted: Wanted| wanted.is_active(Instant::now());
        assert!(active(wanted(true, Mode::Sync, false)));
        assert!(active(wanted(true, Mode::Off, true)));
        assert!(!active(wanted(false, Mode::Sync, true)), "paused");
        assert!(!active(wanted(true, Mode::Off, false)), "nothing to show");
    }

    #[test]
    fn shows_things_on_the_chosen_monitors_or_the_usual_ones() {
        let monitor = |name: &str, left: i32| Monitor {
            handle: Default::default(),
            name: name.into(),
            bounds: windows::Win32::Foundation::RECT {
                left,
                ..Default::default()
            },
            scale: 1.0,
            refresh_hz: 60,
        };
        let monitors = [monitor("A", 0), monitor("B", 1920)];
        let on = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            chosen(&monitors, &names, Monitor::is_primary)
        };
        assert_eq!(on(&["B"]), [false, true]);
        assert_eq!(on(&["A", "B"]), [true, true]);
        assert_eq!(on(&[]), [true, false]);
        assert_eq!(on(&["unplugged"]), [true, false]);
        assert_eq!(on(&["B", "unplugged"]), [false, true]);
    }

    #[test]
    fn spaces_frames_evenly_near_the_wanted_rate() {
        let vsyncs = |fps: u32| [60, 75, 120, 144, 165, 240].map(|hz| vsyncs_per_frame(hz, fps));
        assert_eq!(vsyncs(GLOW_FPS), [1, 1, 2, 2, 3, 4]);
        assert_eq!(vsyncs(LYRICS_FPS), [1, 1, 1, 1, 1, 2]);
        // 0 and 1 mean "hardware default" in Windows.
        assert_eq!([0, 1].map(|hz| vsyncs_per_frame(hz, GLOW_FPS)), [1, 1]);
    }

    #[test]
    fn holds_beats_back_for_slow_speakers() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut waiting = VecDeque::new();
        assert_eq!(
            hold_back(&mut waiting, 0.8, at(0), 0.0),
            0.8,
            "no delay, no waiting"
        );
        assert_eq!(hold_back(&mut waiting, 0.8, at(0), 0.2), 0.0);
        assert_eq!(hold_back(&mut waiting, 0.5, at(100), 0.2), 0.0);
        assert_eq!(hold_back(&mut waiting, 0.0, at(210), 0.2), 0.8);
        assert_eq!(hold_back(&mut waiting, 0.0, at(310), 0.2), 0.5);
        assert!(waiting.is_empty());
    }

    #[test]
    fn a_beat_jumps_up_and_settles_before_the_next_one() {
        let frame = 1.0 / 55.0;
        let peak = beat_envelope(beat_envelope(0.0, 1.0, frame), 1.0, frame);
        assert!(peak > 0.85, "{peak}");
        // Half a second later, at 120 beats per minute.
        let settled = (0..27).fold(peak, |beat, _| beat_envelope(beat, 0.0, frame));
        assert!(settled < 0.12, "{settled}");
    }

    #[test]
    fn a_weak_beat_does_not_cut_a_strong_one_short() {
        let frame = 1.0 / 55.0;
        assert_eq!(
            beat_envelope(0.9, 0.2, frame),
            beat_envelope(0.9, 0.0, frame)
        );
    }

    #[test]
    fn fades_at_the_same_pace_on_any_refresh_rate() {
        let fade = |fps: u32| (0..fps).fold(0.0, |v, _| approach(v, 1.0, 1.0 / fps as f32, 0.5));
        assert!((fade(60) - fade(165)).abs() < 0.001);
        assert!(fade(60) > 0.8);
    }
}
