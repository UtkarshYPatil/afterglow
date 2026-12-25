//! The rows of the lines on screen, in the order they come up. For styles that show the words a
//! row at a time, where a new row replaces the one before, even across lines.

use super::{Frame, Placed, smooth, stack};

/// A row that has come up.
pub struct Row<'a> {
    pub words: &'a [Placed],
    pub line: usize,
    /// The number of its first word in the line.
    pub first: usize,
    /// The key word of the line, if it is in this row.
    pub key: Option<usize>,
    /// The middle of the line's rows, from where its words are placed.
    pub middle: f32,
    pub level: f32,
}

impl Row<'_> {
    /// Seconds since the row came up.
    pub fn since(&self, time: f32) -> f32 {
        time - (self.words[0].start - stack::LEAD)
    }
}

/// Oldest first.
pub fn rows<'a>(frame: &Frame<'a>) -> Vec<Row<'a>> {
    let mut rows = Vec::new();
    for visit in frame.visits {
        let Some(block) = frame.blocks.get(&visit.line) else {
            continue;
        };
        let level = frame.level * smooth(visit.left / stack::FADE);
        let mut first = 0;
        for words in block.words.chunk_by(|a, b| a.row == b.row) {
            let row = Row {
                words,
                line: visit.line,
                first,
                key: block
                    .key
                    .and_then(|key| key.checked_sub(first))
                    .filter(|key| *key < words.len()),
                middle: block.width / 2.0,
                level,
            };
            if row.since(frame.time) >= 0.0 {
                rows.push(row);
            }
            first += words.len();
        }
    }
    rows
}
