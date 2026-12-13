use std::ops::Range;

use chrono::{Datelike, NaiveDate};

use crate::search::{Key, MONTHS, fold, key_name, value_at};

const MOST: usize = 50;
const YEARS: i32 = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub title: String,
    pub note: String,
    pub insert: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestions {
    pub key: Key,
    pub range: Range<usize>,
    pub choices: Vec<Choice>,
}

#[derive(Default)]
pub struct Names {
    pub chats: Vec<String>,
    pub private: Vec<String>,
    pub people: Vec<String>,
}

const MENU: [(&str, &str, &str); 15] = [
    ("In a chat", "in:\"Family chat\" or in:groups", "in:"),
    ("From a person", "from:lotte or from:me", "from:"),
    ("To a person", "to:lotte", "to:"),
    ("Kind of message", "has:photo or has:link", "has:"),
    ("File name", "file:pdf", "file:"),
    ("During a period", "during:last-week", "during:"),
    ("On a day", "on:2026-03-14", "on:"),
    ("After a date", "after:march", "after:"),
    ("Before a date", "before:2025", "before:"),
    ("Time of day", "at:22:00-06:00", "at:"),
    ("State", "is:unanswered", "is:"),
    ("Longer than", "longer:2m", "longer:"),
    ("Order", "sort:oldest", "sort:"),
    ("Leave something out", "-friday", "-"),
    ("Either one", "friday OR saturday", "OR "),
];
const PLACES: [(&str, &str); 5] = [
    ("Groups", "groups"),
    ("Private chats", "private"),
    ("Archived chats", "archived"),
    ("Pinned chats", "pinned"),
    ("Unread chats", "unread"),
];
const KINDS: [(&str, &str); 11] = [
    ("Photo", "photo"),
    ("Video", "video"),
    ("Voice note", "voice"),
    ("File", "file"),
    ("Link", "link"),
    ("Location", "location"),
    ("Contact", "contact"),
    ("Poll", "poll"),
    ("Sticker", "sticker"),
    ("Quote", "quote"),
    ("Reaction", "reaction"),
];
const FILES: [(&str, &str); 6] = [
    ("PDF", "pdf"),
    ("Word", "doc"),
    ("Excel", "xls"),
    ("Zip", "zip"),
    ("Picture", "jpg"),
    ("Music", "mp3"),
];
const STATES: [(&str, &str); 5] = [
    ("Edited", "edited"),
    ("Deleted", "deleted"),
    ("Without an answer", "unanswered"),
    ("Failed to send", "failed"),
    ("Starred", "starred"),
];
const PERIODS: [(&str, &str); 8] = [
    ("Today", "today"),
    ("Yesterday", "yesterday"),
    ("This week", "this-week"),
    ("Last week", "last-week"),
    ("This month", "this-month"),
    ("Last month", "last-month"),
    ("This year", "this-year"),
    ("Last year", "last-year"),
];
const TIMES: [(&str, &str); 4] = [
    ("Morning", "06:00-12:00"),
    ("Afternoon", "12:00-18:00"),
    ("Evening", "18:00-22:00"),
    ("Night", "22:00-06:00"),
];
const LENGTHS: [(&str, &str); 5] = [
    ("30 seconds", "30s"),
    ("1 minute", "1m"),
    ("2 minutes", "2m"),
    ("5 minutes", "5m"),
    ("10 minutes", "10m"),
];
const ORDERS: [(&str, &str); 2] = [("Newest first", "newest"), ("Oldest first", "oldest")];

/**
 * @name menu
 * @description Every filter of the search with what it does and an example.
 *
 * @example
 * let filters = menu();
 */
pub fn menu() -> Vec<Choice> {
    MENU.iter()
        .map(|(title, note, insert)| Choice {
            title: title.to_string(),
            note: note.to_string(),
            insert: insert.to_string(),
        })
        .collect()
}

/**
 * @name suggest
 * @description The values that fit the filter the cursor is in, or nothing when the cursor is elsewhere or nothing fits.
 *
 * @example
 * let shown = suggest("dinner from:lo", 14, &names, today());
 */
