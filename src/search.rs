use std::ops::Range;

use chrono::{Datelike, Days, Months, NaiveDate};
use rusqlite::types::Value;

const MINUTES_PER_DAY: u32 = 24 * 60;
const CHAT_NAME: &str = "COALESCE(NULLIF(c.name, ''), cn.name, '')";
const SENDER_NAME: &str = "COALESCE(NULLIF(n.name, ''), NULLIF(m.sender_name, ''), '')";
const MINUTE_OF_DAY: &str = "(CAST(strftime('%H', m.ts, 'unixepoch', 'localtime') AS INTEGER) * 60 + CAST(strftime('%M', m.ts, 'unixepoch', 'localtime') AS INTEGER))";
pub const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
const INDEXED_LENGTH: usize = 3;
const EXCERPT_LEAD: usize = 10;
const EXCERPT_LENGTH: usize = 200;
const DATE_HINT: &str = "Use a date such as 2026-03-14, today, last-week, march or 2025.";

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Text(String),
    Filter(Filter),
    Not(Box<Node>),
    All(Vec<Node>),
    Any(Vec<Node>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    In(Place),
    From(Person),
    To(String),
    Has(Content),
    File(String),
    Before(Period),
    After(Period),
    Within(Period),
    At { from: u32, to: u32 },
    Is(State),
    Longer(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Chat(String),
    Groups,
    Private,
    Archived,
    Pinned,
    Unread,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Person {
    Me,
    Named(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
    Photo,
    Video,
    Voice,
    File,
    Link,
    Location,
    Contact,
    Poll,
    Sticker,
    Quote,
    Reaction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Period {
    Today,
    Yesterday,
    ThisWeek,
    LastWeek,
    ThisMonth,
    LastMonth,
    ThisYear,
    LastYear,
    Month(u32),
    Year(i32),
    YearMonth(i32, u32),
    Day(NaiveDate),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Edited,
    Deleted,
    Unanswered,
    Failed,
    Starred,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub node: Option<Node>,
    pub sort: Sort,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchError {
    pub message: String,
    pub at: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sql {
    pub clause: String,
    pub params: Vec<Value>,
    pub words: Option<String>,
    pub since: Option<i64>,
    pub until: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub range: Range<usize>,
    pub name: String,
    pub excluded: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Excerpt {
    pub text: String,
    pub marks: Vec<Range<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    In,
    From,
    To,
    Has,
    File,
    Before,
    After,
    On,
    During,
    At,
    Is,
    Longer,
    Sort,
}

const KEYS: [(&str, Key); 13] = [
    ("in", Key::In),
    ("from", Key::From),
    ("to", Key::To),
    ("has", Key::Has),
    ("file", Key::File),
    ("before", Key::Before),
    ("after", Key::After),
    ("on", Key::On),
    ("during", Key::During),
    ("at", Key::At),
    ("is", Key::Is),
    ("longer", Key::Longer),
    ("sort", Key::Sort),
];

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Open,
    Close,
    Or,
    Minus,
    Word(String),
    Filter {
        key: Key,
        value: String,
        quoted: bool,
    },
}

struct Parser<'a> {
    tokens: &'a [(Token, Range<usize>)],
    at: usize,
    end: usize,
    sort: Sort,
}

impl SearchError {
    fn new(message: impl Into<String>, at: Range<usize>) -> Self {
        Self {
            message: message.into(),
            at,
        }
    }
}

/**
 * @name parse
 * @description Reads a typed search into words, filters, exclusions and groups, or says where it is wrong.
 *
 * @example
 * let query = parse("dinner -friday in:family")?;
 */
pub fn parse(text: &str) -> Result<Query, SearchError> {
    let tokens = tokens(text)?;
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
        end: text.len(),
        sort: Sort::Newest,
    };
    let node = parser.any()?;
    if let Some((_, span)) = tokens.get(parser.at) {
        return Err(SearchError::new(
            "This closing bracket has no opening bracket.",
            span.clone(),
        ));
    }
    Ok(Query {
        node,
        sort: parser.sort,
    })
}

/**
 * @name fold
 * @description Lowercases text and drops accents, so that "Café" and "cafe" compare equal.
 *
 * @example
 * assert_eq!(fold("Café"), "cafe");
 */
pub fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for ch in text.chars().flat_map(char::to_lowercase) {
        match ch {
            '\u{300}'..='\u{36f}' => {}
            'ß' => folded.push_str("ss"),
            'æ' => folded.push_str("ae"),
            'œ' => folded.push_str("oe"),
            'þ' => folded.push_str("th"),
            _ => folded.push(plain_letter(ch)),
        }
    }
    folded
}

/**
 * @name find_folded
 * @description Every place where one of the words appears in a text, ignoring capitals and accents. Places that touch become one.
 *
 * @example
 * assert_eq!(find_folded("Lunch at the Café", &["cafe"]), vec![13..18]);
 */
pub fn find_folded(text: &str, words: &[&str]) -> Vec<Range<usize>> {
    let mut folded = String::with_capacity(text.len());
    let mut origin = Vec::with_capacity(text.len());
    for (at, ch) in text.char_indices() {
        folded.push_str(&fold(ch.encode_utf8(&mut [0; 4])));
        origin.resize(folded.len(), at..at + ch.len_utf8());
    }
    let mut found: Vec<Range<usize>> = words
        .iter()
        .map(|word| fold(word))
        .filter(|word| !word.is_empty())
        .flat_map(|word| {
            folded
                .match_indices(word.as_str())
                .map(|(at, word)| origin[at].start..origin[at + word.len() - 1].end)
                .collect::<Vec<_>>()
        })
        .collect();
    found.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for range in found {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/**
 * @name excerpt
 * @description The part of a message around the first word that was searched for, on one line, with the places of all the words in it.
 *
 * @example
 * let shown = excerpt("Dinner on friday?", &["friday"]);
 */
pub fn excerpt(text: &str, words: &[&str]) -> Excerpt {
    let flat = text.replace(['\n', '\r'], " ");
    let first = find_folded(&flat, words).first().map_or(0, |range| range.start);
    let skip = flat[..first].chars().count().saturating_sub(EXCERPT_LEAD);
    let shown: String = flat.chars().skip(skip).take(EXCERPT_LENGTH).collect();
    let text = if skip > 0 { format!("…{shown}") } else { shown };
    Excerpt {
        marks: find_folded(&text, words),
        text,
    }
}

/**
 * @name labels
 * @description The finished filters in a typed search, with what they mean in words. A filter counts as finished once something follows it.
 *
 * @example
 * let shown = labels("dinner -from:lotte ");
 */
pub fn labels(text: &str) -> Vec<Label> {
    let (found, _) = scan(text);
    found
        .iter()
        .enumerate()
        .filter(|(_, (_, span))| span.end < text.len())
        .filter_map(|(ix, (token, span))| {
            let Token::Filter { key, value, quoted } = token else {
                return None;
            };
            let mut sort = Sort::Newest;
            let name = match filter(*key, value, *quoted, span.clone(), &mut sort).ok()? {
                Some(filter) => filter.describe(),
                None => sort.name().into(),
            };
            let minus = ix
                .checked_sub(1)
                .and_then(|before| found.get(before))
                .filter(|(before, at)| *before == Token::Minus && at.end == span.start && *key != Key::Sort);
            Some(Label {
                range: minus.map_or(span.start, |(_, at)| at.start)..span.end,
                name: if minus.is_some() { format!("not {name}") } else { name },
                excluded: minus.is_some(),
            })
        })
        .collect()
}

/**
 * @name value_at
 * @description The filter whose value the cursor is in, with the place of that value in the search, including an opening quote.
 *
 * @example
 * assert_eq!(value_at("dinner from:lo", 14), Some((Key::From, 12..14)));
 */
pub fn value_at(text: &str, cursor: usize) -> Option<(Key, Range<usize>)> {
    let mut at = 0;
    while let Some(ch) = text[at..].chars().next() {
        match ch {
            '"' => at = closing_quote(text, at).unwrap_or(text.len()),
            _ if ch.is_whitespace() || matches!(ch, '(' | ')' | '-') => at += ch.len_utf8(),
            _ => {
                let end = word_end(text, at);
                let key = text[at..end]
                    .split_once(':')
                    .and_then(|(name, _)| Some((key_named(name)?, at + name.len() + 1)));
                at = end;
                let Some((key, start)) = key else {
                    continue;
                };
                if start == end && text[end..].starts_with('"') {
                    at = closing_quote(text, end).unwrap_or(text.len());
                }
                if (start..=at).contains(&cursor) {
                    return Some((key, start..at));
                }
            }
        }
        if at > cursor {
            return None;
        }
    }
    None
}

impl Query {
    /**
     * @name is_plain
     * @description Whether the search is only words, which also match chat names, without filters or other syntax.
     *
     * @example
     * assert!(parse("dinner plans")?.is_plain());
     */
    pub fn is_plain(&self) -> bool {
        self.sort == Sort::Newest
            && match &self.node {
                None | Some(Node::Text(_)) => true,
                Some(Node::All(nodes)) => nodes.iter().all(|node| matches!(node, Node::Text(_))),
                Some(_) => false,
            }
    }

    /**
     * @name words
     * @description A search for messages with all the typed words, where nothing is read as a filter.
     *
     * @example
     * assert!(Query::words("from:lotte dinner").is_plain());
     */
    pub fn words(text: &str) -> Self {
        let words: Vec<Node> = text.split_whitespace().map(|word| Node::Text(word.to_string())).collect();
        Self {
            node: (!words.is_empty()).then_some(Node::All(words)),
            sort: Sort::Newest,
        }
    }

    /**
     * @name terms
     * @description The words and phrases the results contain, to mark them in their preview.
     *
     * @example
     * assert_eq!(parse("-friday dinner")?.terms(), ["dinner"]);
     */
    pub fn terms(&self) -> Vec<&str> {
        let mut terms = Vec::new();
        if let Some(node) = &self.node {
            node.collect_terms(&mut terms);
        }
        terms
    }

    /**
     * @name reaches_before
     * @description Whether a date in the search asks for messages from before a day, such as the day of the oldest stored message.
     *
     * @example
     * let incomplete = parse("after:2020")?.reaches_before(oldest, today());
     */
    pub fn reaches_before(&self, day: NaiveDate, today: NaiveDate) -> bool {
        self.node.as_ref().is_some_and(|node| node.reaches_before(day, today))
    }

    /**
     * @name to_sql
     * @description Turns the search into a WHERE clause over messages m, chats c, chat names cn and sender names n, with every typed value as a bound parameter. Words of three or more characters also become a query for the text index, in words. Dates count from today, with start_of giving the first second of a local day.
     *
     * @example
     * let sql = parse("from:me")?.to_sql(today(), start_of_day);
     */
    pub fn to_sql(&self, today: NaiveDate, start_of: impl Fn(NaiveDate) -> i64) -> Option<Sql> {
        let node = self.node.as_ref()?;
        let mut sql = Sql {
            clause: String::new(),
            params: Vec::new(),
            words: node.index_query(),
            since: None,
            until: None,
        };
        node.limit_dates(&mut sql, today, &start_of);
        if !node.asks_deleted() {
            sql.push("m.revoked = 0 AND ");
        }
        sql.push("(");
        node.write(&mut sql, today, &start_of);
        sql.push(")");
        Some(sql)
    }

    /**
     * @name describe
     * @description Says in words what the search looks for, such as "Messages from Lotte, with a photo".
     *
     * @example
     * assert_eq!(parse("from:me")?.describe(), "Messages from you");
     */
    pub fn describe(&self) -> String {
        let parts = match &self.node {
            None => return String::new(),
            Some(Node::All(nodes)) => nodes
                .iter()
                .map(Node::describe)
                .collect::<Vec<_>>()
                .join(", "),
            Some(node) => node.describe(),
        };
        match self.sort {
            Sort::Newest => format!("Messages {parts}"),
            Sort::Oldest => format!("Messages {parts}, oldest first"),
        }
    }
}

impl Sort {
    fn name(self) -> &'static str {
        match self {
            Sort::Newest => "newest first",
            Sort::Oldest => "oldest first",
        }
    }
}

impl Period {
    /**
     * @name days
     * @description The first day of the period and the day after its last, counted from today.
     *
     * @example
     * let (first, after) = Period::Yesterday.days(today());
     */
    pub fn days(self, today: NaiveDate) -> (NaiveDate, NaiveDate) {
        let monday = shift(today, -i64::from(today.weekday().num_days_from_monday()));
        match self {
            Period::Today => (today, shift(today, 1)),
            Period::Yesterday => (shift(today, -1), today),
            Period::ThisWeek => (monday, shift(monday, 7)),
            Period::LastWeek => (shift(monday, -7), monday),
            Period::ThisMonth => month_span(today.year(), today.month()),
            Period::LastMonth => {
                let this = first_day(today.year(), today.month());
                (
                    this.checked_sub_months(Months::new(1)).unwrap_or(this),
                    this,
                )
            }
            Period::ThisYear => year_span(today.year()),
            Period::LastYear => year_span(today.year() - 1),
            Period::Month(month) => {
                let year = if month <= today.month() {
                    today.year()
                } else {
                    today.year() - 1
                };
                month_span(year, month)
            }
            Period::Year(year) => year_span(year),
            Period::YearMonth(year, month) => month_span(year, month),
            Period::Day(day) => (day, shift(day, 1)),
        }
    }

    fn name(self) -> String {
        match self {
            Period::Today => "today".into(),
            Period::Yesterday => "yesterday".into(),
            Period::ThisWeek => "this week".into(),
            Period::LastWeek => "last week".into(),
            Period::ThisMonth => "this month".into(),
            Period::LastMonth => "last month".into(),
            Period::ThisYear => "this year".into(),
            Period::LastYear => "last year".into(),
            Period::Month(month) => month_name(month),
            Period::Year(year) => year.to_string(),
            Period::YearMonth(year, month) => format!("{} {year}", month_name(month)),
            Period::Day(day) => format!("{} {} {}", day.day(), month_name(day.month()), day.year()),
        }
    }
}

impl Node {
    fn collect_terms<'a>(&'a self, terms: &mut Vec<&'a str>) {
        match self {
            Node::Text(text) => terms.push(text),
            Node::All(nodes) | Node::Any(nodes) => nodes.iter().for_each(|node| node.collect_terms(terms)),
            Node::Filter(_) | Node::Not(_) => {}
        }
    }

    fn reaches_before(&self, day: NaiveDate, today: NaiveDate) -> bool {
        match self {
            Node::Filter(Filter::Before(_)) => true,
            Node::Filter(Filter::After(period) | Filter::Within(period)) => period.days(today).0 < day,
            Node::All(nodes) | Node::Any(nodes) => nodes.iter().any(|node| node.reaches_before(day, today)),
            Node::Text(_) | Node::Filter(_) | Node::Not(_) => false,
        }
    }

    fn index_query(&self) -> Option<String> {
        match self {
            Node::Text(text) => {
                let text = fold(text);
                (text.chars().count() >= INDEXED_LENGTH && !text.contains('\0'))
                    .then(|| format!("\"{}\"", text.replace('"', "\"\"")))
            }
            Node::All(nodes) => {
                let sides: Vec<String> = nodes.iter().filter_map(Node::index_query).collect();
                (!sides.is_empty()).then(|| format!("({})", sides.join(" AND ")))
            }
            Node::Any(nodes) => {
                let sides: Vec<String> = nodes.iter().map(Node::index_query).collect::<Option<_>>()?;
                Some(format!("({})", sides.join(" OR ")))
            }
            Node::Filter(_) | Node::Not(_) => None,
        }
    }

    fn limit_dates(&self, sql: &mut Sql, today: NaiveDate, start_of: &dyn Fn(NaiveDate) -> i64) {
        let (since, until) = match self {
            Node::All(nodes) => {
                nodes.iter().for_each(|node| {
                    if matches!(node, Node::Filter(_)) {
                        node.limit_dates(sql, today, start_of);
                    }
                });
                return;
            }
            Node::Filter(Filter::Before(period)) => (None, Some(period.days(today).0)),
            Node::Filter(Filter::After(period)) => (Some(period.days(today).0), None),
            Node::Filter(Filter::Within(period)) => {
                let (first, after) = period.days(today);
                (Some(first), Some(after))
            }
            _ => return,
        };
        if let Some(since) = since.map(start_of) {
            sql.since = Some(sql.since.map_or(since, |known| known.max(since)));
        }
        if let Some(until) = until.map(start_of) {
            sql.until = Some(sql.until.map_or(until, |known| known.min(until)));
        }
    }

    fn asks_deleted(&self) -> bool {
        match self {
            Node::Filter(Filter::Is(State::Deleted)) => true,
            Node::All(nodes) | Node::Any(nodes) => nodes.iter().any(Node::asks_deleted),
            Node::Text(_) | Node::Filter(_) | Node::Not(_) => false,
        }
    }

    fn write(&self, sql: &mut Sql, today: NaiveDate, start_of: &dyn Fn(NaiveDate) -> i64) {
        match self {
            Node::Text(text) => sql.contains("m.text", text),
            Node::Filter(filter) => filter.write(sql, today, start_of),
            Node::Not(inner) => {
                sql.push("NOT COALESCE((");
                inner.write(sql, today, start_of);
                sql.push("), 0)");
            }
            Node::All(nodes) => sql.join(nodes, " AND ", today, start_of),
            Node::Any(nodes) => sql.join(nodes, " OR ", today, start_of),
        }
    }

    fn describe(&self) -> String {
        match self {
            Node::Text(text) => format!("with \"{text}\""),
            Node::Filter(filter) => filter.describe(),
            Node::Not(inner) => match inner.as_ref() {
                Node::Text(text) => format!("without \"{text}\""),
                other => format!("not {}", other.describe()),
            },
            Node::All(nodes) => nodes
                .iter()
                .map(Node::describe)
                .collect::<Vec<_>>()
                .join(" and "),
            Node::Any(nodes) => format!(
                "either {}",
                nodes
                    .iter()
                    .map(Node::describe)
                    .collect::<Vec<_>>()
                    .join(" or ")
            ),
        }
    }
}

impl Filter {
    fn either_key(&self) -> Option<&'static str> {
        Some(match self {
            Filter::In(_) => "in",
            Filter::From(_) => "from",
            Filter::To(_) => "to",
            Filter::Has(_) => "has",
            Filter::File(_) => "file",
            Filter::Within(_) => "on",
            Filter::At { .. } => "at",
            Filter::Is(_) => "is",
            Filter::Before(_) | Filter::After(_) | Filter::Longer(_) => return None,
        })
    }

    fn write(&self, sql: &mut Sql, today: NaiveDate, start_of: &dyn Fn(NaiveDate) -> i64) {
        match self {
            Filter::In(place) => {
                sql.push(
                    "m.chat IN (SELECT c.jid FROM chats c LEFT JOIN names cn ON cn.jid = c.jid WHERE ",
                );
                match place {
                    Place::Chat(name) => sql.name_matches(CHAT_NAME, "c.jid", name),
                    Place::Groups => sql.push("c.is_group = 1"),
                    Place::Private => sql.push("c.is_group = 0"),
                    Place::Archived => sql.push("c.archived = 1"),
                    Place::Pinned => sql.push("c.pinned = 1"),
                    Place::Unread => sql.push("c.unread > 0"),
                }
                sql.push(")");
            }
            Filter::From(Person::Me) => sql.push("m.from_me = 1"),
            Filter::From(Person::Named(name)) => {
                sql.push("m.from_me = 0 AND (");
                sql.name_matches(SENDER_NAME, "m.sender", name);
                sql.push(" OR (COALESCE(c.is_group, 0) = 0 AND ");
                sql.name_matches(CHAT_NAME, "m.chat", name);
                sql.push("))");
            }
            Filter::To(name) => {
                sql.push("m.from_me = 1 AND COALESCE(c.is_group, 0) = 0 AND ");
                sql.name_matches(CHAT_NAME, "m.chat", name);
            }
            Filter::Has(content) => sql.push(content.clause()),
            Filter::File(name) => {
                sql.push("m.media = 'file' AND ");
                sql.contains("m.media_meta", name);
            }
            Filter::Before(period) => {
                sql.push("m.ts < ");
                sql.bind(Value::Integer(start_of(period.days(today).0)));
            }
            Filter::After(period) => {
                sql.push("m.ts >= ");
                sql.bind(Value::Integer(start_of(period.days(today).0)));
            }
            Filter::Within(period) => {
                let (first, after) = period.days(today);
                sql.push("m.ts >= ");
                sql.bind(Value::Integer(start_of(first)));
                sql.push(" AND m.ts < ");
                sql.bind(Value::Integer(start_of(after)));
            }
            Filter::At { from, to } => {
                sql.push(MINUTE_OF_DAY);
                sql.push(" >= ");
                sql.bind(Value::Integer(i64::from(*from)));
                sql.push(if from < to { " AND " } else { " OR " });
                sql.push(MINUTE_OF_DAY);
                sql.push(" < ");
                sql.bind(Value::Integer(i64::from(*to)));
            }
            Filter::Is(State::Edited) => sql.push("m.edited = 1"),
            Filter::Is(State::Deleted) => sql.push("m.revoked = 1"),
            Filter::Is(State::Failed) => sql.push("m.from_me = 1 AND m.delivery = 4"),
            Filter::Is(State::Unanswered) => sql.push(
                "m.from_me = 0 AND NOT EXISTS (SELECT 1 FROM messages reply
                 WHERE reply.chat = m.chat AND reply.from_me = 1 AND reply.ts >= m.ts)",
            ),
            Filter::Is(State::Starred) => {
                sql.push("(m.chat, m.wire_id) IN (SELECT chat, wire_id FROM stars WHERE starred = 1)")
            }
            Filter::Longer(seconds) => {
                sql.push("m.media IN ('voice', 'video') AND CAST(m.media_meta AS INTEGER) > ");
                sql.bind(Value::Integer(i64::from(*seconds)));
            }
        }
    }

    fn describe(&self) -> String {
        match self {
            Filter::In(Place::Chat(name)) => format!("in {name}"),
            Filter::In(Place::Groups) => "in groups".into(),
            Filter::In(Place::Private) => "in private chats".into(),
            Filter::In(Place::Archived) => "in archived chats".into(),
            Filter::In(Place::Pinned) => "in pinned chats".into(),
            Filter::In(Place::Unread) => "in unread chats".into(),
            Filter::From(Person::Me) => "from you".into(),
            Filter::From(Person::Named(name)) => format!("from {name}"),
            Filter::To(name) => format!("to {name}"),
            Filter::Has(content) => content.describe().into(),
            Filter::File(name) => format!("with a file named like {name}"),
            Filter::Before(period) => format!("before {}", period.name()),
            Filter::After(period) => format!("after {}", period.name()),
            Filter::Within(period) => match period {
                Period::Day(_) => format!("on {}", period.name()),
                Period::Month(_) | Period::Year(_) | Period::YearMonth(..) => {
                    format!("in {}", period.name())
                }
                _ => period.name(),
            },
            Filter::At { from, to } => format!("between {} and {}", clock(*from), clock(*to)),
            Filter::Is(State::Edited) => "edited".into(),
            Filter::Is(State::Deleted) => "deleted".into(),
            Filter::Is(State::Unanswered) => "without an answer".into(),
            Filter::Is(State::Failed) => "that failed to send".into(),
            Filter::Is(State::Starred) => "with a star".into(),
            Filter::Longer(seconds) => format!("longer than {}", length(*seconds)),
        }
    }
}

impl Content {
    fn clause(self) -> &'static str {
        match self {
            Content::Photo => "m.media = 'photo'",
            Content::Video => "m.media = 'video'",
            Content::Voice => "m.media = 'voice'",
            Content::File => "m.media = 'file'",
            Content::Location => "m.media = 'location'",
            Content::Contact => "m.media = 'contact'",
            Content::Poll => "m.media = 'poll'",
            Content::Sticker => "m.media = 'sticker'",
            Content::Link => {
                "m.link_title IS NOT NULL OR instr(lower(m.text), 'http://') > 0
                 OR instr(lower(m.text), 'https://') > 0 OR instr(lower(m.text), 'www.') > 0"
            }
            Content::Quote => "COALESCE(m.quote_id, '') <> ''",
            Content::Reaction => {
                "EXISTS (SELECT 1 FROM reactions r WHERE r.chat = m.chat AND r.target = m.wire_id)"
            }
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Content::Photo => "with a photo",
            Content::Video => "with a video",
            Content::Voice => "with a voice note",
            Content::File => "with a file",
            Content::Link => "with a link",
            Content::Location => "with a location",
            Content::Contact => "with a contact",
            Content::Poll => "with a poll",
            Content::Sticker => "with a sticker",
            Content::Quote => "that quote a message",
            Content::Reaction => "with a reaction",
        }
    }
}

