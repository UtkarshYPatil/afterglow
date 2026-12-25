//! The settings window, and the commands that its page (in `ui/`) can call. The window is made
//! when it is opened and gone when it is closed, along with the browser engine behind it.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::{
    app::App,
    overlay::{self, Display, Mode, Style, black},
    settings::Settings,
    tray::{MODES, STYLES, Tray, label},
};

const WINDOW: &str = "settings";
/// Whether the window is being made. Until it is there, Tauri would make another one.
static OPENING: AtomicBool = AtomicBool::new(false);

/// Everything the page shows.
#[derive(Serialize)]
pub struct Page {
    settings: Settings,
    /// None if nothing is playing.
    song: Option<String>,
    /// In tenths of a second.
    song_delay: i32,
    black_screen: bool,
    displays: Vec<Display>,
    styles: Vec<(Style, &'static str)>,
    modes: Vec<(Mode, &'static str)>,
}

pub fn open(handle: &AppHandle) {
    if let Some(window) = handle.get_webview_window(WINDOW) {
        let shown = window.unminimize().and_then(|()| window.set_focus());
        if let Err(e) = shown {
            eprintln!("could not show the settings: {e}");
        }
        return;
    }
    if OPENING.swap(true, Ordering::AcqRel) {
        return;
    }
    let handle = handle.clone();
    // Windows would wait forever for a window made while it handles a menu click.
    thread::spawn(move || {
        let window = WebviewWindowBuilder::new(&handle, WINDOW, WebviewUrl::default())
            .title("Afterglow settings")
            .inner_size(560.0, 780.0)
            .min_inner_size(400.0, 420.0)
            .build();
        OPENING.store(false, Ordering::Release);
        if let Err(e) = window {
            eprintln!("could not open the settings: {e}");
        }
    });
}

#[tauri::command]
pub fn page(app: State<'_, Arc<App>>) -> Page {
    let (settings, track) = (app.settings(), app.track());
    Page {
        song: track.as_ref().map(label),
        song_delay: settings.song_delay(track.as_ref()),
        black_screen: black::is_on(),
        displays: overlay::displays(&app.config()),
        styles: STYLES.to_vec(),
        modes: MODES.to_vec(),
        settings,
    }
}

#[tauri::command]
pub fn fonts() -> Vec<String> {
    overlay::font_families().unwrap_or_else(|e| {
        eprintln!("could not list the fonts: {e}");
        Vec::new()
    })
}

/// Changes one setting by its name in the settings file.
#[tauri::command]
pub fn set(
    name: &str,
    value: Value,
    app: State<'_, Arc<App>>,
    tray: State<'_, Tray>,
) -> Result<(), String> {
    let mut result = Ok(());
    app.change(|settings, _| result = settings.set(name, value));
    tray.refresh(&app);
    result
}

/// Shows lyrics later by some tenths of a second, for every song or the one that is playing.
/// 0 goes back to normal.
#[tauri::command]
pub fn shift(tenths: i32, every_song: bool, app: State<'_, Arc<App>>, tray: State<'_, Tray>) {
    let shifted = |delay: i32| if tenths == 0 { 0 } else { delay + tenths };
    app.change(|settings, track| {
        if every_song {
            settings.delay = shifted(settings.delay);
        } else {
            settings.set_song_delay(track, shifted);
        }
    });
    tray.refresh(&app);
}

#[tauri::command]
pub fn show_black_screen(app: State<'_, Arc<App>>, tray: State<'_, Tray>) {
    tray.show_black_screen(&app);
}
