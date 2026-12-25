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

use std::{sync::Arc, thread};

use tauri::{Manager, RunEvent};
use windows::Win32::Foundation::E_ACCESSDENIED;

use event::Event;

fn main() {
    let context = tauri::generate_context!();
    let (opened_again, is_first) = match Event::shared(&context.config().identifier) {
        Ok(shared) => shared,
        // Afterglow is running as administrator, so we can't reach it.
        Err(e) if e.code() == E_ACCESSDENIED => return,
        Err(e) => panic!("failed to start Afterglow: {e}"),
    };
    if !is_first {
        // Afterglow is already running. That copy opens its settings instead.
        opened_again.set();
        return;
    }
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
            let handle = tauri.handle().clone();
            if app.is_first_start() {
                // The tray icon alone is easy to miss.
                panel::open(&handle);
            }
            thread::spawn(move || {
                loop {
                    opened_again.wait();
                    panel::open(&handle);
                }
            });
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
            panel::shift,
            panel::show_black_screen
        ])
        .build(context)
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
