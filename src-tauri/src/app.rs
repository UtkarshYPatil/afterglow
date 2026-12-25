//! Connects the music player, the lyrics, the settings and the overlay.

use std::{
    path::Path,
    sync::{Mutex, PoisonError},
};

use crate::{
    lyrics::Lookup,
    media::{Event, Track},
    overlay::{Delays, Overlay},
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
        let current = settings.get();
        let style = current.show_lyrics.then_some(current.style);
        let overlay = Overlay::start(current.glow, style, delays(&current, None))?;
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

    /// Changes the settings, and shows the result at once.
    pub fn change(&self, change: impl FnOnce(&mut Settings, Option<&Track>)) {
        let track = self.track();
        let settings = self.settings.update(|s| change(s, track.as_ref()));
        self.overlay.set_mode(settings.glow);
        self.overlay
            .set_style(settings.show_lyrics.then_some(settings.style));
        self.overlay.set_delays(delays(&settings, track.as_ref()));
    }

    /// Reacts to the music player.
    pub fn handle(&self, event: Event) {
        match event {
            Event::Track(track) => self.new_track(track),
            Event::Art(art) => self.overlay.set_colors(cover_colors(art)),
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
        self.overlay
            .set_delays(delays(&self.settings.get(), track.as_ref()));
        *self.track.lock().unwrap_or_else(PoisonError::into_inner) = track;
    }
}

fn delays(settings: &Settings, track: Option<&Track>) -> Delays {
    Delays {
        lyrics: (settings.delay + settings.song_delay(track)) as f32 / TENTHS,
        // Slow speakers hold back the beat too; mistimed lyrics don't.
        beats: settings.delay as f32 / TENTHS,
    }
}

fn cover_colors(art: Option<Vec<u8>>) -> [palette::Color; 2] {
    let Some(bytes) = art else {
        return palette::DEFAULT;
    };
    palette::from_cover(&bytes).unwrap_or_else(|e| {
        eprintln!("could not read the album cover: {e}");
        palette::DEFAULT
    })
}
