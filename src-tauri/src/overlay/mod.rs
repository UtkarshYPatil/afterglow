//! The overlay: decides when the glow shows and animates it on its own thread.

mod glow;
mod window;

use std::{
    f32::consts::TAU,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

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
    palette::{self, Color},
};
use glow::{Glow, Gpu, Look};
use window::{Blocked, Monitor, Window};

const RETRY_DELAY: Duration = Duration::from_secs(2);
/// How often to look for full-screen apps and come back above the taskbar.
const CHECK_INTERVAL: Duration = Duration::from_millis(500);
/// Longest animation step, so waking from sleep doesn't jump.
const MAX_STEP: f32 = 0.1;
const TARGET_FPS: u32 = 60;

/// Seconds to cover about two thirds of a fade.
const FADE_TIME: f32 = 0.25;
const COLOR_TIME: f32 = 0.6;
const INVISIBLE: f32 = 0.004;

/// A beat rises almost at once and dies away softly, in seconds.
const BEAT_RISE_TIME: f32 = 0.015;
const BEAT_FALL_TIME: f32 = 0.22;

#[derive(Clone, Copy, Debug, PartialEq)]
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

#[derive(Clone, Copy)]
struct Wanted {
    playing: bool,
    colors: [Color; 3],
    mode: Mode,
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
    pub fn start() -> Result<Self> {
        let shared = Arc::new(Shared {
            wanted: Mutex::new(Wanted {
                playing: false,
                colors: palette::with_bridge(palette::DEFAULT),
                mode: Mode::Sync,
            }),
            changed: Event::new()?,
        });
        let for_thread = shared.clone();
        thread::spawn(move || {
            let _listener = Window::listener()
                .inspect_err(|e| eprintln!("the glow won't notice the screen locking: {e}"));
            loop {
                // Returns normally when the monitors changed and the windows need rebuilding.
                if let Err(e) = run(&for_thread) {
                    eprintln!("overlay stopped, restarting: {e}");
                    thread::sleep(RETRY_DELAY);
                }
            }
        });
        Ok(Self(shared))
    }

    pub fn set_playing(&self, playing: bool) {
        self.update(|w| w.playing = playing);
    }

    pub fn set_colors(&self, colors: [Color; 2]) {
        self.update(|w| w.colors = palette::with_bridge(colors));
    }

    pub fn mode(&self) -> Mode {
        self.0.wanted().mode
    }

    pub fn set_mode(&self, mode: Mode) {
        self.update(|w| w.mode = mode);
    }

    fn update(&self, change: impl FnOnce(&mut Wanted)) {
        change(&mut self.0.wanted.lock().unwrap_or_else(PoisonError::into_inner));
        self.0.changed.set();
    }
}

