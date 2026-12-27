//! Turns LRCLIB's lyrics into timed words.

use serde::Deserialize;

use super::{Line, Lyrics, Word};

/// Estimated singing pace, for lyrics that only say when each line starts.
const SECONDS_PER_WORD: f32 = 0.3;
const SECONDS_PER_LETTER: f32 = 0.05;
/// Share of the time until the next line that singing usually fills at most.
const MAX_SUNG_SHARE: f32 = 0.92;
/// How long the last line lasts when nothing says otherwise.
const LAST_LINE_SECONDS: f32 = 6.0;
/// Every word gets at least the weight of this many letters.
const MIN_WORD_WEIGHT: usize = 2;

/// Anyone can upload lyrics. These limits are far beyond real songs, but keep a hostile file
/// from filling the graphics card with giant words.
const MAX_LINES: usize = 2000;
const MAX_LETTERS_PER_LINE: usize = 300;
const MAX_WORDS_PER_LINE: usize = 60;
const MAX_LETTERS_PER_WORD: usize = 40;

#[derive(Deserialize)]
struct File {
    lines: Vec<FileLine>,
}

#[derive(Deserialize)]
struct FileLine {
    text: String,
    start_ms: f32,
    end_ms: Option<f32>,
    words: Option<Vec<FileWord>>,
}

#[derive(Deserialize)]
struct FileWord {
    text: String,
    start_ms: f32,
    end_ms: Option<f32>,
}

/// Reads LRCLIB's own format, which can time every word.
pub fn lyricsfile(yaml: &str) -> Option<Lyrics> {
    let file: File = serde_saphyr::from_str(yaml)
        .inspect_err(|e| eprintln!("could not read word timing: {e}"))
        .ok()?;
    let mut lines = file.lines;
    lines.retain(|l| !l.text.trim().is_empty() && l.start_ms.is_finite());
    lines.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    let starts: Vec<f32> = lines.iter().map(|l| l.start_ms / 1000.0).collect();
    let lines = lines.iter().enumerate().map(|(i, line)| {
        let start = starts[i];
        let next = starts.get(i + 1).copied();
        let end = line
            .end_ms
            .map(|ms| ms / 1000.0)
            .filter(|end| *end > start)
            .or(next);
        match line.words.as_deref() {
            Some(words) if !words.is_empty() => timed_line(line, words, start, end),
            _ => estimated_line(&line.text, start, end),
        }
    });
    finish(lines.collect())
}

/// The whole text without timing, which LRCLIB's own format can hold as well.
pub fn plain_text(yaml: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct File {
        plain: Option<String>,
    }
    serde_saphyr::from_str::<File>(yaml).ok()?.plain
}

fn timed_line(line: &FileLine, words: &[FileWord], start: f32, end: Option<f32>) -> Line {
    let mut rest = line.text.as_str();
    let mut result: Vec<Word> = Vec::with_capacity(words.len());
    for (i, word) in words.iter().enumerate() {
        let text = word.text.trim();
        if text.is_empty() {
            continue;
        }
        // The line's text shows where words touch, as in a word split into syllables.
        let space_after = match rest.split_once(text) {
            Some((_, after)) => {
                rest = after;
                after.starts_with(char::is_whitespace)
            }
            None => true,
        };
        let earliest = result.last().map_or(start, |w: &Word| w.start);
        let begins = (word.start_ms / 1000.0).max(earliest);
        let ends = word
            .end_ms
            .or_else(|| words.get(i + 1).map(|next| next.start_ms))
            .map(|ms| ms / 1000.0)
            .or(end)
            .unwrap_or(begins + SECONDS_PER_WORD)
            .max(begins);
        result.push(Word {
            text: text.into(),
            start: begins,
            end: ends,
            space_after,
        });
    }
    let end = result.last().map_or(start, |w| w.end);
    Line {
        start,
        end,
        words: result,
    }
}

