//! Choices that survive a restart.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    media::Track,
    overlay::{Mode, Style},
};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub glow: Mode,
    /// In percent.
    pub glow_strength: u32,
    pub glow_thickness: u32,
    /// As "#rrggbb". None for those of the album cover.
    pub glow_colors: Option<[String; 2]>,
    /// Names of monitors. None of them connected, or an empty list, means the usual ones.
    pub glow_monitors: Vec<String>,
    pub show_lyrics: bool,
    pub style: Style,
    /// In percent.
    pub lyrics_size: u32,
    /// None for the style's own.
    pub lyrics_font: Option<String>,
    pub lyrics_color: Option<String>,
    pub lyrics_monitors: Vec<String>,
    pub hide_in_full_screen: bool,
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
            glow_strength: 100,
            glow_thickness: 100,
            glow_colors: None,
            glow_monitors: Vec::new(),
            show_lyrics: true,
            style: Style::Ship,
            lyrics_size: 100,
            lyrics_font: None,
            lyrics_color: None,
            lyrics_monitors: Vec::new(),
            hide_in_full_screen: true,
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
        } else {
            self.set_song_delay(track, change);
        }
    }

    /// Does nothing without a song.
    pub fn set_song_delay(&mut self, track: Option<&Track>, change: impl FnOnce(i32) -> i32) {
        let Some(track) = track else { return };
        match change(self.song_delay(Some(track))) {
            0 => self.song_delays.remove(&song_key(track)),
            delay => self.song_delays.insert(song_key(track), delay),
        };
    }
}

impl Settings {
    /// Changes the setting with this name in the file. Changes nothing if there is no such setting
    /// or the value doesn't fit it.
    pub fn set(&mut self, name: &str, value: Value) -> Result<(), String> {
        let mut all = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        *all.get_mut(name).ok_or("there is no such setting")? = value;
        *self = serde_json::from_value(all).map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn song_key(track: &Track) -> String {
    format!("{} — {}", track.artist, track.title)
}

pub struct Store {
    file: PathBuf,
    settings: Mutex<Settings>,
    /// Whether there were no settings yet, so this is the first start.
    pub is_new: bool,
}

impl Store {
    pub fn open(file: PathBuf) -> Self {
        let mut is_new = false;
        let settings = match load(&file) {
            Ok(settings) => settings,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                is_new = true;
                Settings::default()
            }
            Err(e) => {
                // Keep the unreadable file: it may hold timing fixes worth rescuing.
                eprintln!("could not read the settings, starting fresh: {e}");
                let _ = fs::rename(&file, file.with_extension("broken.json"));
                Settings::default()
            }
        };
        let store = Self {
            file,
            settings: Mutex::new(settings),
            is_new,
        };
        if is_new {
            // The file is what tells the next start that it is not the first.
            store.update(|_| {});
        }
        store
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
    let text = fs::read_to_string(file)?;
    // Some editors put an invisible mark at the beginning.
    Ok(serde_json::from_str(text.trim_start_matches('\u{feff}'))?)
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
    fn changes_settings_by_name_but_only_to_what_fits() {
        let mut settings = Settings::default();
        settings.set("glow_strength", 60.into()).unwrap();
        settings.set("style", "web".into()).unwrap();
        settings.set("lyrics_font", "Georgia".into()).unwrap();
        settings.set("lyrics_font", Value::Null).unwrap();
        let expected = Settings {
            glow_strength: 60,
            style: Style::Web,
            ..Settings::default()
        };
        assert_eq!(settings, expected);
        for (name, value) in [
            ("glow_strength", Value::from("much")),
            ("glow_strength", Value::from(-5)),
            ("style", Value::from("no such style")),
            ("no such setting", Value::from(1)),
        ] {
            assert!(settings.set(name, value).is_err(), "{name}");
            assert_eq!(settings, expected);
        }
    }

    #[test]
    fn remembers_choices_and_accepts_older_files() {
        let file = temp_file("remember");
        let store = Store::open(file.clone());
        assert!(store.is_new);
        assert!(!Store::open(file.clone()).is_new, "only the first time");
        let saved = store.update(|s| {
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
        fs::write(&file, "\u{feff}{\"delay\": 7}").unwrap();
        assert_eq!(Store::open(file.clone()).get().delay, 7);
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