impl Shared {
    fn wanted(&self) -> Wanted {
        *self.wanted.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One monitor's window and its glow.
struct Screen {
    // Dropped before the window it is attached to.
    glow: Glow,
    window: Window,
    monitor: Monitor,
    level: f32,
}

impl Screen {
    fn new(gpu: &Gpu, monitor: Monitor) -> Result<Self> {
        let window = Window::new(monitor.bounds)?;
        let width = (monitor.bounds.right - monitor.bounds.left) as u32;
        let height = (monitor.bounds.bottom - monitor.bounds.top) as u32;
        let glow = Glow::new(gpu, window.0, width, height, monitor.scale)?;
        Ok(Self {
            glow,
            window,
            monitor,
            level: 0.0,
        })
    }

    fn draw(&mut self, gpu: &Gpu, look: Look, visible: bool, step: f32) -> Result<()> {
        let was_hidden = self.level == 0.0;
        if was_hidden && !visible {
            return Ok(());
        }
        self.level = approach(self.level, f32::from(u8::from(visible)), step, FADE_TIME);
        if !visible && self.level < INVISIBLE {
            self.level = 0.0;
            self.window.hide();
            return Ok(());
        }
        if was_hidden {
            // Before drawing: Windows takes no frames from a hidden window.
            self.window.raise();
        }
        self.glow.draw(
            gpu,
            look,
            self.level,
            vsyncs_per_frame(self.monitor.refresh_hz),
        )
    }
}

fn run(shared: &Shared) -> Result<()> {
    let monitors = window::monitors();
    if monitors.is_empty() {
        thread::sleep(RETRY_DELAY);
        return Ok(());
    }
    let gpu = Gpu::new()?;
    let mut screens = monitors
        .into_iter()
        .map(|monitor| Screen::new(&gpu, monitor))
        .collect::<Result<Vec<_>>>()?;
    let mut colors = shared.wanted().colors;
    let mut motion = shared.wanted().mode.at_rest();
    let mut phase = 0.0;
    let mut beat = 0.0;
    let mut listener: Option<Listener> = None;
    let mut blocked = Blocked::Nowhere;
    let mut last_frame = Instant::now();
    let mut next_check = last_frame;

    loop {
        window::pump_messages();
        // Compare, because Windows also sends these messages when nothing we use has changed.
        if window::take_displays_changed()
            && window::monitors()
                .iter()
                .ne(screens.iter().map(|s| &s.monitor))
        {
            return Ok(());
        }
        let wanted = shared.wanted();
        let active = wanted.playing && wanted.mode != Mode::Off && !window::nobody_can_see();

        let now = Instant::now();
        let step = (now - last_frame).as_secs_f32().min(MAX_STEP);
        last_frame = now;
        if active && (window::take_front_changed() || now >= next_check) {
            next_check = now + CHECK_INTERVAL;
            blocked = window::blocked();
            screens
                .iter()
                .filter(|s| s.level > 0.0)
                .for_each(|s| s.window.raise());
        }

        let showing = screens.iter().any(|s| s.level > 0.0);
        if !showing {
            colors = wanted.colors;
        }
        // Listen only while there is a glow to move.
        let listen = active && showing && wanted.mode == Mode::Sync;
        if listen != listener.is_some() {
            listener = listen.then(Listener::start).transpose()?;
        }
        let heard = listener.as_ref().map_or(0.0, Listener::take_beat);
        beat = beat_envelope(beat, heard, step);

        colors = std::array::from_fn(|i| {
            std::array::from_fn(|c| approach(colors[i][c], wanted.colors[i][c], step, COLOR_TIME))
        });
        motion = motion.approach(wanted.mode.at_rest(), step);
        phase = (phase + (motion.speed + BEAT.speed * beat) * step) % TAU;
        let look = Look {
            colors,
            phase,
            extent: (motion.extent + BEAT.extent * beat).min(1.0),
            brightness: (motion.brightness + BEAT.brightness * beat).min(1.0),
        };

        for screen in &mut screens {
            let visible = active && !blocked.includes(screen.monitor.handle);
            screen.draw(&gpu, look, visible, step)?;
        }

        // While something is visible, drawing itself waits for the next frame.
        if screens.iter().all(|s| s.level == 0.0) {
            wait(
                shared,
                if active {
                    CHECK_INTERVAL.as_millis() as u32
                } else {
                    INFINITE
                },
            );
        }
    }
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

/// Whole refreshes per frame, closest to 60 fps: uneven spacing would look jerky.
fn vsyncs_per_frame(refresh_hz: u32) -> u32 {
    ((refresh_hz + TARGET_FPS / 2) / TARGET_FPS).clamp(1, 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_frames_evenly_near_60_fps() {
        assert_eq!(
            [60, 75, 120, 144, 165, 240].map(vsyncs_per_frame),
            [1, 1, 2, 2, 3, 4]
        );
        // 0 and 1 mean "hardware default" in Windows.
        assert_eq!([0, 1].map(vsyncs_per_frame), [1, 1]);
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
