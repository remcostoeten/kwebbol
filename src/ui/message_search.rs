use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use gpui_kit::*;

use crate::db::{Cancel, FoundMessage};
use crate::model::{ChatId, Timestamp, local_time, today};
use crate::palette::*;
use crate::search::{Excerpt, Query, excerpt};
use crate::store::Store;

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);
const MESSAGE_RESULTS: usize = 50;
const MESSAGE_QUERY_MIN: usize = 2;

#[derive(Clone)]
pub struct Found {
    pub chat: ChatId,
    pub wire_id: String,
    pub sender: SharedString,
    pub sent_at: Timestamp,
    pub snippet: Excerpt,
}

pub struct MessageSearch {
    store: Entity<Store>,
    query: Query,
    found: Vec<Found>,
    last: Option<FoundMessage>,
    more: bool,
    total: Option<usize>,
    oldest: Option<NaiveDate>,
    running: Cancel,
    generation: u64,
}

impl MessageSearch {
    pub fn new(store: Entity<Store>) -> Self {
        Self {
            store,
            query: Query::default(),
            found: Vec::new(),
            last: None,
            more: false,
            total: None,
            oldest: None,
            running: Cancel::default(),
            generation: 0,
        }
    }

    pub fn found(&self) -> &[Found] {
        &self.found
    }

    /**
     * @name run
     * @description Searches the messages of every chat in the background and notifies when results arrive. Plain words that are too short find nothing.
     *
     * @example
     * messages.update(cx, |messages, cx| messages.run(parse("from:me dinner")?, cx));
     */
    pub fn run(&mut self, query: Query, cx: &mut Context<Self>) {
        self.running.cancel();
        self.running = Cancel::default();
        self.generation = self.generation.wrapping_add(1);
        self.more = false;
        self.total = None;
        self.query = query;
        let typed: usize = self.query.terms().iter().map(|term| term.chars().count()).sum();
        if self.query.node.is_none() || (self.query.is_plain() && typed < MESSAGE_QUERY_MIN) {
            self.found.clear();
            self.last = None;
            return;
        }
        self.load_page(None, cx);
    }

    /**
     * @name load_more
     * @description Adds the next results when there are more of them.
     *
     * @example
     * messages.update(cx, |messages, cx| messages.load_more(cx));
     */
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.more {
            self.more = false;
            let last = self.last.take();
            self.load_page(last, cx);
        }
    }

    fn load_page(&mut self, after: Option<FoundMessage>, cx: &mut Context<Self>) {
        let generation = self.generation;
        let query = self.query.clone();
        let running = self.running.clone();
        let today = today();
        let path = self.store.read(cx).database_path().to_path_buf();
        cx.spawn(async move |this, cx| {
            let first = after.is_none();
            if first {
                cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            }
            let current = this.update(cx, |this, _| this.generation == generation).unwrap_or(false);
            if !current {
                return;
            }
            let result = {
                let (path, query, running) = (path.clone(), query.clone(), running.clone());
                cx.background_executor()
                    .spawn(async move {
                        crate::db::read_until_cancelled(&path, &running, |db| {
                            crate::db::search_all_messages(db, &query, today, after.as_ref(), MESSAGE_RESULTS)
                        })
                    })
                    .await
            };
            let full = this
                .update(cx, |this, cx| this.show_page(result, generation, first, cx))
                .unwrap_or(false);
            if !first {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::db::read_until_cancelled(&path, &running, |db| {
                        let oldest = crate::db::oldest_day(db)?;
                        let total = if full { Some(crate::db::count_messages(db, &query, today)?) } else { None };
                        Ok((oldest, total))
                    })
                })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(Some((oldest, total))) => {
                        this.oldest = oldest;
                        this.total = total.or(Some(this.found.len()));
                        cx.notify();
                    }
                    Ok(None) => {}
                    Err(error) => log::error!("could not count the search results: {error}"),
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_page(
        &mut self,
        result: Result<Option<Vec<FoundMessage>>, String>,
        generation: u64,
        first: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.generation != generation {
            return false;
        }
        let mut page = match result {
            Ok(Some(page)) => page,
            Ok(None) => return false,
            Err(error) => {
                log::error!("could not search all chats: {error}");
                return false;
            }
        };
        let terms = self.query.terms();
        let shown: Vec<Found> = page.iter().map(|found| Found::new(found, &terms)).collect();
        if first {
            self.found.clear();
        }
        self.found.extend(shown);
        self.more = page.len() == MESSAGE_RESULTS;
        self.last = page.pop();
        cx.notify();
        self.more
    }

    pub fn heading(&self) -> SharedString {
        match self.total {
            Some(total) => format!("Messages · {}", grouped(total)).into(),
            None => "Messages".into(),
        }
    }

    /**
     * @name history_note
     * @description Says how far back the stored messages go when the search asks for older ones.
     *
     * @example
     * let note = messages.history_note();
     */
    pub fn history_note(&self) -> Option<SharedString> {
        let oldest = self.oldest?;
        self.query
            .reaches_before(oldest, today())
            .then(|| format!("Messages on this computer go back to {} {}.", day_month(oldest), oldest.year()).into())
    }
}

impl Found {
    fn new(found: &FoundMessage, terms: &[&str]) -> Self {
        Self {
            chat: found.chat.clone().into(),
            wire_id: found.wire_id.clone(),
            sender: found.sender.label(),
            sent_at: local_time(found.ts),
            snippet: if found.text.is_empty() {
                excerpt(&found.media.summary().unwrap_or_default(), &[])
            } else {
                excerpt(&found.text, terms)
            },
        }
    }
}

fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut shown = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, digit) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            shown.push(',');
        }
        shown.push(digit);
    }
    shown
}

/**
 * @name marked
 * @description Part of a message with the words that were searched for marked in it.
 *
 * @example
 * div().child(marked("Lotte: ", &found.snippet))
 */
pub fn marked(before: &str, shown: &Excerpt) -> StyledText {
    let mark = HighlightStyle {
        color: Some(themed_rgb(ON_ACCENT).into()),
        background_color: Some(themed_rgb(0x8c8c8c).into()),
        ..Default::default()
    };
    StyledText::new(format!("{before}{}", shown.text)).with_highlights(
        shown
            .marks
            .iter()
            .map(|range| (range.start + before.len()..range.end + before.len(), mark)),
    )
}

pub fn found_time(at: Timestamp) -> SharedString {
    if at.year() == today().year() {
        list_time(at)
    } else {
        format!("{} {}", day_month(at.date()), at.year()).into()
    }
}

pub fn list_time(at: Timestamp) -> SharedString {
    let date = at.date();
    let diff = (today() - date).num_days();
    match diff {
        0 => at.format("%H:%M").to_string().into(),
        1 => "Yesterday".into(),
        2..=6 => date.format("%a").to_string().into(),
        _ => day_month(date).into(),
    }
}

fn day_month(date: NaiveDate) -> String {
    format!("{} {}", date.day(), date.format("%b"))
}
