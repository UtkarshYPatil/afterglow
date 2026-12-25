#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod event;
mod media;
mod overlay;
mod palette;
mod sources;
mod tray;

use media::Event;
use overlay::Overlay;
use tray::Tray;

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let overlay = Overlay::start()?;
            let tray = Tray::new(app.handle(), overlay.clone())?;
            media::spawn(move |event| handle(event, &overlay, &tray));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to start Afterglow");
}

fn handle(event: Event, overlay: &Overlay, tray: &Tray) {
    match event {
        Event::Track(track) => {
            match &track {
                Some(t) => println!(
                    "[track] {} | {} | {} | {}",
                    t.title, t.artist, t.album, t.app
                ),
                None => {
                    println!("[track] none");
                    overlay.set_playing(false);
                }
            }
            if let Err(e) = tray.show(track.as_ref()) {
                eprintln!("could not update the tray icon: {e}");
            }
        }
        Event::Art(art) => {
            let colors = match art.map(|bytes| palette::from_cover(&bytes)) {
                Some(Ok(colors)) => colors,
                Some(Err(e)) => {
                    eprintln!("could not read the album cover: {e}");
                    palette::DEFAULT
                }
                None => palette::DEFAULT,
            };
            println!("[glow]  {colors:.2?}");
            overlay.set_colors(colors);
        }
        Event::Clock(clock) => overlay.set_playing(clock.playing),
    }
}