impl Sql {
    fn push(&mut self, text: &str) {
        self.clause.push_str(text);
    }

    fn bind(&mut self, value: Value) {
        self.clause.push('?');
        self.params.push(value);
    }

    fn contains(&mut self, column: &str, needle: &str) {
        self.push("instr(fold(");
        self.push(column);
        self.push("), ");
        self.bind(Value::Text(fold(needle)));
        self.push(") > 0");
    }

    fn name_matches(&mut self, name: &str, jid: &str, needle: &str) {
        let digits: String = needle.chars().filter(char::is_ascii_digit).collect();
        self.push("(");
        self.contains(name, needle);
        if !digits.is_empty() && !needle.chars().any(char::is_alphabetic) {
            self.push(" OR instr(");
            self.push(jid);
            self.push(", ");
            self.bind(Value::Text(digits));
            self.push(") > 0");
        }
        self.push(")");
    }

    fn join(
        &mut self,
        nodes: &[Node],
        separator: &str,
        today: NaiveDate,
        start_of: &dyn Fn(NaiveDate) -> i64,
    ) {
        for (ix, node) in nodes.iter().enumerate() {
            if ix > 0 {
                self.push(separator);
            }
            self.push("(");
            node.write(self, today, start_of);
            self.push(")");
        }
    }
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|(token, _)| token)
    }

    fn span(&self) -> Range<usize> {
        self.tokens
            .get(self.at)
            .map_or(self.end..self.end, |(_, span)| span.clone())
    }

    fn any(&mut self) -> Result<Option<Node>, SearchError> {
        let first = self.all()?;
        let nothing_before = first.is_none();
        let mut sides: Vec<Node> = first.into_iter().collect();
        while self.peek() == Some(&Token::Or) {
            let span = self.span();
            self.at += 1;
            if nothing_before {
                return Err(SearchError::new("Type something before OR.", span));
            }
            match self.all()? {
                Some(side) => sides.push(side),
                None => return Err(SearchError::new("Type something after OR.", span)),
            }
        }
        Ok(match sides.len() {
            0 => None,
            1 => sides.pop(),
            _ => Some(Node::Any(sides)),
        })
    }

    fn all(&mut self) -> Result<Option<Node>, SearchError> {
        let mut parts = Vec::new();
        while let Some(token) = self.peek() {
            if matches!(token, Token::Or | Token::Close) {
                break;
            }
            parts.extend(self.unary()?);
        }
        Ok(combine(parts))
    }

    fn unary(&mut self) -> Result<Option<Node>, SearchError> {
        if self.peek() != Some(&Token::Minus) {
            return self.primary();
        }
        let span = self.span();
        self.at += 1;
        if matches!(self.peek(), None | Some(Token::Or | Token::Close)) {
            return Err(SearchError::new("Type what to leave out after -.", span));
        }
        Ok(self.unary()?.map(|node| Node::Not(Box::new(node))))
    }

    fn primary(&mut self) -> Result<Option<Node>, SearchError> {
        let Some((token, span)) = self.tokens.get(self.at).cloned() else {
            return Ok(None);
        };
        self.at += 1;
        match token {
            Token::Open => {
                let inner = self.any()?;
                if self.peek() != Some(&Token::Close) {
                    return Err(SearchError::new("Add the closing bracket.", span));
                }
                self.at += 1;
                match inner {
                    Some(inner) => Ok(Some(inner)),
                    None => Err(SearchError::new(
                        "Type something between the brackets.",
                        span,
                    )),
                }
            }
            Token::Word(word) => Ok((!word.trim().is_empty()).then_some(Node::Text(word))),
            Token::Filter { key, value, quoted } => {
                Ok(filter(key, &value, quoted, span, &mut self.sort)?.map(Node::Filter))
            }
            Token::Close | Token::Or | Token::Minus => {
                Err(SearchError::new("Type a word here.", span))
            }
        }
    }
}

