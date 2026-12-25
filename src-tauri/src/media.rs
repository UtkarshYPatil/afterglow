//! Follows the active music player through Windows' media controls (SMTC).

use std::{
    sync::mpsc::{self, Sender},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use windows::{
    Foundation::{IReference, TimeSpan, TypedEventHandler},
    Media::{
        Control::{
            GlobalSystemMediaTransportControlsSession as Session,
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
        },
        MediaPlaybackType,
    },
    Storage::Streams::{DataReader, IRandomAccessStreamReference},
    core::{Result, RuntimeType},
};

use crate::sources::is_music;

const RETRY_DELAY: Duration = Duration::from_secs(5);
/// Covers are normally under 1 MB; anything this large is not worth decoding.
const MAX_ART_BYTES: u64 = 16 * 1024 * 1024;
/// Older snapshots mean the player never set a real timestamp.
const MAX_SNAPSHOT_AGE: f64 = 24.0 * 60.0 * 60.0;
/// How soon after a song starts its title and timeline should both have arrived, in seconds.
const SONG_START_WINDOW: f64 = 3.0;
const TICKS_PER_SECOND: f64 = 10_000_000.0;
/// Seconds between the Windows epoch (1601) and the Unix epoch (1970).
const WINDOWS_TO_UNIX_SECONDS: f64 = 11_644_473_600.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub album: String,
}

/// Playback state; `position` is correct at the moment the event is sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Clock {
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub rate: f64,
    pub can_seek: bool,
    /// The player reports whole seconds only.
    pub coarse: bool,
}

pub enum Event {
    Track(Option<Track>),
    /// Encoded cover image (JPEG or PNG).
    Art(Option<Vec<u8>>),
    Clock(Clock),
}

#[derive(Clone, Copy, PartialEq)]
enum Wake {
    Sessions,
    Metadata,
    Playback,
}

/// Runs for the life of the app, retrying if Windows' media controls aren't ready yet.
pub fn spawn(mut on_event: impl FnMut(Event) + Send + 'static) {
    thread::spawn(move || {
        loop {
            if let Err(e) = follow(&mut on_event) {
                eprintln!("media controls unavailable, retrying: {e}");
            }
            on_event(Event::Track(None));
            on_event(Event::Art(None));
            thread::sleep(RETRY_DELAY);
        }
    });
}

fn follow(on_event: &mut impl FnMut(Event)) -> Result<()> {
    let manager = Manager::RequestAsync()?.join()?;
    let (tx, rx) = mpsc::channel();
    manager.SessionsChanged(&notify(&tx, Wake::Sessions))?;
    manager.CurrentSessionChanged(&notify(&tx, Wake::Playback))?;

    let mut watched = Vec::new();
    let mut shown = Shown::default();
    let mut wakes = vec![Wake::Sessions];
    loop {
        if wakes.contains(&Wake::Sessions) {
            watched = watch_all(&manager, &tx)?;
        }
        shown.metadata_stale |= wakes.iter().any(|w| *w != Wake::Playback);
        // Windows reports "no current session" as an error.
        let current = manager
            .GetCurrentSession()
            .and_then(|s| s.SourceAppUserModelId())
            .ok();
        shown.update(
            &watched,
            current.map(|id| id.to_string()).as_deref(),
            on_event,
        );

        // Players send bursts of events; handle each burst once.
        let Ok(first) = rx.recv() else { return Ok(()) };
        wakes = std::iter::once(first).chain(rx.try_iter()).collect();
    }
}

fn notify<S, A>(tx: &Sender<Wake>, wake: Wake) -> TypedEventHandler<S, A>
where
    S: RuntimeType + 'static,
    A: RuntimeType + 'static,
{
    let tx = tx.clone();
    TypedEventHandler::new(move |_, _| {
        // Fails only while reconnecting, when the event no longer matters.
        let _ = tx.send(wake);
        Ok(())
    })
}

/// A media session with our event handlers attached; detaches them when dropped.
struct Watched {
    session: Session,
    app: String,
    tokens: [i64; 3],
}

