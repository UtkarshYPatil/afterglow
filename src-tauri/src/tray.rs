//! Tray icon: shows the current track and holds the quick controls.

use std::sync::Arc;

use tauri::{
    AppHandle, Emitter, Wry,
    menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{TrayIcon, TrayIconBuilder},
};

use crate::{
    app::App,
    media::Track,
    overlay::{Mode, Style, black},
    panel,
    settings::Settings,
};

const NOTHING_PLAYING: &str = "No music playing";
const MAX_LABEL_CHARS: usize = 60;

pub const MODES: [(Mode, &str); 4] = [
    (Mode::Sync, "Music sync"),
    (Mode::Flow, "Smooth flow"),
    (Mode::Idle, "Idle (very slow)"),
    (Mode::Off, "Off"),
];
pub const STYLES: [(Style, &str); 18] = [
    (Style::Ship, "Ship"),
    (Style::Fisheye, "Fisheye"),
    (Style::Visual, "Visual"),
    (Style::FisheyeVisual, "Fisheye visual"),
    (Style::Butter, "Butter"),
    (Style::SlotMachine, "Slot machine"),
    (Style::Silk, "Silk"),
    (Style::Codestyle, "Codestyle"),
    (Style::CodestyleVisual, "Codestyle visual"),
    (Style::Wall, "Wall"),
    (Style::Constellation, "Constellation"),
    (Style::Branches, "Branches"),
    (Style::Web, "Web"),
    (Style::NativeDesign, "Native design"),
    (Style::Record, "Record"),
    (Style::MagneticRose, "Magnetic rose"),
    (Style::Glass, "Minimal glass"),
    (Style::Pill, "Pill"),
];

/// What a menu entry does.
#[derive(Clone, Copy)]
enum Action {
    Exit,
    OpenSettings,
    ShowBlackScreen,
    ToggleLyrics,
    SetStyle(Style),
    /// In tenths of a second.
    Shift(i32),
    ResetTiming,
    ToggleAllSongs,
    SetGlow(Mode),
}

impl Action {
    fn apply(self, settings: &mut Settings, track: Option<&Track>) {
        match self {
            Self::Exit | Self::OpenSettings | Self::ShowBlackScreen => {}
            Self::ToggleLyrics => settings.show_lyrics = !settings.show_lyrics,
            Self::SetStyle(style) => settings.style = style,
            Self::Shift(tenths) => settings.set_delay(track, |delay| delay + tenths),
            Self::ResetTiming => settings.set_delay(track, |_| 0),
            Self::ToggleAllSongs => settings.adjust_all_songs = !settings.adjust_all_songs,
            Self::SetGlow(mode) => settings.glow = mode,
        }
    }

    /// Whether the entry has a check mark now.
    fn is_checked(self, settings: &Settings) -> bool {
        match self {
            Self::ToggleLyrics => settings.show_lyrics,
            Self::SetStyle(style) => settings.style == style,
            Self::ToggleAllSongs => settings.adjust_all_songs,
            Self::SetGlow(mode) => settings.glow == mode,
            Self::ShowBlackScreen => black::is_on(),
            Self::Exit | Self::OpenSettings | Self::Shift(_) | Self::ResetTiming => false,
        }
    }
}

#[derive(Clone)]
pub struct Tray {
    icon: TrayIcon,
    now_playing: MenuItem<Wry>,
    timing: MenuItem<Wry>,
    /// Menu entries with a check mark.
    checks: Vec<(Action, CheckMenuItem<Wry>)>,
}

impl Tray {
    pub fn new(handle: &AppHandle, app: Arc<App>) -> tauri::Result<Self> {
        let mut entries = Entries {
            handle,
            buttons: Vec::new(),
            checks: Vec::new(),
        };
        let label = |text: &str| MenuItem::new(handle, text, false, None::<&str>);
        let line = || PredefinedMenuItem::separator(handle);
        let (now_playing, timing) = (label(NOTHING_PLAYING)?, label("")?);

        let show_lyrics = entries.check(Action::ToggleLyrics, "Show lyrics")?;
        let styles = Submenu::new(handle, "Lyrics style", true)?;
        for (style, name) in STYLES {
            styles.append(&entries.check(Action::SetStyle(style), name)?)?;
        }
        let timing_menu = Submenu::with_items(
            handle,
            "Lyrics timing",
            true,
            &[
                &timing,
                &line()?,
                &entries.button(Action::Shift(1), "Show later (+0.1 s)")?,
                &entries.button(Action::Shift(-1), "Show earlier (−0.1 s)")?,
                &entries.button(Action::ResetTiming, "Reset")?,
                &line()?,
                &entries.check(Action::ToggleAllSongs, "Adjust all songs")?,
            ],
        )?;
        let glow = Submenu::new(handle, "Edge glow", true)?;
        for (mode, name) in MODES {
            glow.append(&entries.check(Action::SetGlow(mode), name)?)?;
        }
        let black_screen = entries.check(Action::ShowBlackScreen, "Black screen with clock")?;
        let settings = entries.button(Action::OpenSettings, "Settings…")?;
        let exit = entries.button(Action::Exit, "Exit")?;
        let (first, last) = (line()?, line()?);
        let items: [&dyn IsMenuItem<Wry>; 10] = [
            &now_playing,
            &first,
            &show_lyrics,
            &styles,
            &timing_menu,
            &glow,
            &black_screen,
            &last,
            &settings,
            &exit,
        ];

        let Entries {
            buttons, checks, ..
        } = entries;
        let icon = handle
            .default_window_icon()
            .expect("icon.ico is embedded at build time");
        let icon = TrayIconBuilder::new()
            .icon(icon.clone())
            .tooltip(NOTHING_PLAYING)
            .menu(&Menu::with_items(handle, &items)?)
            .build(handle)?;
        let tray = Self {
            icon: icon.clone(),
            now_playing,
            timing,
            checks,
        };
        tray.refresh(&app);

        let for_events = tray.clone();
        icon.on_menu_event(move |handle, event| {
            let checks = for_events
                .checks
                .iter()
                .map(|(action, item)| (action, item.id()));
            let action = buttons
                .iter()
                .map(|(action, item)| (action, item.id()))
                .chain(checks)
                .find_map(|(action, id)| (id == event.id()).then_some(*action));
            match action {
                Some(Action::Exit) => handle.exit(0),
                Some(Action::OpenSettings) => panel::open(handle),
                Some(Action::ShowBlackScreen) => for_events.show_black_screen(&app),
                Some(action) => {
                    app.change(|settings, track| action.apply(settings, track));
                    for_events.refresh(&app);
                }
                None => {}
            }
        });
        Ok(tray)
    }

