//! Connects the music player, the lyrics, the settings and the overlay.

use std::{
    path::Path,
    sync::{Mutex, PoisonError},
};

use image::RgbImage;

use crate::{
    lyrics::Lookup,
    media::{Event, Track},
    overlay::{Choice, Config, Delays, Overlay},
    palette,
    settings::{Settings, Store},
};

/// The settings count in tenths of a second.
const TENTHS: f32 = 10.0;

pub struct App {
    overlay: Overlay,
    lookup: Lookup,
    settings: Store,
    track: Mutex<Option<Track>>,
}

impl App {
    pub fn start(config: &Path, cache: &Path) -> windows::core::Result<Self> {
        let settings = Store::open(config.join("settings.json"));
        let overlay = Overlay::start(config_for(&settings.get(), None))?;
        let for_lookup = overlay.clone();
        let lookup = Lookup::start(cache.join("lyrics"), move |lyrics| {
            println!("[lyrics] {} lines", lyrics.lines.len());
            for_lookup.set_lyrics(Some(lyrics));
        });
        Ok(Self {
            overlay,
            lookup,
            settings,
            track: Mutex::default(),
        })
    }

    pub fn track(&self) -> Option<Track> {
        self.track
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn settings(&self) -> Settings {
        self.settings.get()
    }

    pub fn is_first_start(&self) -> bool {
        self.settings.is_new
    }

    /// Changes the settings, and shows the result at once.
    pub fn change(&self, change: impl FnOnce(&mut Settings, Option<&Track>)) {
        // Held until the end, or a new song in between could end up with the old one's timing.
        let track = self.track.lock().unwrap_or_else(PoisonError::into_inner);
        let settings = self.settings.update(|s| change(s, track.as_ref()));
        self.overlay
            .configure(config_for(&settings, track.as_ref()));
    }

    /// What the settings mean for the current song.
    pub fn config(&self) -> Config {
        config_for(&self.settings(), self.track().as_ref())
    }

    /// Reacts to the music player.
    pub fn handle(&self, event: Event) {
        match event {
            Event::Track(track) => self.new_track(track),
            Event::Art(art) => {
                let (colors, picture) = read_cover(art).unzip();
                self.overlay
                    .set_cover(colors.unwrap_or(palette::DEFAULT), picture);
            }
            Event::Clock(clock) => {
                self.overlay.set_clock(&clock);
                // Until the length is known, lyrics could be for a different recording.
                let track = self.track().filter(|_| clock.duration > 0.0);
                if track.is_some_and(|t| self.lookup.find(&t, clock.duration)) {
                    // Any lyrics so far were for a different recording.
                    self.overlay.set_lyrics(None);
                }
            }
        }
    }

    fn new_track(&self, track: Option<Track>) {
        match &track {
            Some(t) => println!(
                "[track] {} | {} | {} | {}",
                t.title, t.artist, t.album, t.app
            ),
            None => {
                println!("[track] none");
                self.overlay.stop();
            }
        }
        // In this order, so lyrics that arrive late can't land on the new song.
        self.lookup.forget();
        self.overlay.new_song();
        let mut current = self.track.lock().unwrap_or_else(PoisonError::into_inner);
        *current = track;
        self.overlay
            .configure(config_for(&self.settings.get(), current.as_ref()));
    }
}

/// Percentages outside of these would only come from editing the file by hand.
fn share(percent: u32, least: u32, most: u32) -> f32 {
    percent.clamp(least, most) as f32 / 100.0
}

fn config_for(settings: &Settings, track: Option<&Track>) -> Config {
    let color = |text: &String| palette::from_hex(text);
    let glow_colors = settings.glow_colors.as_ref();
    Config {
        mode: settings.glow,
        strength: share(settings.glow_strength, 10, 150),
        thickness: share(settings.glow_thickness, 20, 200),
        glow_colors: glow_colors.and_then(|[a, b]| Some([color(a)?, color(b)?])),
        lyrics: settings.show_lyrics.then(|| Choice {
            style: settings.style,
            size: share(settings.lyrics_size, 50, 150),
            font: settings.lyrics_font.clone(),
        }),
        lyrics_color: settings.lyrics_color.as_ref().and_then(color),
        delays: delays(settings, track),
        glow_on: settings.glow_monitors.clone(),
        lyrics_on: settings.lyrics_monitors.clone(),
        hide_in_full_screen: settings.hide_in_full_screen,
    }
}

fn delays(settings: &Settings, track: Option<&Track>) -> Delays {
    Delays {
        lyrics: (settings.delay + settings.song_delay(track)) as f32 / TENTHS,
        // Slow speakers hold back the beat too; mistimed lyrics don't.
        beats: settings.delay as f32 / TENTHS,
    }
}

/// The colors of an album cover, and the cover itself. None without one that can be read.
fn read_cover(art: Option<Vec<u8>>) -> Option<([palette::Color; 2], RgbImage)> {
    palette::from_cover(&art?)
        .inspect_err(|e| eprintln!("could not read the album cover: {e}"))
        .ok()
}
