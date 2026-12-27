# Afterglow

A quiet Windows tray app that lights the screen edges and shows synced lyrics for whatever music player is running.

## Install

Run `Afterglow_1.2.1_x64-setup.exe` (Windows 10 or 11, 64-bit; no administrator rights needed). Afterglow starts, opens its settings, and waits for music. Later, its icon next to the clock opens the menu.

The installer isn't signed, so Windows may warn about an unknown publisher: **More info**, then **Run anyway**. Where Windows 11's Smart App Control is on, it blocks unsigned installers altogether.

The settings window needs Microsoft's WebView2, which Windows 11 has. If it is missing, the installer downloads it.

## Develop

Needs Rust (stable, MSVC) and the Visual Studio C++ build tools.

```powershell
cargo run --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml
cargo test --manifest-path src-tauri/Cargo.toml -- --ignored   # also asks the real lyrics server, and draws every style into target/previews
```

To build the installer into `src-tauri/target/release/bundle/nsis/` (needs Node.js; downloads Tauri's build tool and NSIS the first time):

```powershell
cd src-tauri
npx @tauri-apps/cli@2 build
```

After changing dependencies, run `python src-tauri/licenses.py`. It collects the notices that their licenses ask us to pass on, and the installer adds them as `licenses.txt`.

## Design

- **Music only.** Any app in Windows' media controls counts, except known browsers and video apps (`sources.rs`). YouTube Music installed as an app from a browser counts; browser tabs never do. Windows' own "music or video" label can't be trusted: browsers label everything as music.
- **Native overlay.** Edge glow and lyrics are drawn in Rust with Direct3D and Direct2D, in one click-through window per monitor. No browser engine runs during normal use.
- **Lyrics from [LRCLIB](https://lrclib.net).** Each new song's title, artist, album and length are sent there. Lyrics that are found are saved on this PC, so that song isn't asked for again; without a match, it is asked for again after a restart. Many songs have word timing; for the rest, word times are estimated from line timing. Some uploads have a dash in place of every explicit word; `gaps.rs` puts those words back from the full text in the same file.
- **Styles draw from the song position alone** (`overlay/lyrics/`), so seeking or changing the delay can't leave an animation out of step. A new style is one file plus an entry in `Style` and the tray menu.
- **Dots move themselves.** Record and Magnetic Rose are thousands of dots (`dots.rs`, shapes in `shapes.rs`). Each dot only knows where it lives, which word it joins and when; the graphics card works out the rest from the song position.
- **Two ways to draw words.** `ink.rs` (Direct2D) draws flat text and shapes. `stage.rs` draws words as bendable grids on the graphics card, for styles that turn them in 3D or look through a lens. Direct2D still draws each word once, into the picture that both use.
- **Verci-like motion.** The big-word styles follow what Verci's styles look like from the outside; the code and drawings are our own. `stack.rs` holds the shared timing: a word appears 0.1 s early, lands in about 0.12 s, and the one before it dims at once.
- **Pictures that grow.** `scene.rs` has what Constellation, Branches and Web share: which lines belong to one picture, and words that shrink to a memory once they are sung. Their thin lines are drawn with Direct2D, below the words.
- **Icons beside words.** `icons.rs` lists which English words get one and finds other forms of them ("stars", "dancing"). The icons are [Phosphor](https://phosphoricons.com) (MIT, `src-tauri/fonts/`), built into the program. Typing an icon's name in that font draws it.
- **Pill.** One line beside the album cover, at the top center (`pill.rs`). It is as wide as the words so far and never wraps: a line that is wider than the screen shrinks instead. Every word pushes the pill a bit wider, softly and shortly before it is sung; these pushes overlap, so the pill flows. Its words move like Butter's, without the icons. While the black screen is on, the pill moves below the clock.
- **Two delays.** "All songs" is for slow speakers such as Bluetooth and also holds back the beat; "this song" fixes mistimed lyrics.
- **Black screen.** One black window over all monitors with the time and date, below the glow and the lyrics (`black.rs`). It works without music, too. It draws once a minute with GDI and moves a bit each time, so it doesn't burn in. A click, a key or switching to another app ends it; volume and media keys don't. It isn't remembered: nobody wants to start their PC into a black screen.
- **One copy at a time.** Starting Afterglow again opens the settings of the copy that is running (a named event, `event.rs`). The first start opens them too, because Windows hides new tray icons.
- **No playback controls.** Afterglow shows music, it doesn't control it. The player and the media keys already do.
- **WebView2 on demand.** Settings load when opened and are gone when closed. The page is plain HTML, CSS and JavaScript in `ui/`, with no build step. It changes one setting at a time by its name in the settings file (`panel.rs`), and the overlay gets all of them as one `Config`.
- **Beats from the bass.** The app listens to the PC's own sound output (WASAPI loopback, never the microphone), looks only at 42 to 167 Hz, and treats sudden rises as beats. Nothing is recorded. Any app's sound counts, not just the music player's.
- **Never present a surface that isn't ready.** It keeps a CPU core spinning. `Screen::wait` waits for all surfaces of a window, and each one remembers that it is ready until it is drawn.
- **Pacing.** Laptops with variable refresh composite unevenly (6 to 16 ms measured on a 165 Hz one). Lyrics draw on every tick and animate by time, so positions stay right. That time is read after waiting for the tick; read before, motion was off by 4 ms in half of the frames and by 15 ms in some. A longer frame queue only added frames that were never shown.
- **Idle means idle.** Paused, locked, display asleep or everything off: no audio capture, no rendering. After 20 seconds of that, the overlay windows and everything on the graphics card are let go as well, so the card can sleep.

## Player quirks (seen live)

- **Apple Music, position:** reports whole seconds only, about once a second. Word-synced lyrics need the app's own clock, nudged toward these reports.
- **Apple Music, metadata:** sends "Artist — Album" as the artist, and shows messages like "Connecting…" as a song title with no artist.

- **YouTube Music as an installed app:** works, and reports itself as `music.youtube.com-…!App` from Edge and as `Chrome._crx_cinhi…` or `Brave._crx_cinhi…` from other Chromium browsers. It often sends no album name.

## Files it keeps

- `%APPDATA%\com.afterglow.desktop\settings.json`: choices and timing fixes
- `%LOCALAPPDATA%\com.afterglow.desktop\lyrics\`: saved lyrics, safe to delete

## Stages

- [x] 1: project, tray icon, media listener, music-only filter
- [x] 2: click-through overlay, edge glow, album colors
- [x] 3: beat detection from system audio
- [x] 4a: LRCLIB lyrics, sync nudge, Kinetic, Typewriter and Minimal Glass styles
- [x] 4b: Constellation and Floating Wall styles
- [x] 4c: word drawing on the graphics card, Ship (replaces Kinetic) and Fisheye styles
- [x] 4d: word icons, Visual, Fisheye Visual, Butter, Slot Machine and Silk styles
- [x] 4e: Wall and Constellation redone, Branches, Web, Codestyle (replaces Typewriter) and Codestyle Visual
- [x] 4f: Native Design, Record and Magnetic Rose styles
- [x] 5a: settings window, monitor picker, idle optimizations
- [x] 5b: installer, one copy at a time, first start (instead of the Now Playing card)
- [x] 6: black screen with date and time
- [x] 7: Pill style with the album cover