fn watch_all(manager: &Manager, tx: &Sender<Wake>) -> Result<Vec<Watched>> {
    let sessions = manager.GetSessions()?;
    // A player can close between listing and attaching; skip it rather than fail.
    Ok(sessions
        .into_iter()
        .filter_map(|session| Watched::new(session, tx).ok())
        .collect())
}

impl Watched {
    fn new(session: Session, tx: &Sender<Wake>) -> Result<Self> {
        Ok(Self {
            app: session.SourceAppUserModelId()?.to_string(),
            tokens: [
                session.MediaPropertiesChanged(&notify(tx, Wake::Metadata))?,
                session.PlaybackInfoChanged(&notify(tx, Wake::Playback))?,
                session.TimelinePropertiesChanged(&notify(tx, Wake::Playback))?,
            ],
            session,
        })
    }

    /// None if this isn't music, or the player is closing and can't be read.
    fn candidate(&self, index: usize, current: Option<&str>) -> Option<Candidate> {
        let info = self.session.GetPlaybackInfo().ok()?;
        is_music(&self.app, is_video(info.PlaybackType())).then(|| Candidate {
            index,
            app: self.app.clone(),
            playing: info.PlaybackStatus() == Ok(Status::Playing),
            current: current == Some(&self.app),
        })
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        // Errors here mean the player already closed.
        let _ = self.session.RemoveMediaPropertiesChanged(self.tokens[0]);
        let _ = self.session.RemovePlaybackInfoChanged(self.tokens[1]);
        let _ = self.session.RemoveTimelinePropertiesChanged(self.tokens[2]);
    }
}

struct Candidate {
    index: usize,
    app: String,
    playing: bool,
    current: bool,
}

/// Picks which music session to follow: playing first, then Windows' current one, then the last followed.
fn choose<'a>(candidates: &'a [Candidate], previous: Option<&str>) -> Option<&'a Candidate> {
    candidates
        .iter()
        .max_by_key(|c| (c.playing, c.current, previous == Some(&c.app)))
}

/// The last clock sent, and when.
struct Sent {
    timing: Timing,
    position: f64,
    at: f64,
}

impl Sent {
    /// Players may announce a song before or after its timeline. Far into a song, the last
    /// position belongs to the old one, so count from zero until a new snapshot arrives.
    fn for_next_song(self, now: f64) -> Self {
        let t = &self.timing;
        let reached = position_now(self.position, now - self.at, t.playing, t.rate, t.duration);
        if reached <= SONG_START_WINDOW {
            return self;
        }
        Self {
            position: 0.0,
            at: now,
            ..self
        }
    }
}

/// What was last sent, so only changes are sent again.
#[derive(Default)]
struct Shown {
    app: Option<String>,
    track: Option<Track>,
    art: Option<Vec<u8>>,
    clock: Option<Sent>,
    metadata_stale: bool,
}

impl Shown {
    fn update(
        &mut self,
        watched: &[Watched],
        current: Option<&str>,
        on_event: &mut impl FnMut(Event),
    ) {
        let candidates: Vec<_> = watched
            .iter()
            .enumerate()
            .filter_map(|(i, w)| w.candidate(i, current))
            .collect();
        let Some(chosen) = choose(&candidates, self.app.as_deref()) else {
            self.set_metadata(None, None, on_event);
            *self = Self::default();
            return;
        };
        let session = &watched[chosen.index].session;
        if self.app.as_ref() != Some(&chosen.app) {
            self.app = Some(chosen.app.clone());
            self.clock = None;
            self.metadata_stale = true;
        }
        let mut new_song = false;
        let track_before = self.track.clone();
        if self.metadata_stale {
            match read_metadata(session, &chosen.app) {
                Ok((track, art)) => new_song = self.set_metadata(track, art, on_event),
                Err(e) => {
                    // Sending a position now would pair it with the previous track.
                    eprintln!("could not read track details: {e}");
                    return;
                }
            }
        }
        if self.track.is_none() {
            return;
        }
        let at = unix_now();
        if new_song {
            self.clock = self.clock.take().map(|last| last.for_next_song(at));
        }
        match Timing::read(session) {
            Ok(timing)
                // Whoever got a changed track, even just a late album name, starts over
                // and needs the position again.
                if self.track != track_before
                    || self.clock.as_ref().is_none_or(|last| last.timing != timing) =>
            {
                let position = timing.position(self.clock.as_ref(), at);
                on_event(Event::Clock(timing.clock(position)));
                self.clock = Some(Sent {
                    timing,
                    position,
                    at,
                });
            }
            Ok(_) => {}
            Err(e) => eprintln!("could not read playback position: {e}"),
        }
    }

