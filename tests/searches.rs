use kwebbol::db::StoredSearch;
use kwebbol::searches::{clear_recent, recent, remember, save, saved};

fn texts(searches: &[&StoredSearch]) -> Vec<String> {
    searches.iter().map(|search| search.text.clone()).collect()
}

#[test]
fn the_last_search_comes_first_and_only_once() {
    let mut searches = Vec::new();
    for text in ["one", "two", " one ", ""] {
        remember(&mut searches, text, 5);
    }
    assert_eq!(texts(&recent(&searches, 5)), ["one", "two"]);
    assert!(searches[0].used > searches[1].used);
}

#[test]
fn old_searches_go_but_saved_ones_stay() {
    let mut searches = Vec::new();
    remember(&mut searches, "keep", 1);
    save(&mut searches, "keep", "Kept");
    for ix in 0..40 {
        remember(&mut searches, &format!("search {ix}"), 2);
    }
    assert_eq!(searches.len(), 21);
    assert_eq!(texts(&saved(&searches, "KEP")), ["keep"]);
    clear_recent(&mut searches);
    assert!(recent(&searches, 5).is_empty());
    assert_eq!(searches.len(), 1);
}

#[test]
fn a_name_belongs_to_one_search() {
    let mut searches = Vec::new();
    save(&mut searches, "from:lotte", "Lotte");
    save(&mut searches, "in:lotte", "lotte");
    assert_eq!(texts(&saved(&searches, "")), ["in:lotte"]);
    save(&mut searches, "in:lotte", "  ");
    assert_eq!(saved(&searches, "")[0].name, "lotte");
}
