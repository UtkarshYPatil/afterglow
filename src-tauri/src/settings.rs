//! Choices that survive a restart.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use serde::{Deserialize, Serialize};

use crate::{
    media::Track,
    overlay::{Mode, Style},
};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub glow: Mode,
    pub show_lyrics: bool,
    pub style: Style,
    /// Delay for every song, in tenths of a second. Positive is later, as for Bluetooth speakers.
    pub delay: i32,
    /// Extra delay for single songs whose lyrics are mistimed.
    pub song_delays: BTreeMap<String, i32>,
    /// Whether the timing controls change every song or just the current one.
    pub adjust_all_songs: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            glow: Mode::Sync,
            show_lyrics: true,
            style: Style::Ship,
            delay: 0,
            song_delays: BTreeMap::new(),
            adjust_all_songs: false,
        }
    }
}

impl Settings {
    pub fn song_delay(&self, track: Option<&Track>) -> i32 {
        track
            .and_then(|t| self.song_delays.get(&song_key(t)))
            .copied()
            .unwrap_or(0)
    }

    /// Changes the delay the controls currently apply to. Does nothing for "this song" without one.
    pub fn set_delay(&mut self, track: Option<&Track>, change: impl FnOnce(i32) -> i32) {
        if self.adjust_all_songs {
            self.delay = change(self.delay);
            return;
        }
        let Some(track) = track else { return };
        match change(self.song_delay(Some(track))) {
            0 => self.song_delays.remove(&song_key(track)),
            delay => self.song_delays.insert(song_key(track), delay),
        };
    }
}

fn song_key(track: &Track) -> String {
    format!("{} — {}", track.artist, track.title)
}

pub struct Store {
    file: PathBuf,
    settings: Mutex<Settings>,
}

impl Store {
    pub fn open(file: PathBuf) -> Self {
        let settings = match load(&file) {
            Ok(settings) => settings,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Settings::default(),
            Err(e) => {
                // Keep the unreadable file: it may hold timing fixes worth rescuing.
                eprintln!("could not read the settings, starting fresh: {e}");
                let _ = fs::rename(&file, file.with_extension("broken.json"));
                Settings::default()
            }
        };
        Self {
            file,
            settings: Mutex::new(settings),
        }
    }

    pub fn get(&self) -> Settings {
        self.settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Changes the settings, saves them, and returns the result.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> Settings {
        let mut settings = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut settings);
        if let Err(e) = save(&self.file, &settings) {
            eprintln!("could not save the settings: {e}");
        }
        settings.clone()
    }
}

fn load(file: &Path) -> io::Result<Settings> {
    Ok(serde_json::from_str(&fs::read_to_string(file)?)?)
}

/// Writes a new file and swaps it in, so a crash can't leave half a file.
fn save(file: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let fresh = file.with_extension("new.json");
    fs::write(&fresh, serde_json::to_string_pretty(settings)?)?;
    fs::rename(fresh, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str) -> Track {
        Track {
            app: String::new(),
            title: title.into(),
            artist: "Artist".into(),
            album: String::new(),
        }
    }

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("afterglow-{name}-{}.json", std::process::id()))
    }

    #[test]
    fn delays_apply_to_one_song_or_all() {
        let (a, b) = (track("A"), track("B"));
        let mut settings = Settings::default();
        settings.set_delay(Some(&a), |d| d + 2);
        assert_eq!(
            (settings.song_delay(Some(&a)), settings.song_delay(Some(&b))),
            (2, 0)
        );
        settings.adjust_all_songs = true;
        settings.set_delay(Some(&a), |d| d - 1);
        assert_eq!((settings.delay, settings.song_delay(Some(&a))), (-1, 2));
        settings.adjust_all_songs = false;
        settings.set_delay(Some(&a), |_| 0);
        assert!(
            settings.song_delays.is_empty(),
            "a reset song takes no space"
        );
        settings.set_delay(None, |d| d + 1);
        assert_eq!(settings.song_delay(None), 0);
    }

    #[test]
    fn remembers_choices_and_accepts_older_files() {
        let file = temp_file("remember");
        let saved = Store::open(file.clone()).update(|s| {
            s.style = Style::Glass;
            s.delay = 3;
        });
        assert_eq!(Store::open(file.clone()).get(), saved);
        fs::write(&file, r#"{"delay": 5}"#).unwrap();
        assert_eq!(
            Store::open(file.clone()).get(),
            Settings {
                delay: 5,
                ..Settings::default()
            }
        );
        // Ship took Kinetic's place, and Codestyle Typewriter's.
        fs::write(&file, r#"{"style": "kinetic"}"#).unwrap();
        assert_eq!(Store::open(file.clone()).get().style, Style::Ship);
        fs::write(&file, r#"{"style": "typewriter"}"#).unwrap();
        assert_eq!(Store::open(file.clone()).get().style, Style::Codestyle);
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn keeps_a_copy_of_an_unreadable_file() {
        let file = temp_file("broken");
        fs::write(&file, "{ not json").unwrap();
        assert_eq!(Store::open(file.clone()).get(), Settings::default());
        let copy = file.with_extension("broken.json");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "{ not json");
        fs::remove_file(copy).unwrap();
    }
}
