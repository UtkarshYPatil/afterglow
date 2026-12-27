//! Finds lyrics on lrclib.net, a free community library.

use std::{cmp::Reverse, error::Error, sync::mpsc, time::Duration};

use serde::{Deserialize, Serialize};
use windows::{
    Foundation::Uri,
    Web::Http::{HttpClient, HttpStatusCode},
    core::{HSTRING, RuntimeType},
};
use windows_future::{AsyncOperationWithProgressCompletedHandler, IAsyncOperationWithProgress};

use super::{Lyrics, gaps, parse};
use crate::media::Track;

const SERVER: &str = "https://lrclib.net/api";
const USER_AGENT: &str = concat!("Afterglow/", env!("CARGO_PKG_VERSION"));
/// Answers normally take about a second.
const TIMEOUT: Duration = Duration::from_secs(8);
/// Other recordings of a song differ in length; words timed for one don't fit another.
const MAX_LENGTH_DIFFERENCE: f64 = 2.0;
/// Far more than any real song needs, even for a page of search results.
const MAX_RESPONSE_CHARS: usize = 8 * 1024 * 1024;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    duration: Option<f64>,
    #[serde(default)]
    has_word_sync: bool,
    synced_lyrics: Option<String>,
    lyricsfile: Option<String>,
}

impl Record {
    fn has_timing(&self) -> bool {
        self.has_word_sync || self.synced_lyrics.as_ref().is_some_and(|l| !l.is_empty())
    }

    pub fn lyrics(&self) -> Option<Lyrics> {
        let by_word = self.lyricsfile.as_deref().filter(|_| self.has_word_sync);
        let lyrics = by_word
            .and_then(parse::lyricsfile)
            .or_else(|| parse::lrc(self.synced_lyrics.as_deref()?))?;
        let Some(text) = self.lyricsfile.as_deref().and_then(parse::plain_text) else {
            return Some(lyrics);
        };
        let mut lines = lyrics.lines;
        gaps::fill(&mut lines, &text);
        parse::finish(lines)
    }
}

pub struct Found {
    pub record: Record,
    /// Whether a later search could not find anything better.
    pub is_final: bool,
}

/// None if the library has no timed lyrics for this recording.
pub fn find(track: &Track, duration: f64) -> Result<Option<Found>> {
    let found =
        |record: Option<Record>, is_final| Ok(record.map(|record| Found { record, is_final }));
    let exact = get(
        "get",
        &[
            ("artist_name", &track.artist),
            ("track_name", &track.title),
            ("album_name", &track.album),
            ("duration", &format!("{duration:.0}")),
        ],
    )?;
    let exact: Option<Record> = exact.map(|body| serde_json::from_str(&body)).transpose()?;
    if exact.as_ref().is_some_and(|r| r.has_word_sync) {
        return found(exact, true);
    }
    // Another upload of the same recording may have word timing, or be the only match.
    let query = [
        ("track_name", simple_title(&track.title)),
        ("artist_name", first_artist(&track.artist)),
    ];
    let similar = get("search", &query).and_then(|body| {
        Ok(body
            .map(|b| serde_json::from_str::<Vec<Record>>(&b))
            .transpose()?)
    });
    let similar = match similar {
        Ok(records) => records.unwrap_or_default(),
        // Line timing now beats word timing maybe later.
        Err(_) if exact.as_ref().is_some_and(Record::has_timing) => return found(exact, false),
        Err(e) => return Err(e),
    };
    found(best(exact.into_iter().chain(similar), duration), true)
}

/// Prefers word timing, then the closest length.
fn best(records: impl Iterator<Item = Record>, duration: f64) -> Option<Record> {
    let difference = |r: &Record| r.duration.map_or(f64::INFINITY, |d| (d - duration).abs());
    records
        .filter(|r| r.has_timing() && difference(r) <= MAX_LENGTH_DIFFERENCE)
        .max_by_key(|r| (r.has_word_sync, Reverse((difference(r) * 1000.0) as u64)))
}

/// "Song (feat. Someone) - Remastered" is usually filed under "Song".
fn simple_title(title: &str) -> &str {
    let end = [" (", " [", " - "]
        .iter()
        .filter_map(|mark| title.find(mark))
        .min();
    end.filter(|end| *end > 0)
        .map_or(title, |end| &title[..end])
}

fn first_artist(artist: &str) -> &str {
    // Has the same length, so places in it are places in the original, too.
    let lowercase = artist.to_ascii_lowercase();
    let end = [",", "&", " feat.", " feat ", " ft.", " ft "]
        .iter()
        .filter_map(|mark| lowercase.find(mark))
        .min();
    Some(artist[..end.unwrap_or(artist.len())].trim())
        .filter(|a| !a.is_empty())
        .unwrap_or(artist)
}