/// Reads the common LRC format: "[01:23.45]One line of lyrics".
pub fn lrc(text: &str) -> Option<Lyrics> {
    let mut stamped: Vec<(f32, &str)> = Vec::new();
    for line in text.lines() {
        if stamped.len() >= MAX_LINES {
            break;
        }
        let mut rest = line.trim();
        let mut stamps = Vec::new();
        // A repeated chorus can carry several stamps.
        while let Some((stamp, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(seconds) = parse_stamp(stamp) else {
                break;
            };
            stamps.push(seconds);
            rest = after.trim_start();
        }
        // Every stamp repeats the text, so many stamps on a long text would multiply it.
        stamps.truncate(MAX_LINES);
        let words = shortened(rest.trim(), MAX_LETTERS_PER_LINE);
        stamped.extend(stamps.into_iter().map(|s| (s, words)));
    }
    stamped.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Some files have a translation below each line, at the same time. Only one can be shown.
    stamped.dedup_by(|later, first| {
        let is_same = later.0 == first.0;
        if is_same && first.1.is_empty() {
            first.1 = later.1;
        }
        is_same
    });
    let lines = stamped.iter().enumerate().map(|(i, (start, text))| {
        estimated_line(text, *start, stamped.get(i + 1).map(|next| next.0))
    });
    finish(lines.collect())
}

/// "01:23.45" in seconds. None for tags such as "ar:Artist".
fn parse_stamp(stamp: &str) -> Option<f32> {
    let (minutes, seconds) = stamp.split_once(':')?;
    let minutes: u32 = minutes.trim().parse().ok()?;
    let seconds: f32 = seconds.trim().parse().ok()?;
    (0.0..60.0)
        .contains(&seconds)
        .then_some(minutes as f32 * 60.0 + seconds)
}

/// Spreads a line's words over the time it probably takes to sing, longer words getting more.
fn estimated_line(text: &str, start: f32, end: Option<f32>) -> Line {
    let words = split_words(text);
    let weights: Vec<usize> = words
        .iter()
        .map(|(w, _)| w.chars().count().max(MIN_WORD_WEIGHT))
        .collect();
    let letters: usize = weights.iter().sum();
    let pace = words.len() as f32 * SECONDS_PER_WORD + letters as f32 * SECONDS_PER_LETTER;
    let room = end.map_or(LAST_LINE_SECONDS, |end| end - start) * MAX_SUNG_SHARE;
    let sung = pace.min(room).max(0.0);
    let mut at = start;
    let words = words
        .into_iter()
        .zip(weights)
        .map(|((text, space_after), weight)| {
            let begins = at;
            at += sung * weight as f32 / letters as f32;
            Word {
                text,
                start: begins,
                end: at,
                space_after,
            }
        })
        .collect();
    Line {
        start,
        end: at,
        words,
    }
}

/// Splits at spaces, and between characters in scripts written without them.
fn split_words(text: &str) -> Vec<(String, bool)> {
    let mut words: Vec<(String, bool)> = Vec::new();
    for chunk in text.split_whitespace() {
        let mut fresh = true;
        for c in chunk.chars() {
            let joins = !fresh
                && !is_unspaced(c)
                && !words
                    .last()
                    .is_some_and(|(w, _)| w.ends_with(is_unspaced) && c.is_alphanumeric());
            match words.last_mut() {
                Some((word, _)) if joins => word.push(c),
                _ => words.push((c.into(), false)),
            }
            fresh = false;
        }
        if let Some((_, space_after)) = words.last_mut() {
            *space_after = true;
        }
    }
    words
}

fn shortened(text: &str, max_letters: usize) -> &str {
    text.char_indices()
        .nth(max_letters)
        .map_or(text, |(end, _)| &text[..end])
}

/// Chinese characters and Japanese kana.
pub fn is_unspaced(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}')
}

/// Takes up no space by itself, though it can change how its neighbors are drawn.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}'
    )
}

