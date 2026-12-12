use std::ops::Range;

use crate::emoji;

const SMILEYS: [(&str, &str); 14] = [
    (":)", "🙂"),
    (":-)", "🙂"),
    (":(", "🙁"),
    (":-(", "🙁"),
    (":d", "😃"),
    (":-d", "😃"),
    (":p", "😛"),
    (":-p", "😛"),
    (";)", "😉"),
    (";-)", "😉"),
    (":o", "😮"),
    (":-o", "😮"),
    (":'(", "😢"),
    ("<3", "❤️"),
];
const LETTERS_TO_COMPLETE: usize = 2;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Replacement {
    pub range: Range<usize>,
    pub glyph: &'static str,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Token {
    pub range: Range<usize>,
    pub query: String,
}

struct Edit {
    start: usize,
    old_end: usize,
    new_end: usize,
}

#[derive(Clone, Default, Debug)]
pub struct Draft {
    text: String,
    literal: Vec<Range<usize>>,
}

impl Draft {
    /**
     * @name typed
     * @description A draft whose smileys may still be converted.
     *
     * @example
     * assert_eq!(Draft::typed("hi :)").convert(), "hi 🙂");
     */
    pub fn typed(text: &str) -> Self {
        Self {
            text: text.to_string(),
            literal: Vec::new(),
        }
    }

    /**
     * @name literal
     * @description A draft with text from elsewhere, which keeps its smileys as they are.
     *
     * @example
     * assert_eq!(Draft::literal("hi :)").convert(), "hi :)");
     */
    pub fn literal(text: &str) -> Self {
        Self {
            text: text.to_string(),
            literal: if text.is_empty() { Vec::new() } else { vec![0..text.len()] },
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /**
     * @name update
     * @description Follows an edit and returns the character that was typed. Text that arrives in one go, by pasting or undoing, keeps its smileys.
     *
     * @example
     * let typed = draft.update("hi :) ", 6);
     */
    pub fn update(&mut self, text: &str, cursor: usize) -> Option<char> {
        let edit = edit_between(&self.text, text, cursor)?;
        self.literal = self.literal.iter().flat_map(|range| moved(range, &edit)).collect();
        self.text = text.to_string();
        let mut inserted = text[edit.start..edit.new_end].chars();
        let first = inserted.next()?;
        if inserted.next().is_some() {
            self.literal.push(edit.start..edit.new_end);
            return None;
        }
        Some(first)
    }

    /**
     * @name smiley_before
     * @description The smiley that ends just before the last typed character.
     *
     * @example
     * let found = Draft::typed(":) ").smiley_before(3);
     */
    pub fn smiley_before(&self, cursor: usize) -> Option<Replacement> {
        let end = self.before_last(cursor)?;
        let range = self.word_start(end)..end;
        let glyph = smiley(&self.text[range.clone()])?;
        (!self.is_literal(&range)).then_some(Replacement { range, glyph })
    }

    /**
     * @name name_before
     * @description The emoji whose full name was just closed with a colon.
     *
     * @example
     * let found = Draft::typed(":smirk:").name_before(7);
     */
    pub fn name_before(&self, cursor: usize) -> Option<Replacement> {
        let end = self.before_last(cursor)?;
        let range = self.word_start(end)..cursor;
        let name = self.text[range.start..end].strip_prefix(':')?;
        let glyph = emoji::named(name)?.glyph;
        (!self.is_literal(&range)).then_some(Replacement { range, glyph })
    }

    /**
     * @name token
     * @description The unfinished emoji name around the cursor, when it is long enough to look up.
     *
     * @example
     * let token = Draft::typed("hi :laug").token(8);
     */
    pub fn token(&self, cursor: usize) -> Option<Token> {
        let start = self.word_start(cursor);
        let rest = self.text.get(cursor..)?;
        let end = cursor + rest.find(char::is_whitespace).unwrap_or(rest.len());
        let range = start..end;
        let query = self.text[range.clone()].strip_prefix(':')?;
        let fits = cursor > start
            && query.starts_with(|c: char| c.is_ascii_alphabetic())
            && query.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            && query.chars().filter(char::is_ascii_alphabetic).count() >= LETTERS_TO_COMPLETE;
        (fits && !self.is_literal(&range)).then(|| Token {
            query: query.to_string(),
            range,
        })
    }

    /**
     * @name convert
     * @description The text to send, with every typed smiley that stands on its own as an emoji.
     *
     * @example
     * assert_eq!(Draft::typed(":p https://a.nl").convert(), "😛 https://a.nl");
     */
    pub fn convert(&self) -> String {
        let mut converted = String::with_capacity(self.text.len());
        let mut start = 0;
        for piece in self.text.split_inclusive(char::is_whitespace) {
            let word = piece.trim_end_matches(char::is_whitespace);
            let range = start..start + word.len();
            match smiley(word).filter(|_| !self.is_literal(&range)) {
                Some(glyph) => {
                    converted.push_str(glyph);
                    converted.push_str(&piece[word.len()..]);
                }
                None => converted.push_str(piece),
            }
            start += piece.len();
        }
        converted
    }

    fn before_last(&self, cursor: usize) -> Option<usize> {
        let last = self.text.get(..cursor)?.chars().next_back()?;
        Some(cursor - last.len_utf8())
    }

    fn word_start(&self, end: usize) -> usize {
        let Some(before) = self.text.get(..end) else {
            return end;
        };
        before.trim_end_matches(|c: char| !c.is_whitespace()).len()
    }

    fn is_literal(&self, range: &Range<usize>) -> bool {
        self.literal.iter().any(|kept| kept.start < range.end && range.start < kept.end)
    }
}

fn smiley(word: &str) -> Option<&'static str> {
    SMILEYS
        .iter()
        .find(|(typed, _)| typed.eq_ignore_ascii_case(word))
        .map(|(_, glyph)| *glyph)
}

fn edit_between(before: &str, after: &str, cursor: usize) -> Option<Edit> {
    if before == after {
        return None;
    }
    let behind_cursor = common_suffix(before, after.get(cursor..).unwrap_or_default());
    let old = &before[..before.len() - behind_cursor];
    let new = &after[..after.len() - behind_cursor];
    let start = common_prefix(old, new);
    let tail = common_suffix(&old[start..], &new[start..]);
    Some(Edit {
        start,
        old_end: old.len() - tail,
        new_end: new.len() - tail,
    })
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum()
}

fn common_suffix(a: &str, b: &str) -> usize {
    a.chars().rev().zip(b.chars().rev()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum()
}

fn moved(range: &Range<usize>, edit: &Edit) -> Vec<Range<usize>> {
    let before = range.start..range.end.min(edit.start);
    let after = range.start.max(edit.old_end)..range.end;
    let mut parts = Vec::with_capacity(2);
    if !before.is_empty() {
        parts.push(before);
    }
    if !after.is_empty() {
        parts.push(after.start - edit.old_end + edit.new_end..after.end - edit.old_end + edit.new_end);
    }
    parts
}