    pub fn show_black_screen(&self, app: &Arc<App>) {
        let (tray, app) = (self.clone(), app.clone());
        black::show(move || tray.refresh(&app));
    }

    /// Brings the menu and the settings window up to date with the song and the settings.
    pub fn refresh(&self, app: &App) {
        let (track, settings) = (app.track(), app.settings());
        let title = track.as_ref().map_or(NOTHING_PLAYING.into(), label);
        let result = self
            .icon
            .set_tooltip(Some(&title))
            .and_then(|()| self.now_playing.set_text(menu_text(&title)))
            .and_then(|()| {
                self.timing
                    .set_text(describe_timing(&settings, track.as_ref()))
            })
            .and_then(|()| {
                self.checks
                    .iter()
                    .try_for_each(|(action, item)| item.set_checked(action.is_checked(&settings)))
            })
            .and_then(|()| self.icon.app_handle().emit("changed", ()));
        if let Err(e) = result {
            eprintln!("could not update the tray menu: {e}");
        }
    }
}

/// Collects menu entries along with what they do.
struct Entries<'a> {
    handle: &'a AppHandle,
    buttons: Vec<(Action, MenuItem<Wry>)>,
    checks: Vec<(Action, CheckMenuItem<Wry>)>,
}

impl Entries<'_> {
    fn button(&mut self, action: Action, name: &str) -> tauri::Result<MenuItem<Wry>> {
        let item = MenuItem::new(self.handle, name, true, None::<&str>)?;
        self.buttons.push((action, item.clone()));
        Ok(item)
    }

    fn check(&mut self, action: Action, name: &str) -> tauri::Result<CheckMenuItem<Wry>> {
        let item = CheckMenuItem::new(self.handle, name, true, false, None::<&str>)?;
        self.checks.push((action, item.clone()));
        Ok(item)
    }
}

fn describe_timing(settings: &Settings, track: Option<&Track>) -> String {
    let (what, tenths) = match settings.adjust_all_songs {
        true => ("All songs", settings.delay),
        false => ("This song", settings.song_delay(track)),
    };
    match tenths {
        0 => format!("{what}: on time"),
        1.. => format!("{what}: {:.1} s later", f64::from(tenths) / 10.0),
        _ => format!("{what}: {:.1} s earlier", f64::from(-tenths) / 10.0),
    }
}

pub fn label(track: &Track) -> String {
    let full = match track.artist.as_str() {
        "" => track.title.clone(),
        artist => format!("{} — {artist}", track.title),
    };
    if full.chars().count() <= MAX_LABEL_CHARS {
        return full;
    }
    full.chars()
        .take(MAX_LABEL_CHARS - 1)
        .chain(['…'])
        .collect()
}

/// Windows menus treat a single "&" as a keyboard-shortcut marker.
fn menu_text(label: &str) -> String {
    label.replace('&', "&&")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str) -> Track {
        Track {
            app: String::new(),
            title: title.into(),
            artist: artist.into(),
            album: String::new(),
        }
    }

    #[test]
    fn shortens_long_titles_without_splitting_characters() {
        let text = label(&track(&"é".repeat(200), "Artist"));
        assert_eq!(text.chars().count(), MAX_LABEL_CHARS);
        assert!(text.ends_with('…'));
        assert_eq!(label(&track("Song", "Artist")), "Song — Artist");
        assert_eq!(label(&track("Song", "")), "Song");
    }

    #[test]
    fn keeps_ampersands_visible_in_the_menu() {
        assert_eq!(menu_text("Simon & Garfunkel"), "Simon && Garfunkel");
    }

    #[test]
    fn menu_actions_change_settings_and_check_marks() {
        let song = track("Song", "Artist");
        let mut settings = Settings::default();
        for action in [
            Action::Shift(1),
            Action::Shift(1),
            Action::SetStyle(Style::Glass),
            Action::SetGlow(Mode::Off),
        ] {
            action.apply(&mut settings, Some(&song));
        }
        assert_eq!(
            describe_timing(&settings, Some(&song)),
            "This song: 0.2 s later"
        );
        assert!(Action::SetStyle(Style::Glass).is_checked(&settings));
        assert!(!Action::SetGlow(Mode::Sync).is_checked(&settings));
        Action::ToggleAllSongs.apply(&mut settings, Some(&song));
        assert_eq!(
            describe_timing(&settings, Some(&song)),
            "All songs: on time"
        );
        Action::Shift(-3).apply(&mut settings, Some(&song));
        assert_eq!(describe_timing(&settings, None), "All songs: 0.3 s earlier");
        Action::ResetTiming.apply(&mut settings, None);
        assert_eq!(settings.delay, 0);
    }
}
