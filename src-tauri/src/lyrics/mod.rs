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
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use crate::media::Track;
pub use clock::SongClock;
pub use parse::is_unspaced;

/// A new song's details arrive in pieces; wait for them to settle before asking.
const SETTLE_TIME: Duration = Duration::from_millis(400);
/// After a failure, such as without internet. Doubles each time, up to the longest.
const RETRY_DELAY: Duration = Duration::from_secs(5);
const LONGEST_RETRY_DELAY: Duration = Duration::from_secs(60);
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

/// Looks up lyrics in the background.
pub struct Lookup(Arc<Shared>);

struct Shared {
    /// What to look for now, with a number that no other request has.
    wanted: Mutex<(u64, Option<Request>)>,
    cache: PathBuf,
    known_missing: Mutex<HashSet<PathBuf>>,
    on_found: Box<dyn Fn(Arc<Lyrics>) + Send + Sync>,
}

impl Lookup {
    /// Calls `on_found` only while its song is still the one asked for.
    pub fn start(cache: PathBuf, on_found: impl Fn(Arc<Lyrics>) + Send + Sync + 'static) -> Self {
        Self(Arc::new(Shared {
            wanted: Mutex::default(),
            cache,
            known_missing: Mutex::default(),
            on_found: Box::new(on_found),
        }))
    }

    /// Returns false if this recording was already asked for.
    pub fn find(&self, track: &Track, duration: f64) -> bool {
        let mut wanted = lock(&self.0.wanted);
        if wanted
            .1
            .as_ref()
            .is_some_and(|w| w.matches(track, duration))
        {
            return false;
        }
        let request = Request {
            track: track.clone(),
            duration,
        };
        *wanted = (wanted.0 + 1, Some(request.clone()));
        let (shared, number) = (self.0.clone(), wanted.0);
        // One thread for each song: a slow answer must not hold up the next one.
        thread::spawn(move || shared.work(&request, number));
        true
    }

    pub fn forget(&self) {
        lock(&self.0.wanted).1 = None;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// Tries until it knows whether there are lyrics, or until they are no longer wanted.
    fn work(&self, request: &Request, number: u64) {
        let is_wanted = |wanted: &(u64, Option<Request>)| wanted.0 == number && wanted.1.is_some();
        thread::sleep(SETTLE_TIME);
        let mut delay = RETRY_DELAY;
        while is_wanted(&lock(&self.wanted)) {
            match look_up(request, &self.cache, &self.known_missing) {
                Ok(lyrics) => {
                    let wanted = lock(&self.wanted);
                    if let Some(lyrics) = lyrics.filter(|_| is_wanted(&wanted)) {
                        (self.on_found)(Arc::new(lyrics));
                    }
                    return;
                }
                Err(e) => eprintln!("could not look up lyrics: {e}"),
            }
            thread::sleep(delay);
            delay = (delay * 2).min(LONGEST_RETRY_DELAY);
        }
    }
}

fn look_up(
    request: &Request,
    cache: &Path,
    known_missing: &Mutex<HashSet<PathBuf>>,
) -> Result<Option<Lyrics>, Box<dyn Error>> {
    let file = cache.join(file_name(request));
    let saved = fs::read_to_string(&file).ok();
    if let Some(record) = saved.and_then(|text| serde_json::from_str::<lrclib::Record>(&text).ok())
    {
        return Ok(record.lyrics());
    }
    if lock(known_missing).contains(&file) {
        return Ok(None);
    }
    let Some(found) = lrclib::find(&request.track, request.duration)? else {
        lock(known_missing).insert(file);
        return Ok(None);
    };
    if found.is_final {
        // shortcut: saved lyrics are never cleaned up (~30 KB a song), add a limit if that matters.
        let saved = fs::create_dir_all(cache)
            .and_then(|()| fs::write(&file, serde_json::to_string(&found.record)?));
        if let Err(e) = saved {
            eprintln!("could not save lyrics for next time: {e}");
        }
    }
    Ok(found.record.lyrics())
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

    #[test]
    fn only_the_latest_song_is_answered() {
        let cache = std::env::temp_dir().join(format!("afterglow-queue-{}", std::process::id()));
        fs::create_dir_all(&cache).unwrap();
        let saved =
            |text: &str| format!(r#"{{"duration":200.0,"syncedLyrics":"[00:01.00]{text}"}}"#);
        for title in ["First", "Second"] {
            let file = cache.join(file_name(&request(title, 200.0)));
            fs::write(file, saved(title)).unwrap();
        }
        let (tell, told) = std::sync::mpsc::channel();
        let lookup = Lookup::start(cache.clone(), move |lyrics| {
            tell.send(lyrics.lines[0].words[0].text.clone()).unwrap();
        });
        // Skipped at once, so only the second one counts.
        assert!(lookup.find(&request("First", 200.0).track, 200.0));
        assert!(lookup.find(&request("Second", 200.0).track, 200.0));
        assert!(!lookup.find(&request("Second", 200.0).track, 200.4));
        let wait = Duration::from_secs(5);
        assert_eq!(told.recv_timeout(wait).unwrap(), "Second");
        // The same song again, as when it is repeated.
        lookup.forget();
        assert!(lookup.find(&request("First", 200.0).track, 200.0));
        assert_eq!(told.recv_timeout(wait).unwrap(), "First");
        assert!(told.recv_timeout(SETTLE_TIME * 2).is_err());
        fs::remove_dir_all(cache).unwrap();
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
        let first = look_up(&request, &cache, &Mutex::default())
            .unwrap()
            .unwrap();
        assert!(first.lines.len() > 20 && first.lines[0].words.len() > 2);
        assert!(cache.join(file_name(&request)).exists());
        let again = look_up(&request, &cache, &Mutex::default())
            .unwrap()
            .unwrap();
        assert_eq!(first.lines.len(), again.lines.len());
        fs::remove_dir_all(cache).unwrap();
    }
}