/// None means "not found".
fn get(path: &str, query: &[(&str, &str)]) -> Result<Option<String>> {
    let mut url = format!("{SERVER}/{path}");
    for (i, (name, value)) in query.iter().enumerate() {
        let value = Uri::EscapeComponent(&HSTRING::from(*value))?;
        url += &format!("{}{name}={value}", if i == 0 { '?' } else { '&' });
    }
    let client = HttpClient::new()?;
    client
        .DefaultRequestHeaders()?
        .UserAgent()?
        .TryParseAdd(&USER_AGENT.into())?;
    let response = finish(client.GetAsync(&Uri::CreateUri(&url.into())?)?)?;
    let status = response.StatusCode()?;
    if status == HttpStatusCode::NotFound {
        return Ok(None);
    }
    if status != HttpStatusCode::Ok {
        return Err(format!("lrclib.net answered with status {}", status.0).into());
    }
    let body = finish(response.Content()?.ReadAsStringAsync()?)?;
    if body.len() > MAX_RESPONSE_CHARS {
        return Err("lrclib.net sent far too much data".into());
    }
    Ok(Some(body.to_string()))
}

/// Waits for a web request, but not forever: a stuck connection is better retried.
fn finish<T, P>(operation: IAsyncOperationWithProgress<T, P>) -> Result<T>
where
    T: RuntimeType + 'static,
    P: RuntimeType + 'static,
{
    let (done, finished) = mpsc::channel();
    operation.SetCompleted(&AsyncOperationWithProgressCompletedHandler::new(
        move |_, _| {
            // Fails only after we stopped waiting.
            let _ = done.send(());
            Ok(())
        },
    ))?;
    if finished.recv_timeout(TIMEOUT).is_err() {
        operation.Cancel()?;
        return Err("lrclib.net took too long to answer".into());
    }
    Ok(operation.GetResults()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(duration: f64, by_word: bool) -> Record {
        Record {
            duration: Some(duration),
            has_word_sync: by_word,
            synced_lyrics: Some("[00:01.00]Hello there".into()),
            lyricsfile: None,
        }
    }

    #[test]
    fn prefers_word_timing_then_the_closest_length() {
        let pick = |list: Vec<Record>| {
            best(list.into_iter(), 200.0).map(|r| (r.duration.unwrap(), r.has_word_sync))
        };
        assert_eq!(
            pick(vec![record(200.0, false), record(201.5, true)]),
            Some((201.5, true))
        );
        assert_eq!(
            pick(vec![record(198.5, true), record(200.4, true)]),
            Some((200.4, true))
        );
        assert_eq!(
            pick(vec![record(180.0, true)]),
            None,
            "a different recording"
        );
        assert_eq!(
            pick(vec![Record {
                synced_lyrics: None,
                ..record(200.0, false)
            }]),
            None
        );
    }

    #[test]
    fn simplifies_titles_and_artists_for_searching() {
        assert_eq!(simple_title("Song (feat. Someone)"), "Song");
        assert_eq!(simple_title("Song - Remastered 2011"), "Song");
        assert_eq!(simple_title("Song"), "Song");
        assert_eq!(simple_title(" (Intro)"), " (Intro)");
        assert_eq!(first_artist("The Weeknd & Anitta"), "The Weeknd");
        assert_eq!(first_artist("Solo"), "Solo");
        assert_eq!(first_artist("Beyoncé Feat. Someone"), "Beyoncé");
        assert_eq!(first_artist("Someone ft. Other, Third"), "Someone");
        assert_eq!(first_artist("Left Feature"), "Left Feature");
        assert_eq!(first_artist("& Sons"), "& Sons");
    }

    #[test]
    fn falls_back_to_line_timing_when_word_timing_is_broken() {
        let broken = Record {
            lyricsfile: Some("lines: 5".into()),
            ..record(200.0, true)
        };
        assert_eq!(broken.lyrics().unwrap().lines[0].words.len(), 2);
    }

    #[test]
    fn puts_censored_words_back_with_and_without_word_timing() {
        let file = "lines:\n- text: What the -\n  start_ms: 1000\n  words:\n  - text: 'What '\n    start_ms: 1000\n  - text: the -\n    start_ms: 1500\nplain: |-\n  What the hell\n  Oh damn";
        for by_word in [true, false] {
            let record = Record {
                synced_lyrics: Some("[00:01.00]What the -\n[00:03.00]Oh -".into()),
                lyricsfile: Some(file.into()),
                ..record(200.0, by_word)
            };
            let lines = record.lyrics().unwrap().lines;
            let last_words = lines.iter().map(|l| l.words.last().unwrap().text.as_str());
            let expected: &[&str] = if by_word {
                &["the hell"]
            } else {
                &["hell", "damn"]
            };
            assert_eq!(last_words.collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn understands_the_servers_answers() {
        let json = r#"{"id":1,"trackName":"T","duration":200.0,"instrumental":false,"hasWordSync":false,"plainLyrics":null,"syncedLyrics":"[00:01.00]Hi","lyricsfile":null}"#;
        let record: Record = serde_json::from_str(json).unwrap();
        assert!(record.has_timing() && record.lyrics().is_some());
    }
}