    /// Returns whether a different song started.
    fn set_metadata(
        &mut self,
        track: Option<Track>,
        art: Option<Vec<u8>>,
        on_event: &mut impl FnMut(Event),
    ) -> bool {
        self.metadata_stale = false;
        let title = |t: &Option<Track>| t.as_ref().map(|t| t.title.clone());
        let new_song = title(&self.track) != title(&track);
        if self.track != track {
            on_event(Event::Track(track.clone()));
            self.track = track;
        }
        if self.art != art {
            on_event(Event::Art(art.clone()));
            self.art = art;
        }
        new_song
    }
}

/// The track is None while a player is open with nothing loaded, or has just switched to a video.
fn read_metadata(session: &Session, app: &str) -> Result<(Option<Track>, Option<Vec<u8>>)> {
    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let title = props.Title()?.to_string();
    // The title can arrive before the session itself is labeled as video.
    if title.is_empty() || is_video(props.PlaybackType()) {
        return Ok((None, None));
    }
    let (artist, album) = split_artist_album(
        app,
        props.Artist()?.to_string(),
        props.AlbumTitle()?.to_string(),
    );
    if is_placeholder(app, &artist) {
        return Ok((None, None));
    }
    // A missing cover is reported as an error.
    let art = props
        .Thumbnail()
        .ok()
        .and_then(|cover| match read_art(&cover) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("could not read album art: {e}");
                None
            }
        });
    Ok((
        Some(Track {
            app: app.into(),
            title,
            artist,
            album,
        }),
        art,
    ))
}

/// Players that set no label report it as an error.
fn is_video(label: Result<IReference<MediaPlaybackType>>) -> bool {
    label.and_then(|l| l.Value()) == Ok(MediaPlaybackType::Video)
}

