#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod event;
mod lyrics;
mod media;
mod overlay;
mod palette;
mod panel;
mod settings;
mod sources;
mod tray;

use std::sync::Arc;

use tauri::{Manager, RunEvent};

fn main() {
    tauri::Builder::default()
        .setup(|tauri| {
            let paths = tauri.path();
            let app = Arc::new(app::App::start(
                &paths.app_config_dir()?,
                &paths.app_cache_dir()?,
            )?);
            let tray = tray::Tray::new(tauri.handle(), app.clone())?;
            tauri.manage(app.clone());
            tauri.manage(tray.clone());
            media::spawn(move |event| {
                let new_track = matches!(event, media::Event::Track(_));
                app.handle(event);
                if new_track {
                    tray.refresh(&app);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            panel::page,
            panel::fonts,
            panel::set,
            panel::shift
        ])
        .build(tauri::generate_context!())
        .expect("failed to start Afterglow")
        .run(|_, event| {
            // Without a code, it is only the settings window that was closed.
            if let RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                api.prevent_exit();
            }
        });
}
