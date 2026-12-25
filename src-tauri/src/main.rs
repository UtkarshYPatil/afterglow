#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod event;
mod lyrics;
mod media;
mod overlay;
mod palette;
mod settings;
mod sources;
mod tray;

use std::sync::Arc;

use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .setup(|tauri| {
            let paths = tauri.path();
            let app = Arc::new(app::App::start(
                &paths.app_config_dir()?,
                &paths.app_cache_dir()?,
            )?);
            let tray = tray::Tray::new(tauri.handle(), app.clone())?;
            media::spawn(move |event| {
                let new_track = matches!(event, media::Event::Track(_));
                app.handle(event);
                if new_track {
                    tray.refresh(&app);
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to start Afterglow");
}
