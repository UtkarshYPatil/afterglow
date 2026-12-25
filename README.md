# Afterglow (working title)

A quiet Windows tray app that lights the screen edges and shows synced lyrics for whatever music player is running.

## Run

Needs Rust (stable, MSVC) and the Visual Studio C++ build tools.

```powershell
cargo run --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
```

## Design

- **Music only.** Any app in Windows' media controls counts, except known browsers and video apps (`sources.rs`). Windows' own "music or video" label can't be trusted: browsers label everything as music.
- **Native overlay.** Edge glow and lyrics are drawn in Rust with Direct3D and Direct2D, in one click-through window per monitor. No browser engine runs during normal use.
- **WebView2 on demand.** Settings and the Now Playing card load when opened and unload when closed.
- **Beats from the bass.** The app listens to the PC's own sound output (WASAPI loopback, never the microphone), looks only at 42 to 167 Hz, and treats sudden rises as beats. Nothing is recorded. Any app's sound counts, not just the music player's.
- **Idle means idle.** Paused, locked, display asleep or glow off: no audio capture, no rendering.

## Player quirks (seen live)

- **Apple Music, position:** reports whole seconds only, about once a second. Word-synced lyrics need the app's own clock, nudged toward these reports.
- **Apple Music, seeking:** not offered through Windows' media controls. The ±15s buttons need another way, such as UI Automation on its progress slider.
- **Apple Music, metadata:** sends "Artist — Album" as the artist, and shows messages like "Connecting…" as a song title with no artist.

## Stages

- [x] 1: project, tray icon, media listener, music-only filter
- [x] 2: click-through overlay, edge glow, album colors
- [x] 3: beat detection from system audio
- [ ] 4a: LRCLIB lyrics, sync nudge, Kinetic, Typewriter and Minimal Glass styles
- [ ] 4b: Constellation and Floating Wall styles
- [ ] 5a: settings, monitor picker, idle optimizations
- [ ] 5b: Now Playing card and cover styles
