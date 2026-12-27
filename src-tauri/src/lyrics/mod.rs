//! Timed lyrics: finding them, storing them, and knowing where in the song we are.

mod clock;
mod gaps;
mod lrclib;
mod parse;

use std::{
    collections::HashSet,
    error::Error,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

use crate::media::Track;
pub use clock::SongClock;
pub use parse::is_unspaced;

/// A new song's details arrive in pieces; wait for them to settle before asking.
const SETTLE_TIME: Duration = Duration::from_millis(400);
const RETRY_DELAY: Duration = Duration::from_secs(5);
const MAX_ATTEMPTS: u32 = 3;
/// Players round song lengths differently.
const SAME_LENGTH: f64 = 1.0;

#[derive(Debug)]
pub struct Lyrics {
    /// In order of start time; never empty.
    pub lines: Vec<Line>,
}

/// Times are in seconds from the start of the song.
#[derive(Debug)]
pub struct Line {
    pub start: f32,
    pub end: f32,
    /// In order of start time; never empty.
    pub words: Vec<Word>,
}

#[derive(Debug)]
pub struct Word {
    pub text: String,
    pub start: f32,
    pub end: f32,
    /// False between syllables of one word, and in scripts written without spaces.
    pub space_after: bool,
}

#[derive(Clone)]
struct Request {
    track: Track,
    duration: f64,
}

impl Request {
    fn matches(&self, track: &Track, duration: f64) -> bool {
        self.track == *track && (self.duration - duration).abs() <= SAME_LENGTH
    }
}

type Wanted = Arc<Mutex<Option<Request>>>;

/// Looks up lyrics in the background.
pub struct Lookup {
    wanted: Wanted,
    wake: Sender<()>,
}

impl Lookup {
    /// Calls `on_found` only while its song is still the one asked for.
    pub fn start(cache: PathBuf, on_found: impl Fn(Arc<Lyrics>) + Send + 'static) -> Self {
        let wanted = Wanted::default();
        let (wake, woken) = mpsc::channel();
        let for_thread = wanted.clone();
        thread::spawn(move || work(&for_thread, &woken, &cache, on_found));
        Self { wanted, wake }
    }

    /// Returns false if this recording was already asked for.
    pub fn find(&self, track: &Track, duration: f64) -> bool {
        let mut wanted = lock(&self.wanted);
        if wanted.as_ref().is_some_and(|w| w.matches(track, duration)) {
            return false;
        }
        *wanted = Some(Request {
            track: track.clone(),
            duration,
        });
        // Fails only if the thread is gone, and then there are simply no lyrics.
        let _ = self.wake.send(());
        true
    }

    pub fn forget(&self) {
        *lock(&self.wanted) = None;
    }
}

fn lock(wanted: &Wanted) -> std::sync::MutexGuard<'_, Option<Request>> {
    wanted.lock().unwrap_or_else(PoisonError::into_inner)
}

fn work(wanted: &Wanted, woken: &Receiver<()>, cache: &Path, on_found: impl Fn(Arc<Lyrics>)) {
    let mut known_missing = HashSet::new();
    let mut attempts = 0;
    loop {
        if attempts == 0 {
            if woken.recv().is_err() {
                return;
            }
        } else {
            // Try again after a while, or at once if there is a new song.
            match woken.recv_timeout(RETRY_DELAY) {
                Ok(()) => attempts = 0,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        thread::sleep(SETTLE_TIME);
        while woken.try_recv().is_ok() {}
        let Some(request) = lock(wanted).clone() else {
            attempts = 0;
            continue;
        };
        match look_up(&request, cache, &mut known_missing) {
            Ok(lyrics) => {
                attempts = 0;
                let wanted = lock(wanted);
                let still_wanted = wanted
                    .as_ref()
                    .is_some_and(|w| w.matches(&request.track, request.duration));
                if let Some(lyrics) = lyrics.filter(|_| still_wanted) {
                    on_found(Arc::new(lyrics));
                }
            }
            Err(e) => {
                eprintln!("could not look up lyrics: {e}");
                attempts = (attempts + 1) % MAX_ATTEMPTS;
            }
        }
    }
}

fn look_up(
    request: &Request,
    cache: &Path,
    known_missing: &mut HashSet<PathBuf>,
) -> Result<Option<Lyrics>, Box<dyn Error>> {
    let file = cache.join(file_name(request));
    let saved = fs::read_to_string(&file).ok();
    if let Some(record) = saved.and_then(|text| serde_json::from_str::<lrclib::Record>(&text).ok())
    {
        return Ok(record.lyrics());
    }
    if known_missing.contains(&file) {
        return Ok(None);
    }
    let Some(record) = lrclib::find(&request.track, request.duration)? else {
        known_missing.insert(file);
        return Ok(None);
    };
    // shortcut: saved lyrics are never cleaned up (~30 KB a song), add a limit if that matters.
    let saved =
        fs::create_dir_all(cache).and_then(|()| fs::write(&file, serde_json::to_string(&record)?));
    if let Err(e) = saved {
        eprintln!("could not save lyrics for next time: {e}");
    }
    Ok(record.lyrics())
}

/// A stable name for a song, safe on any file system (64-bit FNV-1a hash).
fn file_name(request: &Request) -> String {
    let Track {
        title,
        artist,
        album,
        ..
    } = &request.track;
    let key = format!("{artist}\n{title}\n{album}\n{:.0}", request.duration);
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(title: &str, duration: f64) -> Request {
        let track = Track {
            app: "player".into(),
            title: title.into(),
            artist: "Artist".into(),
            album: "Album".into(),
        };
        Request { track, duration }
    }

    #[test]
    fn file_names_are_stable_and_distinct() {
        assert_eq!(
            file_name(&request("Song", 200.0)),
            file_name(&request("Song", 200.3))
        );
        assert_ne!(
            file_name(&request("Song", 200.0)),
            file_name(&request("Song", 230.0))
        );
        assert_ne!(
            file_name(&request("Song", 200.0)),
            file_name(&request("Other", 200.0))
        );
    }

    /// Needs the internet: cargo test -- --ignored
    #[test]
    #[ignore = "uses the network"]
    fn finds_real_lyrics_and_reuses_them_offline() {
        let cache = std::env::temp_dir().join(format!("afterglow-test-{}", std::process::id()));
        let track = Track {
            app: String::new(),
            title: "Blinding Lights".into(),
            artist: "The Weeknd".into(),
            album: "After Hours".into(),
        };
        let request = Request {
            track,
            duration: 200.0,
        };
        let first = look_up(&request, &cache, &mut HashSet::new())
            .unwrap()
            .unwrap();
        assert!(first.lines.len() > 20 && first.lines[0].words.len() > 2);
        assert!(cache.join(file_name(&request)).exists());
        let again = look_up(&request, &cache, &mut HashSet::new())
            .unwrap()
            .unwrap();
        assert_eq!(first.lines.len(), again.lines.len());
        fs::remove_dir_all(cache).unwrap();
    }
}
