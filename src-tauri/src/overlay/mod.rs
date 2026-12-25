//! The overlay: decides when the glow shows and animates it on its own thread.

mod glow;
mod window;

use std::{
    f32::consts::TAU,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::HANDLE,
        System::Threading::{CreateEventW, INFINITE, SetEvent},
        UI::WindowsAndMessaging::{MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT},
    },
    core::Result,
};

use crate::palette::{self, Color};
use glow::{Glow, Gpu, Look};
use window::{Monitor, Window};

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// Colors flow smoothly around the screen.
    Flow,
    /// The same, very slowly.
    Idle,
    Off,
}

impl Mode {
    /// Radians per second around the screen edge.
    fn speed(self) -> f32 {
        match self {
            Self::Flow => 0.45,
            Self::Idle | Self::Off => 0.06,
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
    changed: OwnedHandle,
}

impl Overlay {
    pub fn start() -> Result<Self> {
        let event = unsafe { CreateEventW(None, false, false, None)? };
        let shared = Arc::new(Shared {
            wanted: Mutex::new(Wanted {
                playing: false,
                colors: palette::with_bridge(palette::DEFAULT),
                mode: Mode::Flow,
            }),
            // SAFETY: we just created this handle and nothing else owns it.
            changed: unsafe { OwnedHandle::from_raw_handle(event.0) },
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
        // Fails only for an invalid handle, and we own this one.
        let _ = unsafe { SetEvent(HANDLE(self.0.changed.as_raw_handle())) };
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
    let mut look = Look {
        colors: shared.wanted().colors,
        phase: 0.0,
    };
    let mut speed = shared.wanted().mode.speed();
    let mut full_screen = None;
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
        let active = wanted.playing && wanted.mode != Mode::Off && !window::is_locked();

        let now = Instant::now();
        let step = (now - last_frame).as_secs_f32().min(MAX_STEP);
        last_frame = now;
        if active && now >= next_check {
            next_check = now + CHECK_INTERVAL;
            full_screen = window::full_screen_monitor();
            screens
                .iter()
                .filter(|s| s.level > 0.0)
                .for_each(|s| s.window.raise());
        }

        if screens.iter().all(|s| s.level == 0.0) {
            look.colors = wanted.colors;
        }
        look.colors = std::array::from_fn(|i| {
            std::array::from_fn(|c| {
                approach(look.colors[i][c], wanted.colors[i][c], step, COLOR_TIME)
            })
        });
        speed = approach(speed, wanted.mode.speed(), step, COLOR_TIME);
        look.phase = (look.phase + speed * step) % TAU;

        for screen in &mut screens {
            let visible = active && full_screen != Some(screen.monitor.handle);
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
    let changed = [HANDLE(shared.changed.as_raw_handle())];
    unsafe {
        MsgWaitForMultipleObjectsEx(Some(&changed), timeout_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
    };
}

/// Moves smoothly toward a target at the same pace on any refresh rate.
fn approach(current: f32, target: f32, step: f32, time: f32) -> f32 {
    target + (current - target) * (-step / time).exp()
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
    fn fades_at_the_same_pace_on_any_refresh_rate() {
        let fade = |fps: u32| (0..fps).fold(0.0, |v, _| approach(v, 1.0, 1.0 / fps as f32, 0.5));
        assert!((fade(60) - fade(165)).abs() < 0.001);
        assert!(fade(60) > 0.8);
    }
}