fn read_art(cover: &IRandomAccessStreamReference) -> Result<Option<Vec<u8>>> {
    let stream = cover.OpenReadAsync()?.join()?;
    let size = stream.Size()?;
    if size == 0 || size > MAX_ART_BYTES {
        return Ok(None);
    }
    let reader = DataReader::CreateDataReader(&stream)?;
    let loaded = reader.LoadAsync(size as u32)?.join()?;
    let mut bytes = vec![0; loaded as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(Some(bytes))
}

fn is_apple_music(app: &str) -> bool {
    app.to_lowercase().contains("applemusic")
}

/// Apple Music shows messages like "Connecting…" as a title with no artist.
fn is_placeholder(app: &str, artist: &str) -> bool {
    is_apple_music(app) && artist.is_empty()
}

/// Apple Music sends "Artist — Album" as the artist; lyrics lookups need them apart.
fn split_artist_album(app: &str, artist: String, album: String) -> (String, String) {
    if is_apple_music(app)
        && let Some((name, record)) = artist.split_once(" — ")
        && !name.is_empty()
        && !record.is_empty()
        && (album.is_empty() || album == record)
    {
        return (name.into(), record.into());
    }
    (artist, album)
}

/// A playback snapshot. Players update it on changes, not continuously.
#[derive(PartialEq)]
struct Timing {
    playing: bool,
    snapshot: f64,
    /// Unix time the snapshot was taken.
    taken_at: f64,
    duration: f64,
    rate: f64,
    can_seek: bool,
}

impl Timing {
    fn read(session: &Session) -> Result<Self> {
        let info = session.GetPlaybackInfo()?;
        let timeline = session.GetTimelineProperties()?;
        let start = seconds(timeline.StartTime()?);
        let rate = info.PlaybackRate().and_then(|r| r.Value()).unwrap_or(1.0);
        Ok(Self {
            playing: info.PlaybackStatus()? == Status::Playing,
            snapshot: seconds(timeline.Position()?) - start,
            taken_at: timeline.LastUpdatedTime()?.UniversalTime as f64 / TICKS_PER_SECOND
                - WINDOWS_TO_UNIX_SECONDS,
            duration: seconds(timeline.EndTime()?) - start,
            // Some players report 0 while playing.
            rate: if rate > 0.0 { rate } else { 1.0 },
            can_seek: info.Controls()?.IsPlaybackPositionEnabled()?,
        })
    }

    /// Players often change play state before, or without, refreshing the snapshot.
    /// Until a new one arrives, continue from the last position sent.
    fn position(&self, last: Option<&Sent>, now: f64) -> f64 {
        let (from, since, playing, rate) = match last {
            Some(s) if (s.timing.snapshot, s.timing.taken_at) == (self.snapshot, self.taken_at) => {
                (s.position, s.at, s.timing.playing, s.timing.rate)
            }
            _ => (self.snapshot, self.taken_at, self.playing, self.rate),
        };
        position_now(from, now - since, playing, rate, self.duration)
    }

    fn clock(&self, position: f64) -> Clock {
        Clock {
            playing: self.playing,
            position,
            duration: self.duration,
            rate: self.rate,
            can_seek: self.can_seek,
            coarse: self.snapshot.fract() == 0.0,
        }
    }
}

/// Where the song is now, given a snapshot taken `age` seconds ago.
fn position_now(snapshot: f64, age: f64, playing: bool, rate: f64, duration: f64) -> f64 {
    let elapsed = if playing && (0.0..MAX_SNAPSHOT_AGE).contains(&age) {
        age * rate
    } else {
        0.0
    };
    let limit = if duration > 0.0 {
        duration
    } else {
        f64::INFINITY
    };
    (snapshot + elapsed).clamp(0.0, limit)
}

fn seconds(span: TimeSpan) -> f64 {
    span.Duration as f64 / TICKS_PER_SECOND
}

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    const APPLE: &str = "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App";

    fn split(app: &str, artist: &str, album: &str) -> (String, String) {
        split_artist_album(app, artist.into(), album.into())
    }

    fn pair(artist: &str, album: &str) -> (String, String) {
        (artist.into(), album.into())
    }

    #[test]
    fn splits_apple_music_artist_and_album() {
        assert_eq!(split(APPLE, "Artist — Album", ""), pair("Artist", "Album"));
        assert_eq!(
            split(APPLE, "Artist — Album", "Album"),
            pair("Artist", "Album")
        );
        assert_eq!(
            split(APPLE, "Artist — Album — Deluxe", ""),
            pair("Artist", "Album — Deluxe")
        );
    }

    #[test]
    fn ignores_apple_music_status_messages() {
        assert!(is_placeholder(APPLE, ""));
        assert!(!is_placeholder(APPLE, "Artist"));
        assert!(!is_placeholder("OtherPlayer.exe", ""));
    }

    #[test]
    fn leaves_other_artist_fields_alone() {
        assert_eq!(split(APPLE, "Artist", "Album"), pair("Artist", "Album"));
        assert_eq!(
            split(APPLE, "Artist — Alias", "Other"),
            pair("Artist — Alias", "Other")
        );
        assert_eq!(split(APPLE, " — Album", ""), pair(" — Album", ""));
        assert_eq!(
            split("Spotify.exe", "Artist — Alias", ""),
            pair("Artist — Alias", "")
        );
    }

    #[test]
    fn advances_position_only_while_playing() {
        assert_eq!(position_now(10.0, 2.5, true, 1.0, 200.0), 12.5);
        assert_eq!(position_now(10.0, 2.5, false, 1.0, 200.0), 10.0);
        assert_eq!(position_now(10.0, 2.0, true, 1.5, 200.0), 13.0);
    }

    #[test]
    fn keeps_position_inside_the_song() {
        assert_eq!(position_now(199.0, 60.0, true, 1.0, 200.0), 200.0);
        assert_eq!(position_now(10.0, -5.0, true, 1.0, 200.0), 10.0);
        // Players that never report a length must not be clamped to zero.
        assert_eq!(position_now(10.0, 2.0, true, 1.0, 0.0), 12.0);
    }

    #[test]
    fn ignores_a_timestamp_the_player_never_set() {
        // LastUpdatedTime of zero reads as an age of about 425 years.
        assert_eq!(position_now(10.0, 1.3e10, true, 1.0, 200.0), 10.0);
    }

    fn timing(playing: bool, snapshot: f64, taken_at: f64) -> Timing {
        Timing {
            playing,
            snapshot,
            taken_at,
            duration: 200.0,
            rate: 1.0,
            can_seek: true,
        }
    }

    fn sent(timing: Timing, position: f64, at: f64) -> Sent {
        Sent {
            timing,
            position,
            at,
        }
    }

    #[test]
    fn pausing_holds_position_when_the_player_sends_no_new_snapshot() {
        let last = sent(timing(true, 0.0, 1000.0), 0.0, 1000.0);
        assert_eq!(
            timing(false, 0.0, 1000.0).position(Some(&last), 1030.0),
            30.0
        );
    }

    #[test]
    fn resuming_does_not_count_the_time_spent_paused() {
        let last = sent(timing(false, 0.0, 1000.0), 30.0, 1030.0);
        assert_eq!(
            timing(true, 0.0, 1000.0).position(Some(&last), 1090.0),
            30.0
        );
    }

    #[test]
    fn a_new_snapshot_overrides_our_own_estimate() {
        let last = sent(timing(true, 0.0, 1000.0), 0.0, 1000.0);
        assert_eq!(
            timing(true, 60.0, 1030.0).position(Some(&last), 1031.0),
            61.0
        );
        assert_eq!(timing(true, 60.0, 1030.0).position(None, 1031.0), 61.0);
    }

    #[test]
    fn next_song_does_not_inherit_the_old_position() {
        let last = sent(timing(true, 90.0, 1000.0), 90.0, 1000.0).for_next_song(1010.0);
        assert_eq!(
            timing(true, 90.0, 1000.0).position(Some(&last), 1012.0),
            2.0
        );
        assert_eq!(timing(true, 0.0, 1010.0).position(Some(&last), 1012.0), 2.0);
    }

    #[test]
    fn next_song_keeps_its_timeline_when_that_arrived_first() {
        let last = sent(timing(true, 0.0, 1000.0), 0.0, 1000.0).for_next_song(1000.5);
        assert_eq!(timing(true, 0.0, 1000.0).position(Some(&last), 1002.0), 2.0);
    }

    fn candidate(app: &str, playing: bool, current: bool) -> Candidate {
        Candidate {
            index: 0,
            app: app.into(),
            playing,
            current,
        }
    }

    #[test]
    fn prefers_playing_music_over_the_current_paused_app() {
        let list = [
            candidate("paused", false, true),
            candidate("playing", true, false),
        ];
        assert_eq!(choose(&list, Some("paused")).unwrap().app, "playing");
    }

    #[test]
    fn stays_on_the_same_player_when_all_else_is_equal() {
        let list = [candidate("a", true, false), candidate("b", true, false)];
        assert_eq!(choose(&list, Some("a")).unwrap().app, "a");
        assert_eq!(choose(&list, Some("b")).unwrap().app, "b");
    }

    #[test]
    fn follows_nothing_without_music() {
        assert!(choose(&[], Some("a")).is_none());
    }
}