fn tokens(text: &str) -> Result<Vec<(Token, Range<usize>)>, SearchError> {
    match scan(text) {
        (found, None) => Ok(found),
        (_, Some(error)) => Err(error),
    }
}

fn scan(text: &str) -> (Vec<(Token, Range<usize>)>, Option<SearchError>) {
    let mut found = Vec::new();
    let error = scan_into(text, &mut found).err();
    (found, error)
}

fn scan_into(text: &str, found: &mut Vec<(Token, Range<usize>)>) -> Result<(), SearchError> {
    let mut at = 0;
    while let Some(ch) = text[at..].chars().next() {
        let start = at;
        if ch.is_whitespace() {
            at += ch.len_utf8();
            continue;
        }
        match ch {
            '(' | ')' => {
                at += 1;
                found.push((
                    if ch == '(' { Token::Open } else { Token::Close },
                    start..at,
                ));
            }
            '"' => {
                let (phrase, end) = quoted(text, start)?;
                at = end;
                found.push((Token::Word(phrase), start..at));
            }
            '-' => {
                at += 1;
                if text[at..].chars().next().is_none_or(char::is_whitespace) {
                    return Err(SearchError::new(
                        "Type what to leave out after -.",
                        start..at,
                    ));
                }
                found.push((Token::Minus, start..at));
            }
            _ => {
                let end = word_end(text, at);
                let word = &text[at..end];
                at = end;
                let filter = word
                    .split_once(':')
                    .and_then(|(name, value)| Some((key_named(name)?, value)));
                let token = match filter {
                    Some((key, "")) if text[at..].starts_with('"') => {
                        let (value, end) = quoted(text, at)?;
                        at = end;
                        Token::Filter {
                            key,
                            value,
                            quoted: true,
                        }
                    }
                    Some((key, value)) => Token::Filter {
                        key,
                        value: value.to_string(),
                        quoted: false,
                    },
                    None if word == "OR" => Token::Or,
                    None => Token::Word(word.to_string()),
                };
                found.push((token, start..at));
            }
        }
    }
    Ok(())
}

