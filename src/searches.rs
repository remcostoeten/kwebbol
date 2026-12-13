use crate::db::StoredSearch;
use crate::search::fold;

const RECENT: usize = 20;

/**
 * @name remember
 * @description Puts a search at the front of the recent ones and drops the oldest when there are too many. Saved searches always stay.
 *
 * @example
 * remember(&mut searches, "from:lotte has:photo", now);
 */
pub fn remember(searches: &mut Vec<StoredSearch>, text: &str, now: i64) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let known = searches.iter().position(|search| search.text == text);
    let name = known.map(|ix| searches.remove(ix).name).unwrap_or_default();
    let used = searches
        .first()
        .map_or(now, |newest| now.max(newest.used + 1));
    searches.insert(
        0,
        StoredSearch {
            text: text.to_string(),
            name,
            used,
        },
    );
    let mut recent = 0;
    searches.retain(|search| {
        recent += usize::from(search.name.is_empty());
        !search.name.is_empty() || recent <= RECENT
    });
}

/**
 * @name save
 * @description Keeps a search under a name. Another search with that name loses it.
 *
 * @example
 * save(&mut searches, "from:lotte has:photo", "Photos from Lotte");
 */
pub fn save(searches: &mut Vec<StoredSearch>, text: &str, name: &str) {
    let (text, name) = (text.trim(), name.trim());
    if text.is_empty() || name.is_empty() {
        return;
    }
    searches.retain(|search| search.text == text || fold(&search.name) != fold(name));
    match searches.iter_mut().find(|search| search.text == text) {
        Some(search) => search.name = name.to_string(),
        None => searches.push(StoredSearch {
            text: text.to_string(),
            name: name.to_string(),
            used: 0,
        }),
    }
}

/**
 * @name clear_recent
 * @description Removes the recent searches and keeps the saved ones.
 *
 * @example
 * clear_recent(&mut searches);
 */
pub fn clear_recent(searches: &mut Vec<StoredSearch>) {
    searches.retain(|search| !search.name.is_empty());
    searches.iter_mut().for_each(|search| search.used = 0);
}

/**
 * @name recent
 * @description The last searches that were used, up to a number.
 *
 * @example
 * let shown = recent(&searches, 5);
 */
pub fn recent(searches: &[StoredSearch], count: usize) -> Vec<&StoredSearch> {
    searches
        .iter()
        .filter(|search| search.used > 0)
        .take(count)
        .collect()
}

/**
 * @name saved
 * @description The saved searches whose name contains the typed text, by name.
 *
 * @example
 * let shown = saved(&searches, "lotte");
 */
pub fn saved<'a>(searches: &'a [StoredSearch], typed: &str) -> Vec<&'a StoredSearch> {
    let typed = fold(typed.trim());
    let mut found: Vec<&StoredSearch> = searches
        .iter()
        .filter(|search| !search.name.is_empty() && fold(&search.name).contains(&typed))
        .collect();
    found.sort_by_key(|search| fold(&search.name));
    found
}
