//! Puts back words that an upload replaced with dashes.
//!
//! Some of LRCLIB's word timing was made from censored lyrics: "I'm never sitting on my -". The
//! same file usually holds the whole text as well, just without timing.

use std::cmp::Reverse;

use super::Line;

/// How many words on each side of a gap to compare.
const REACH: usize = 4;
/// Now and then, one dash stands for two words.
const MOST_WORDS: usize = 2;
/// Far more than any real song has. Anyone can upload lyrics.
const MAX_GAPS: usize = 500;
const MAX_TEXT_WORDS: usize = 5_000;
const MAX_WORD_BYTES: usize = 160;

/// A word of the whole text.
struct Known<'a> {
    line: usize,
    text: &'a str,
    letters: String,
}

pub fn fill(lines: &mut [Line], text: &str) {
    let text: Vec<Known> = text
        .lines()
        .enumerate()
        .flat_map(|(line, words)| words.split_whitespace().map(move |text| (line, text)))
        .take(MAX_TEXT_WORDS)
        .map(|(line, text)| Known {
            line,
            text,
            letters: letters(text),
        })
        .collect();
    let mut gaps_left = MAX_GAPS;
    let mut last = 0;
    for line in lines {
        // A timed word can hold several, as in "these -".
        let mut parts: Vec<(usize, String)> = line
            .words
            .iter()
            .enumerate()
            .flat_map(|(i, word)| word.text.split_whitespace().map(move |p| (i, p.into())))
            .collect();
        let known: Vec<String> = parts.iter().map(|(_, part)| letters(part)).collect();
        for gap in 0..parts.len() {
            if !is_gap(&parts[gap].1) || gaps_left == 0 {
                continue;
            }
            gaps_left -= 1;
            let Some((at, words)) = find(&known, gap, &text, last) else {
                continue;
            };
            last = at + 1;
            parts[gap].1 = words;
            let word = parts[gap].0;
            let whole = parts.iter().filter(|(i, _)| *i == word);
            line.words[word].text = whole
                .map(|(_, part)| part.as_str())
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
}

/// Where the whole text has the same words around a gap as this line, and what it has in between.
/// If there are several such places, the first one from `last` on.
fn find(line: &[String], gap: usize, text: &[Known], last: usize) -> Option<(usize, String)> {
    let (before, after) = (&line[..gap], &line[gap + 1..]);
    let places = (1..=MOST_WORDS).flat_map(|count| (0..text.len()).map(move |at| (count, at)));
    let (_, at, count) = places
        .filter_map(|(count, at)| {
            let words = text.get(at..at + count)?;
            let here = words[0].line;
            let same_before = same(before.iter().rev(), text[..at].iter().rev(), here)?;
            let same_after = same(after.iter(), text[at + count..].iter(), here)?;
            // With nothing to compare on one side, the next line would do just as well.
            let from = at - usize::from(after.is_empty() && at > 0);
            let to = at + count - 1 + usize::from(before.is_empty());
            let in_one_line = text[from].line == text.get(to)?.line;
            let is_certain = count == 1 || same_before[0].min(same_after[0]) > 0;
            let is_short = words.iter().all(|w| w.text.len() <= MAX_WORD_BYTES);
            let fits = is_short && in_one_line && is_certain;
            // Lines may be split up differently, but words from the same one are a better sign.
            let score = [1, 0].map(|which| same_before[which] + same_after[which]);
            let closeness = (at >= last, Reverse(at.abs_diff(last)));
            (fits && score != [0, 0]).then_some(((score, Reverse(count), closeness), at, count))
        })
        .max_by_key(|(quality, ..)| *quality)?;
    let words = &text[at..at + count];
    // If it's a dash there as well, that is how it is meant, or the word isn't known.
    let is_known = words.iter().all(|w| !w.letters.is_empty());
    let words: Vec<&str> = words.iter().map(|w| w.text).collect();
    is_known.then(|| (at, words.join(" ")))
}

/// How many words are the same, starting at a gap: all of them, and those in the line `here` of the
/// text. None if not even the first one is.
fn same<'a>(
    line: impl Iterator<Item = &'a String>,
    mut text: impl Iterator<Item = &'a Known<'a>>,
    here: usize,
) -> Option<[usize; 2]> {
    let mut count = [0; 2];
    for (i, word) in line.take(REACH).enumerate() {
        // Another gap can be anything.
        let known = text
            .next()
            .filter(|known| word.is_empty() || *word == known.letters);
        let Some(known) = known else {
            return (i > 0).then_some(count);
        };
        if !word.is_empty() {
            count[0] += 1;
            count[1] += usize::from(known.line == here);
        }
    }
    Some(count)
}

/// Whether there are only dashes or stars where a word should be.
fn is_gap(word: &str) -> bool {
    letters(word).is_empty() && word.contains(['-', '–', '—', '*'])
}

/// A word without punctuation, to compare it with others.
fn letters(word: &str) -> String {
    let letters = word.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::Word;

    /// Words are separated by "|", as one timed word can hold several.
    fn filled(lines: &[&str], text: &str) -> Vec<String> {
        let mut lines: Vec<Line> = lines
            .iter()
            .map(|line| Line {
                start: 0.0,
                end: 1.0,
                words: line
                    .split('|')
                    .map(|text| Word {
                        text: text.into(),
                        start: 0.0,
                        end: 1.0,
                        space_after: true,
                    })
                    .collect(),
            })
            .collect();
        fill(&mut lines, text);
        let whole = |line: &Line| {
            line.words
                .iter()
                .map(|w| w.text.clone())
                .collect::<Vec<_>>()
        };
        lines.iter().map(|line| whole(line).join("|")).collect()
    }

    #[test]
    fn puts_missing_words_back() {
        let text = "Big Joe, damn those fools up!\nYeah, yeah, fool, I'm in my bag (yeah)\n\nNever sitting on my ass\nI'm shooting stuff, I know you heard\nDeposit this bit\nDeposit that check";
        assert_eq!(
            filled(
                &[
                    "Big|Joe, -|those -|up!",
                    "Yeah,|yeah,|-,|I'm|in|my|bag",
                    "Never|sitting|on|my|-",
                    "I'm|-,|I|know",
                    "Deposit|this|-,|deposit|that",
                ],
                text
            ),
            [
                "Big|Joe, damn|those fools|up!",
                "Yeah,|yeah,|fool,|I'm|in|my|bag",
                "Never|sitting|on|my|ass",
                "I'm|shooting stuff,|I|know",
                "Deposit|this|bit|deposit|that",
            ]
        );
    }

    #[test]
    fn prefers_words_from_the_same_line() {
        let text = "A real addiction (yeah, fool)\nI got a real ambition\nYeah, damn, I got a real-real addiction";
        let line = "Yeah,|-,|I|got|a|real-|real|addiction";
        assert_eq!(
            filled(&[line], text),
            ["Yeah,|damn,|I|got|a|real-|real|addiction"]
        );
    }

    #[test]
    fn leaves_real_dashes_and_unknown_words_alone() {
        for (line, text) in [
            ("you|-|me", "you me"),
            ("you|-|me", "you - me"),
            ("I|hit|the|-", "I hit the -\nback in the day"),
            ("only|you|-", "only you\nand me"),
            ("-|only|you", "and me\nonly you"),
            ("oh-oh|yeah", "oh damn yeah"),
            ("something|-|else", "nothing like that here"),
            ("-", "damn"),
            ("on|my|-", ""),
        ] {
            assert_eq!(filled(&[line], text), [line], "{text}");
        }
    }

    #[test]
    fn follows_the_song_when_the_same_line_ends_differently() {
        let text = "I love my dog\nI love my cat\nI love my dog";
        assert_eq!(
            filled(&["I|love|my|-"; 3], text),
            ["I|love|my|dog", "I|love|my|cat", "I|love|my|dog"]
        );
    }

    #[test]
    fn a_hostile_file_does_not_take_forever() {
        let line = ["a", "-"].repeat(30).join("|");
        let lines = vec![line.as_str(); 2000];
        let start = std::time::Instant::now();
        filled(&lines, &"a ".repeat(1_000_000));
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        // Nor does it fill the memory with copies of one endless word.
        let endless = format!("a {}", "b".repeat(1_000_000));
        assert_eq!(filled(&["a|-"], &endless), ["a|-"]);
    }
}