fn word_end(text: &str, at: usize) -> usize {
    text[at..]
        .find(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '"'))
        .map_or(text.len(), |len| at + len)
}

fn closing_quote(text: &str, open: usize) -> Option<usize> {
    text[open + 1..].find('"').map(|len| open + len + 2)
}

fn quoted(text: &str, open: usize) -> Result<(String, usize), SearchError> {
    let from = open + 1;
    match text[from..].find('"') {
        Some(len) => Ok((text[from..from + len].to_string(), from + len + 1)),
        None => Err(SearchError::new("Add the closing quote.", open..text.len())),
    }
}

fn key_named(name: &str) -> Option<Key> {
    KEYS.iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        .map(|(_, key)| *key)
}

/**
 * @name key_name
 * @description The name of a filter as it is typed, without the colon.
 *
 * @example
 * assert_eq!(key_name(Key::From), "from");
 */
pub fn key_name(key: Key) -> &'static str {
    KEYS.iter()
        .find(|(_, known)| *known == key)
        .map_or("", |(name, _)| *name)
}

fn combine(parts: Vec<Node>) -> Option<Node> {
    let mut groups: Vec<(Option<&'static str>, Vec<Node>)> = Vec::new();
    for part in parts {
        let key = match &part {
            Node::Filter(filter) => filter.either_key(),
            _ => None,
        };
        match key.and_then(|key| groups.iter().position(|(known, _)| *known == Some(key))) {
            Some(ix) => groups[ix].1.push(part),
            None => groups.push((key, vec![part])),
        }
    }
    let mut nodes: Vec<Node> = groups
        .into_iter()
        .map(|(_, mut nodes)| {
            if nodes.len() == 1 {
                nodes.remove(0)
            } else {
                Node::Any(nodes)
            }
        })
        .collect();
    match nodes.len() {
        0 => None,
        1 => nodes.pop(),
        _ => Some(Node::All(nodes)),
    }
}

fn filter(
    key: Key,
    value: &str,
    quoted: bool,
    span: Range<usize>,
    sort: &mut Sort,
) -> Result<Option<Filter>, SearchError> {
    let name = key_name(key);
    let value = value.trim();
    if value.is_empty() {
        let wanted = match key {
            Key::In => "a chat",
            Key::From => "a name or me",
            Key::To => "a name",
            Key::Has => "a kind such as photo",
            Key::File => "part of a file name",
            Key::Before | Key::After | Key::On | Key::During => "a date",
            Key::At => "a time",
            Key::Is => "edited, deleted, unanswered, failed or starred",
            Key::Longer => "a length such as 2m",
            Key::Sort => "newest or oldest",
        };
        return Err(SearchError::new(
            format!("Type {wanted} after {name}:"),
            span,
        ));
    }
    let lower = value.to_lowercase();
    let unknown =
        |hint: &str| SearchError::new(format!("{name}:{value} is not known. {hint}"), span.clone());
    Ok(Some(match key {
        Key::In if quoted => Filter::In(Place::Chat(value.to_string())),
        Key::In => Filter::In(match lower.as_str() {
            "group" | "groups" => Place::Groups,
            "private" => Place::Private,
            "archived" => Place::Archived,
            "pinned" => Place::Pinned,
            "unread" => Place::Unread,
            _ => Place::Chat(value.to_string()),
        }),
        Key::From if !quoted && lower == "me" => Filter::From(Person::Me),
        Key::From => Filter::From(Person::Named(value.to_string())),
        Key::To => Filter::To(value.to_string()),
        Key::Has => Filter::Has(content(&lower).ok_or_else(|| {
            unknown("Try photo, video, voice, file, link, location, contact, poll, sticker, quote or reaction.")
        })?),
        Key::File => match value.trim_start_matches('.') {
            "" => return Err(unknown("Type part of a file name, such as pdf.")),
            part => Filter::File(part.to_string()),
        },
        Key::Before => Filter::Before(period(&lower).ok_or_else(|| unknown(DATE_HINT))?),
        Key::After => Filter::After(period(&lower).ok_or_else(|| unknown(DATE_HINT))?),
        Key::On | Key::During => Filter::Within(period(&lower).ok_or_else(|| unknown(DATE_HINT))?),
        Key::At => {
            let (from, to) =
                time_range(&lower).ok_or_else(|| unknown("Use a time such as 22:00 or 22:00-06:00."))?;
            Filter::At { from, to }
        }
        Key::Is => Filter::Is(match lower.as_str() {
            "edited" => State::Edited,
            "deleted" => State::Deleted,
            "unanswered" => State::Unanswered,
            "failed" => State::Failed,
            "starred" => State::Starred,
            _ => return Err(unknown("Try edited, deleted, unanswered, failed or starred.")),
        }),
        Key::Longer => Filter::Longer(seconds(&lower).ok_or_else(|| unknown("Use a length such as 2m or 90s."))?),
        Key::Sort => {
            *sort = match lower.as_str() {
                "newest" => Sort::Newest,
                "oldest" => Sort::Oldest,
                _ => return Err(unknown("Try newest or oldest.")),
            };
            return Ok(None);
        }
    }))
}

fn content(value: &str) -> Option<Content> {
    Some(match value.trim_end_matches('s') {
        "photo" | "image" | "picture" => Content::Photo,
        "video" | "gif" => Content::Video,
        "voice" | "audio" | "voice-note" => Content::Voice,
        "file" | "document" | "doc" => Content::File,
        "link" | "url" => Content::Link,
        "location" => Content::Location,
        "contact" => Content::Contact,
        "poll" => Content::Poll,
        "sticker" => Content::Sticker,
        "quote" | "reply" => Content::Quote,
        "reaction" => Content::Reaction,
        _ => return None,
    })
}

fn period(value: &str) -> Option<Period> {
    Some(match value {
        "today" => Period::Today,
        "yesterday" => Period::Yesterday,
        "this-week" => Period::ThisWeek,
        "last-week" => Period::LastWeek,
        "this-month" => Period::ThisMonth,
        "last-month" => Period::LastMonth,
        "this-year" => Period::ThisYear,
        "last-year" => Period::LastYear,
        _ => {
            if let Some(month) = month_named(value) {
                return Some(Period::Month(month));
            }
            let parts: Vec<&str> = value.split('-').collect();
            let numbers = parts
                .iter()
                .map(|part| {
                    (!part.is_empty()
                        && part.len() <= 4
                        && part.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| part.parse::<u32>().ok())
                    .flatten()
                })
                .collect::<Option<Vec<u32>>>()?;
            if parts[0].len() != 4 || !(1970..=2999).contains(&numbers[0]) {
                return None;
            }
            let year = numbers[0] as i32;
            match numbers[1..] {
                [] => Period::Year(year),
                [month] if (1..=12).contains(&month) => Period::YearMonth(year, month),
                [month, day] => Period::Day(NaiveDate::from_ymd_opt(year, month, day)?),
                _ => return None,
            }
        }
    })
}

fn month_named(value: &str) -> Option<u32> {
    MONTHS
        .iter()
        .position(|month| *month == value || (value.len() == 3 && month.starts_with(value)))
        .map(|ix| ix as u32 + 1)
}

fn month_name(month: u32) -> String {
    let name = MONTHS
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("");
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn time_range(value: &str) -> Option<(u32, u32)> {
    match value.split_once('-') {
        Some((from, to)) => {
            let (from, to) = (minute(from)?, minute(to)?);
            (from != to).then_some((from, to))
        }
        None => {
            let from = minute(value)?;
            Some((from, (from + 60) % MINUTES_PER_DAY))
        }
    }
}

fn minute(value: &str) -> Option<u32> {
    let (hour, minute) = value.split_once(':').unwrap_or((value, "0"));
    let number = |part: &str| {
        (!part.is_empty() && part.len() <= 2 && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u32>().ok())
            .flatten()
    };
    let (hour, minute) = (number(hour)?, number(minute)?);
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

fn seconds(value: &str) -> Option<u32> {
    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        return value.parse().ok();
    }
    let mut total: u32 = 0;
    let mut number = String::new();
    let mut counted = false;
    for ch in value.chars() {
        if ch.is_ascii_digit() {
            number.push(ch);
            continue;
        }
        let unit: u32 = match ch {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        let amount: u32 = number.parse().ok()?;
        total = total.checked_add(amount.checked_mul(unit)?)?;
        number.clear();
        counted = true;
    }
    (counted && number.is_empty()).then_some(total)
}

fn clock(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn length(seconds: u32) -> String {
    let (minutes, rest) = (seconds / 60, seconds % 60);
    match (minutes, rest) {
        (0, _) => count(rest, "second"),
        (_, 0) => count(minutes, "minute"),
        _ => format!("{} and {}", count(minutes, "minute"), count(rest, "second")),
    }
}

fn count(amount: u32, unit: &str) -> String {
    if amount == 1 {
        format!("1 {unit}")
    } else {
        format!("{amount} {unit}s")
    }
}

fn first_day(year: i32, month: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, 1).unwrap_or_default()
}

fn month_span(year: i32, month: u32) -> (NaiveDate, NaiveDate) {
    let first = first_day(year, month);
    (
        first,
        first.checked_add_months(Months::new(1)).unwrap_or(first),
    )
}

fn year_span(year: i32) -> (NaiveDate, NaiveDate) {
    (first_day(year, 1), first_day(year + 1, 1))
}

fn shift(day: NaiveDate, days: i64) -> NaiveDate {
    let moved = if days >= 0 {
        day.checked_add_days(Days::new(days.unsigned_abs()))
    } else {
        day.checked_sub_days(Days::new(days.unsigned_abs()))
    };
    moved.unwrap_or(day)
}

fn plain_letter(ch: char) -> char {
    match ch {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' | 'ð' => 'd',
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
        'ţ' | 'ť' | 'ŧ' | 'ț' => 't',
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => ch,
    }
}
