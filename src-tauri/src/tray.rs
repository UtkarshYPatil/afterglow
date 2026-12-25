//! Tray icon: shows the current track, switches the glow, and quits the app.

use tauri::{
    AppHandle, Wry,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::{TrayIcon, TrayIconBuilder},
};

use crate::{
    media::Track,
    overlay::{Mode, Overlay},
};

const NOTHING_PLAYING: &str = "No music playing";
const EXIT_ID: &str = "exit";
const MODES: [(Mode, &str); 4] = [
    (Mode::Sync, "Music sync"),
    (Mode::Flow, "Smooth flow"),
    (Mode::Idle, "Idle (very slow)"),
    (Mode::Off, "Off"),
];
const MAX_LABEL_CHARS: usize = 60;

pub struct Tray {
    icon: TrayIcon,
    now_playing: MenuItem<Wry>,
}

impl Tray {
    pub fn new(app: &AppHandle, overlay: Overlay) -> tauri::Result<Self> {
        let now_playing = MenuItem::new(app, NOTHING_PLAYING, false, None::<&str>)?;
        let exit = MenuItem::with_id(app, EXIT_ID, "Exit", true, None::<&str>)?;
        let separator = PredefinedMenuItem::separator(app)?;
        let modes = MODES
            .iter()
            .map(|&(mode, name)| {
                let checked = mode == overlay.mode();
                Ok((
                    mode,
                    CheckMenuItem::with_id(app, name, name, true, checked, None::<&str>)?,
                ))
            })
            .collect::<tauri::Result<Vec<_>>>()?;
        let glow = Submenu::new(app, "Edge glow", true)?;
        for (_, item) in &modes {
            glow.append(item)?;
        }
        let icon = app
            .default_window_icon()
            .expect("icon.ico is embedded at build time");
        let icon = TrayIconBuilder::new()
            .icon(icon.clone())
            .tooltip(NOTHING_PLAYING)
            .menu(&Menu::with_items(
                app,
                &[&now_playing, &separator, &glow, &exit],
            )?)
            .on_menu_event(move |app, event| {
                if event.id() == EXIT_ID {
                    app.exit(0);
                }
                let Some((mode, _)) = modes.iter().find(|(_, item)| item.id() == event.id()) else {
                    return;
                };
                overlay.set_mode(*mode);
                for (other, item) in &modes {
                    if let Err(e) = item.set_checked(other == mode) {
                        eprintln!("could not update the glow menu: {e}");
                    }
                }
            })
            .build(app)?;
        Ok(Self { icon, now_playing })
    }

    pub fn show(&self, track: Option<&Track>) -> tauri::Result<()> {
        let label = track.map_or(NOTHING_PLAYING.into(), label);
        self.icon.set_tooltip(Some(&label))?;
        self.now_playing.set_text(menu_text(&label))
    }
}

fn label(track: &Track) -> String {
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
}
