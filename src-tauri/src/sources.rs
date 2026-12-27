//! Decides which apps count as music players.

/// Apps that publish media sessions but play video or calls. Matched against the lowercase app ID.
/// Browsers must be listed: Chromium and Firefox label everything, even YouTube, as music.
const NOT_MUSIC: &[&str] = &[
    // Browsers
    "chrome",
    "chromium",
    "msedge",
    "firefox",
    "mozilla",
    "brave",
    "opera",
    "vivaldi",
    "thebrowsercompany",
    "duckduckgo",
    "librewolf",
    "waterfox",
    "zen.exe",
    "iexplore",
    "thorium",
    // YouTube installed as an app; YouTube Music has its own address
    "www.youtube.com",
    // Video players and streaming
    "vlc",
    "mpv",
    "mpc-hc",
    "mpc-be",
    "potplayer",
    "kmplayer",
    "zunevideo",
    "clipchamp",
    "netflix",
    "disney",
    "primevideo",
    "amazonvideo",
    "hulu",
    "kodi",
    "stremio",
    "smplayer",
    "plex.exe",
    "twitch",
    // Chat and calls
    "discord",
    "teams",
    "slack",
    "telegram",
    "whatsapp",
    "zoom",
    // Photos app plays clips
    "windows.photos",
];

pub fn is_music(app_id: &str, labeled_video: bool) -> bool {
    let id = app_id.to_lowercase();
    !labeled_video
        && !id.is_empty()
        && !is_mozilla_hash(&id)
        && (is_youtube_music_app(&id) || !NOT_MUSIC.iter().any(|name| id.contains(name)))
}

/// YouTube Music installed as an app from Chrome, Brave and the like, whose IDs also name the
/// browser: "Brave._crx_cinhimbnkkghhklpknlkffjgod". The letters come from the site's address, so
/// they are the same in every browser, but Chromium cuts out as many in the middle as it must to
/// keep the ID short. Only these ends always stay.
fn is_youtube_music_app(id: &str) -> bool {
    id.split('.')
        .any(|part| part.starts_with("_crx_cinhi") && part.ends_with("knlkffjgod"))
}

/// Firefox and its forks identify themselves with a 16-digit hash of their install path.
fn is_mozilla_hash(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::is_music;

    #[test]
    fn accepts_music_players_including_unknown_ones() {
        for app in [
            "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App",
            "Spotify.exe",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
            "foobar2000.exe",
            "com.squirrel.TIDAL.TIDAL",
            "Plexamp.exe",
            "music.youtube.com-1A2B3C4D_abcdefgh12345!App",
            "SomeBrandNewPlayer.exe",
        ] {
            assert!(is_music(app, false), "{app} should be music");
        }
    }

    #[test]
    fn rejects_browsers_video_apps_and_calls() {
        for app in [
            "Chrome",
            "MSEdge",
            "MSEdge.UserData.Profile1",
            "firefox.exe",
            "Mozilla.Firefox_n80bbvh6b1yt2!App",
            "Brave",
            "OperaStable",
            "TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc",
            "www.youtube.com-1A2B3C4D_abcdefgh12345!App",
            "Plex.exe",
            "vlc.exe",
            "Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo",
            "4DF9E0F8.Netflix_mcm4njqhnhss8!Netflix.App",
            "com.squirrel.Discord.Discord",
        ] {
            assert!(!is_music(app, false), "{app} should be ignored");
        }
    }

    #[test]
    fn accepts_youtube_music_installed_from_any_chromium_browser() {
        for app in [
            "Brave._crx_cinhimbnkkghhklpknlkffjgod",
            "Chrome._crx_cinhimbnkkghhklpknlkffjgod",
            "Chrome._crx_cinhiknlkffjgod.UserData.Profile1",
        ] {
            assert!(is_music(app, false), "{app} should be music");
            assert!(
                !is_music(app, true),
                "{app} playing video should be ignored"
            );
        }
    }

    #[test]
    fn rejects_other_sites_installed_from_a_browser() {
        for app in [
            // YouTube itself
            "Brave._crx_agimnkijcamfeangaknmldooml",
            "Chrome._crx_agimnaknmldooml.UserData.Profile1",
            "Chrome._crx_mkkdapkpfjpdbni.UserData.Profile1",
        ] {
            assert!(!is_music(app, false), "{app} should be ignored");
        }
    }

    #[test]
    fn rejects_firefox_style_hashed_ids() {
        assert!(!is_music("308046B0AF4A39CB", false));
    }

    #[test]
    fn rejects_video_even_from_a_music_player() {
        assert!(!is_music(
            "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic",
            true
        ));
    }

    #[test]
    fn rejects_sessions_without_an_app_id() {
        assert!(!is_music("", false));
    }
}
