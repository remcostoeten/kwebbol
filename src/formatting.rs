use std::ops::Range;

use crate::links::find_links;

const FENCE: &str = "```";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Formatted {
    pub text: String,
    pub marks: Vec<(Range<usize>, Mark)>,
}

/**
 * @name format
 * @description Reads WhatsApp formatting in a message: the text without the formatting characters, and which parts are bold, italic, struck through or code.
 *
 * @example
 * let formatted = format("Hi *there*");
 * assert_eq!(formatted.text, "Hi there");
 * assert_eq!(formatted.marks, vec![(3..8, Mark::Bold)]);
 */
pub fn format(raw: &str) -> Formatted {
    let links = find_links(raw);
    let mut out = Formatted::default();
    walk(raw, 0..raw.len(), &links, &mut out);
    out.marks.sort_by_key(|(range, _)| (range.start, range.end));
    out
}

/**
 * @name plain
 * @description The text of a message without its formatting characters, for previews and notifications.
 *
 * @example
 * assert_eq!(plain("_on my way_"), "on my way");
 */
pub fn plain(raw: &str) -> String {
    format(raw).text
}

fn mark_of(c: char) -> Option<Mark> {
    match c {
        '*' => Some(Mark::Bold),
        '_' => Some(Mark::Italic),
        '~' => Some(Mark::Strike),
        '`' => Some(Mark::Code),
        _ => None,
    }
}

fn walk(raw: &str, range: Range<usize>, links: &[Range<usize>], out: &mut Formatted) {
    let mut ix = range.start;
    while ix < range.end {
        if let Some(link) = links.iter().find(|link| link.start == ix) {
            let end = link.end.min(range.end);
            out.text.push_str(&raw[ix..end]);
            ix = end;
            continue;
        }
        let rest = &raw[ix..range.end];
        if let Some(inner) = rest.strip_prefix(FENCE) {
            match inner.find(FENCE).filter(|&len| len > 0) {
                Some(len) => {
                    let start = out.text.len();
                    out.text.push_str(&inner[..len]);
                    out.marks.push((start..out.text.len(), Mark::Code));
                    ix += 2 * FENCE.len() + len;
                }
                None => {
                    out.text.push_str(FENCE);
                    ix += FENCE.len();
                }
            }
            continue;
        }
        let Some(c) = rest.chars().next() else {
            break;
        };
        if let Some(mark) = mark_of(c)
            && opens(raw, ix, range.end)
            && let Some(close) = closing(raw, ix, c, range.end, links)
        {
            let start = out.text.len();
            if mark == Mark::Code {
                out.text.push_str(&raw[ix + 1..close]);
            } else {
                walk(raw, ix + 1..close, links, out);
            }
            out.marks.push((start..out.text.len(), mark));
            ix = close + 1;
            continue;
        }
        out.text.push(c);
        ix += c.len_utf8();
    }
}

fn opens(raw: &str, ix: usize, end: usize) -> bool {
    let before = raw[..ix].chars().next_back();
    let after = raw[ix + 1..end].chars().next();
    before.is_none_or(|c| !c.is_alphanumeric()) && after.is_some_and(|c| !c.is_whitespace())
}

fn closing(
    raw: &str,
    open: usize,
    marker: char,
    end: usize,
    links: &[Range<usize>],
) -> Option<usize> {
    let mut previous = marker;
    for (offset, c) in raw[open + 1..end].char_indices() {
        let ix = open + 1 + offset;
        if c == '\n' {
            return None;
        }
        let inside_link = links.iter().any(|link| link.contains(&ix));
        let after = raw[ix + c.len_utf8()..].chars().next();
        if c == marker
            && offset > 0
            && !previous.is_whitespace()
            && !inside_link
            && after.is_none_or(|c| !c.is_alphanumeric())
        {
            return Some(ix);
        }
        previous = c;
    }
    None
}