/// Drops what can't be seen, and whatever goes beyond the limits above.
pub fn finish(mut lines: Vec<Line>) -> Option<Lyrics> {
    lines.truncate(MAX_LINES);
    for line in &mut lines {
        let mut letters = 0;
        line.words.retain(|w| !w.text.chars().all(is_invisible));
        line.words.truncate(MAX_WORDS_PER_LINE);
        line.words.retain_mut(|word| {
            word.text
                .truncate(shortened(&word.text, MAX_LETTERS_PER_WORD).len());
            letters += word.text.chars().count();
            letters <= MAX_LETTERS_PER_LINE
        });
    }
    lines.retain(|l| !l.words.is_empty());
    (!lines.is_empty()).then_some(Lyrics { lines })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first word of every line, and when the line starts.
    fn lines(lyrics: &Lyrics) -> Vec<(&str, f32)> {
        lyrics
            .lines
            .iter()
            .map(|l| (l.words[0].text.as_str(), l.start))
            .collect()
    }

    fn words(line: &Line) -> Vec<(&str, f32, f32, bool)> {
        line.words
            .iter()
            .map(|w| (w.text.as_str(), w.start, w.end, w.space_after))
            .collect()
    }

    #[test]
    fn reads_word_timing() {
        let lyrics = lyricsfile(
            "version: \"1.0\"\nmetadata:\n  title: Test\nlines:\n- text: \"Hello big world \"\n  start_ms: 1000\n  end_ms: 2500\n  words:\n  - text: \"Hello \"\n    start_ms: 1000\n    end_ms: 1400\n  - text: 'big '\n    start_ms: 1400\n    end_ms: 1800\n  - text: world\n    start_ms: 1800\n    end_ms: 2500\n",
        )
        .unwrap();
        assert_eq!(
            words(&lyrics.lines[0]),
            [
                ("Hello", 1.0, 1.4, true),
                ("big", 1.4, 1.8, true),
                ("world", 1.8, 2.5, true)
            ]
        );
    }

    #[test]
    fn fills_in_missing_word_ends_and_joins_syllables() {
        let lyrics = lyricsfile(
            "lines:\n  - text: Good tonight\n    start_ms: 1000\n    words:\n      - text: Good\n        start_ms: 1000\n      - text: to\n        start_ms: 1500\n      - text: night\n        start_ms: 1700\n  - text: Next line\n    start_ms: 3000\n",
        )
        .unwrap();
        assert_eq!(
            words(&lyrics.lines[0]),
            [
                ("Good", 1.0, 1.5, true),
                ("to", 1.5, 1.7, false),
                ("night", 1.7, 3.0, false)
            ]
        );
        // This line has no word timing, so it is estimated.
        assert_eq!(lyrics.lines[1].words.len(), 2);
    }

    #[test]
    fn repairs_times_that_run_backwards() {
        let lyrics = lyricsfile(
            "lines:\n- text: a b\n  start_ms: 5000\n  end_ms: 4000\n  words:\n  - {text: a, start_ms: 5200, end_ms: 5100}\n  - {text: b, start_ms: 4000, end_ms: 6000}\n- text: first\n  start_ms: 1000\n",
        )
        .unwrap();
        assert_eq!(lyrics.lines[0].start, 1.0);
        for line in &lyrics.lines {
            assert!(
                line.words
                    .iter()
                    .all(|w| w.end >= w.start && w.start >= line.start)
            );
            assert!(line.words.is_sorted_by_key(|w| w.start));
        }
    }

    #[test]
    fn rejects_broken_or_hostile_files() {
        assert!(lyricsfile("").is_none());
        assert!(lyricsfile("lines: 5").is_none());
        assert!(lyricsfile("lines: []").is_none());
        let bomb = "a: &a [x,x,x,x,x,x,x,x,x]\nb: &b [*a,*a,*a,*a,*a,*a,*a,*a,*a]\nc: &c [*b,*b,*b,*b,*b,*b,*b,*b,*b]\nd: &d [*c,*c,*c,*c,*c,*c,*c,*c,*c]\ne: &e [*d,*d,*d,*d,*d,*d,*d,*d,*d]\nf: &f [*e,*e,*e,*e,*e,*e,*e,*e,*e]\ng: &g [*f,*f,*f,*f,*f,*f,*f,*f,*f]\nlines: *g\n";
        assert!(lyricsfile(bomb).is_none());
    }

    #[test]
    fn limits_absurdly_long_lines_and_words() {
        let many = lrc(&format!("[00:01.00]{}", "word ".repeat(5000))).unwrap();
        assert_eq!(many.lines[0].words.len(), MAX_WORDS_PER_LINE);
        let stamps: String = (0..100_000).map(|n| format!("[00:01.{n:05}]")).collect();
        let repeated = lrc(&format!("{stamps}{}", "word ".repeat(200_000)));
        assert_eq!(repeated.unwrap().lines.len(), MAX_LINES);
        let long = lrc(&format!("[00:01.00]{}", "é".repeat(5000))).unwrap();
        assert_eq!(
            long.lines[0].words[0].text.chars().count(),
            MAX_LETTERS_PER_WORD
        );
    }

    #[test]
    fn limits_lines_made_of_many_long_words() {
        let word = format!("  - {{text: {}, start_ms: 1}}\n", "W".repeat(40));
        let text = ["W"; 60].map(|w| w.repeat(40)).join(" ");
        let file = format!(
            "lines:\n- text: {text}\n  start_ms: 1\n  words:\n{}",
            word.repeat(60)
        );
        let letters = |line: &Line| -> usize { line.words.iter().map(|w| w.text.len()).sum() };
        assert_eq!(letters(&lyricsfile(&file).unwrap().lines[0]), 280);
    }

    #[test]
    fn drops_words_that_cannot_be_seen() {
        let lyrics = lrc("[00:01.00]Hi \u{200b} you\n[00:02.00]\u{feff}").unwrap();
        assert_eq!(lyrics.lines.len(), 1);
        assert_eq!(lyrics.lines[0].words.len(), 2);
    }

    #[test]
    fn estimates_words_from_line_timing() {
        let lyrics =
            lrc("[ar:Someone]\n[00:10.00]Hi extraordinary day\n[00:14.00]\n[00:20.50]Bye").unwrap();
        assert_eq!(lyrics.lines.len(), 2, "tags and blank lines are not lyrics");
        let line = &lyrics.lines[0];
        assert_eq!((line.start, line.words[0].start), (10.0, 10.0));
        assert!(line.end < 14.0);
        let length = |i: usize| line.words[i].end - line.words[i].start;
        assert!(length(1) > 2.0 * length(0), "longer words take longer");
        assert!(line.words.is_sorted_by_key(|w| w.start));
    }

    #[test]
    fn slow_lines_do_not_stretch_words_across_a_long_pause() {
        let lyrics = lrc("[00:10.00]Two words\n[00:40.00]Later").unwrap();
        assert!(lyrics.lines[0].end < 12.0, "{}", lyrics.lines[0].end);
    }

    #[test]
    fn repeats_lines_with_several_stamps_in_order() {
        let lyrics = lrc("[00:10.00][01:00.00]Chorus\n[00:30.00]Verse").unwrap();
        let starts: Vec<_> = lyrics.lines.iter().map(|l| l.start).collect();
        assert_eq!(starts, [10.0, 30.0, 60.0]);
    }

    #[test]
    fn shows_only_the_first_of_two_lines_at_the_same_time() {
        let lyrics =
            lrc("[00:01.00]Hola amigo\n[00:01.00]Hello friend\n[00:03.00]\n[00:03.00]Si").unwrap();
        let first: Vec<_> = lines(&lyrics);
        assert_eq!(first, [("Hola", 1.0), ("Si", 3.0)]);
        assert!(lyrics.lines[0].end > 1.5);
    }

    #[test]
    fn rejects_text_without_timing() {
        assert!(lrc("Just some words\nand more").is_none());
        assert!(lrc("[99:99.99]x\n[aa:bb]y").is_none());
    }

    #[test]
    fn splits_scripts_without_spaces_into_characters() {
        let split: Vec<_> = split_words("君の名 hello").into_iter().collect();
        let expected = [("君", false), ("の", false), ("名", true), ("hello", true)];
        assert_eq!(split, expected.map(|(w, s)| (w.to_string(), s)));
        assert_eq!(split_words("क्या हाल है").len(), 3);
    }
}