pub fn suggest(
    text: &str,
    cursor: usize,
    names: impl FnOnce() -> Names,
    today: NaiveDate,
) -> Option<Suggestions> {
    let (key, range) = value_at(text, cursor)?;
    let value = &text[range.clone()];
    if value.len() > 1 && value.starts_with('"') && value.ends_with('"') {
        return None;
    }
    let typed = fold(value.trim_start_matches('"'));
    let mut choices = values(key, &typed, names, today);
    choices.retain(|choice| {
        fold(&choice.title).contains(&typed) || fold(&choice.insert).contains(&typed)
    });
    choices.sort_by_key(|choice| {
        let starts = |text: &str| fold(text).trim_start_matches('"').starts_with(&typed);
        !(starts(&choice.title) || starts(&choice.insert))
    });
    choices.truncate(MOST);
    (!choices.is_empty()).then_some(Suggestions {
        key,
        range,
        choices,
    })
}

fn values(key: Key, typed: &str, names: impl FnOnce() -> Names, today: NaiveDate) -> Vec<Choice> {
    let fixed = |list: &[(&str, &str)]| -> Vec<Choice> {
        list.iter()
            .map(|(title, value)| Choice {
                title: title.to_string(),
                note: format!("{}:{value}", key_name(key)),
                insert: value.to_string(),
            })
            .collect()
    };
    match key {
        Key::In => {
            let mut choices = fixed(&PLACES);
            choices.extend(named(key, names().chats));
            choices
        }
        Key::From => {
            let mut choices = fixed(&[("You", "me")]);
            choices.extend(named(key, names().people));
            choices
        }
        Key::To => named(key, names().private),
        Key::Has => fixed(&KINDS),
        Key::File => fixed(&FILES),
        Key::Before | Key::After | Key::On | Key::During => dates(key, typed, today),
        Key::At => fixed(&TIMES),
        Key::Is => fixed(&STATES),
        Key::Longer => fixed(&LENGTHS),
        Key::Sort => fixed(&ORDERS),
    }
}

fn named(key: Key, names: Vec<String>) -> Vec<Choice> {
    names
        .into_iter()
        .filter_map(|name| {
            let insert = written(key, &name)?;
            Some(Choice {
                title: name,
                note: String::new(),
                insert,
            })
        })
        .collect()
}

fn written(key: Key, name: &str) -> Option<String> {
    let name = name.split('"').max_by_key(|part| part.len())?.trim();
    if name.is_empty() {
        return None;
    }
    let reserved = match key {
        Key::In => {
            PLACES
                .iter()
                .any(|(_, value)| value.eq_ignore_ascii_case(name))
                || name.eq_ignore_ascii_case("group")
        }
        Key::From => name.eq_ignore_ascii_case("me"),
        _ => false,
    };
    let plain =
        !reserved && !name.contains(|ch: char| ch.is_whitespace() || matches!(ch, '(' | ')'));
    Some(if plain {
        name.to_string()
    } else {
        format!("\"{name}\"")
    })
}

fn dates(key: Key, typed: &str, today: NaiveDate) -> Vec<Choice> {
    let choice = |title: String, insert: String| Choice {
        title,
        note: format!("{}:{insert}", key_name(key)),
        insert,
    };
    let parts: Vec<&str> = typed.split('-').collect();
    let year = parts[0].parse::<i32>().ok().filter(|_| parts[0].len() == 4);
    let Some(year) = year else {
        return PERIODS
            .iter()
            .map(|(title, value)| choice(title.to_string(), value.to_string()))
            .chain(
                MONTHS
                    .iter()
                    .map(|month| choice(capitalized(month), month.to_string())),
            )
            .chain(
                (0..YEARS)
                    .map(|back| (today.year() - back).to_string())
                    .map(|year| choice(year.clone(), year)),
            )
            .collect();
    };
    let month = parts
        .get(1)
        .filter(|part| part.len() == 2)
        .and_then(|part| part.parse::<u32>().ok());
    let month_title = |month: u32| {
        MONTHS
            .get(month.wrapping_sub(1) as usize)
            .map(|name| format!("{} {year}", capitalized(name)))
    };
    match month.and_then(|month| Some((month, month_title(month)?))) {
        Some((month, title)) => {
            std::iter::once(choice(title.clone(), format!("{year}-{month:02}")))
                .chain(
                    (1..=31)
                        .filter(|day| NaiveDate::from_ymd_opt(year, month, *day).is_some())
                        .map(|day| {
                            choice(
                                format!("{day} {title}"),
                                format!("{year}-{month:02}-{day:02}"),
                            )
                        }),
                )
                .collect()
        }
        None => std::iter::once(choice(year.to_string(), year.to_string()))
            .chain((1..=12).filter_map(|month| {
                Some(choice(month_title(month)?, format!("{year}-{month:02}")))
            }))
            .collect(),
    }
}

fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
