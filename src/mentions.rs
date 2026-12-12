use std::ops::Range;

use crate::model::{Member, Mention};

/**
 * @name mention_query
 * @description The @ word that the cursor is in while typing, with the text typed after the @.
 *
 * @example
 * assert_eq!(mention_query("Hi @an", 6), Some((3..6, "an")));
 */
pub fn mention_query(text: &str, cursor: usize) -> Option<(Range<usize>, &str)> {
    let before = text.get(..cursor)?;
    let start = before.rfind('@')?;
    let opens = before[..start]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace);
    let query = &before[start + 1..];
    (opens && !query.contains(char::is_whitespace)).then_some((start..cursor, query))
}

/**
 * @name search_members
 * @description The members whose name contains the query, those whose name or a word in it starts with it first.
 *
 * @example
 * let found = search_members(&members, "an", 8);
 */
pub fn search_members<'a>(members: &'a [Member], query: &str, limit: usize) -> Vec<&'a Member> {
    let query = query.to_lowercase();
    let mut found: Vec<(usize, &Member)> = members
        .iter()
        .filter_map(|member| {
            let name = member.name.to_lowercase();
            let rank = if name.starts_with(&query) {
                0
            } else if name.split_whitespace().any(|word| word.starts_with(&query)) {
                1
            } else if name.contains(&query) {
                2
            } else {
                return None;
            };
            Some((rank, member))
        })
        .collect();
    found.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
    });
    found
        .into_iter()
        .take(limit)
        .map(|(_, member)| member)
        .collect()
}

/**
 * @name user_of
 * @description The user part of a WhatsApp address, which is what follows the @ in a mention.
 *
 * @example
 * assert_eq!(user_of("31612345678@s.whatsapp.net"), "31612345678");
 */
pub fn user_of(jid: &str) -> &str {
    jid.split(['@', ':']).next().unwrap_or(jid)
}

/**
 * @name wire_text
 * @description Turns the names picked in the composer into the numbers WhatsApp expects, and lists the people that are still mentioned.
 *
 * @example
 * let (text, jids) = wire_text("Hi @Ann", &[member]);
 * assert_eq!(text, "Hi @31612345678");
 */
pub fn wire_text(text: &str, picked: &[Member]) -> (String, Vec<String>) {
    let mut picked: Vec<&Member> = picked.iter().collect();
    picked.sort_by_key(|member| std::cmp::Reverse(member.name.len()));
    let mut text = text.to_string();
    let mut jids = Vec::new();
    for member in picked {
        let (replaced, found) = replace_mention(&text, &member.name, user_of(&member.jid));
        if found && !jids.contains(&member.jid.to_string()) {
            jids.push(member.jid.to_string());
        }
        text = replaced;
    }
    (text, jids)
}

/**
 * @name show_names
 * @description Turns the numbers in a received mention into the names of the people, given as user and name.
 *
 * @example
 * assert_eq!(show_names("Hi @31612345678", &[("31612345678".into(), "Ann".into())]), "Hi @Ann");
 */
pub fn show_names(text: &str, people: &[(String, String)]) -> String {
    let mut people: Vec<&(String, String)> =
        people.iter().filter(|(user, _)| !user.is_empty()).collect();
    people.sort_by_key(|(user, _)| std::cmp::Reverse(user.len()));
    let mut text = text.to_string();
    for (user, name) in people {
        text = replace_mention(&text, user, name).0;
    }
    text
}

/**
 * @name mention_ranges
 * @description Where the mentions are in the text of a message, each with whether it mentions you.
 *
 * @example
 * let ranges = mention_ranges("Hi @Ann", &message.mentions);
 */
pub fn mention_ranges(text: &str, mentions: &[Mention]) -> Vec<(Range<usize>, bool)> {
    let mut mentions: Vec<&Mention> = mentions
        .iter()
        .filter(|mention| !mention.name.is_empty())
        .collect();
    mentions.sort_by_key(|mention| std::cmp::Reverse(mention.name.len()));
    let mut ranges: Vec<(Range<usize>, bool)> = Vec::new();
    for mention in mentions {
        for start in occurrences(text, &mention.name) {
            let range = start..start + 1 + mention.name.len();
            if !ranges
                .iter()
                .any(|(taken, _)| taken.start < range.end && range.start < taken.end)
            {
                ranges.push((range, mention.me));
            }
        }
    }
    ranges.sort_by_key(|(range, _)| range.start);
    ranges
}

/**
 * @name encode_mentions
 * @description Stores the mentions of a message as one line per person, with + for you and - for someone else.
 *
 * @example
 * assert_eq!(encode_mentions(&[]), "");
 */
pub fn encode_mentions(mentions: &[Mention]) -> String {
    mentions
        .iter()
        .map(|mention| {
            format!(
                "{}{}",
                if mention.me { '+' } else { '-' },
                mention.name.replace('\n', " ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/**
 * @name decode_mentions
 * @description Reads the mentions that encode_mentions stored.
 *
 * @example
 * assert!(decode_mentions("").is_empty());
 */
pub fn decode_mentions(stored: &str) -> Vec<Mention> {
    stored
        .lines()
        .filter_map(|line| {
            let mut chars = line.chars();
            let me = match chars.next()? {
                '+' => true,
                '-' => false,
                _ => return None,
            };
            Some(Mention {
                name: chars.as_str().to_string().into(),
                me,
            })
        })
        .collect()
}

fn occurrences<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices('@')
        .map(|(ix, _)| ix)
        .filter(move |&ix| {
            let after = ix + 1 + name.len();
            text.get(ix + 1..after) == Some(name)
                && text[..ix]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric())
                && text[after..]
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_alphanumeric())
        })
}

fn replace_mention(text: &str, from: &str, to: &str) -> (String, bool) {
    let starts: Vec<usize> = occurrences(text, from).collect();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for &start in &starts {
        out.push_str(&text[last..=start]);
        out.push_str(to);
        last = start + 1 + from.len();
    }
    out.push_str(&text[last..]);
    (out, !starts.is_empty())
}
