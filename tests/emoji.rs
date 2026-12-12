use std::collections::HashSet;

use kwebbol::emoji::{COLUMNS, Direction, Grid, GridRow, all, named, search};

fn glyphs(query: &str) -> Vec<&'static str> {
    search(query, 8).into_iter().map(|emoji| emoji.glyph).collect()
}

#[test]
fn every_line_of_the_table_is_read_once() {
    let lines = include_str!("../assets/emoji.tsv").lines().count();
    let unique: HashSet<_> = all().iter().map(|emoji| emoji.glyph).collect();
    assert_eq!(all().len(), lines);
    assert_eq!(unique.len(), lines);
    assert!(all().iter().all(|emoji| !emoji.name().is_empty() && !emoji.label.is_empty()));
}

#[test]
fn names_that_start_with_the_query_come_first() {
    assert_eq!(glyphs("smirk")[0], "😏");
    assert_eq!(glyphs("laug")[0], "😆");
    assert!(glyphs("laug").contains(&"😂"));
    assert_eq!(glyphs("red heart"), ["❤️"]);
    assert_eq!(glyphs("FIRE")[0], "🔥");
    assert_eq!(glyphs("face").len(), 8);
}

#[test]
fn unknown_and_empty_queries_find_nothing() {
    assert!(glyphs("").is_empty());
    assert!(glyphs("  ").is_empty());
    assert!(glyphs("qqqq").is_empty());
    assert!(named("").is_none());
    assert!(named("smir").is_none());
    assert_eq!(named("+1").map(|emoji| emoji.glyph), Some("👍"));
}

#[test]
fn picker_starts_with_recent_emoji() {
    let recent = ["🔥".to_string(), "🍕".to_string(), "not an emoji".to_string()];
    let grid = Grid::new("", &recent);
    assert_eq!(grid.rows()[0], GridRow::Heading("Recently used"));
    assert_eq!(grid.selected().map(|emoji| emoji.glyph), Some("🔥"));
    assert_eq!(Grid::new("", &[]).rows()[0], GridRow::Heading("Smileys and emotion"));
}

#[test]
fn arrows_skip_headings_and_stop_at_the_ends() {
    let recent = ["🔥".to_string(), "🍕".to_string()];
    let mut grid = Grid::new("", &recent);
    grid.step(Direction::Left);
    grid.step(Direction::Up);
    assert_eq!(grid.position(), (1, 0));
    grid.step(Direction::Right);
    assert_eq!(grid.position(), (1, 1));
    grid.step(Direction::Right);
    assert_eq!(grid.position(), (3, 0));
    grid.step(Direction::Left);
    assert_eq!(grid.position(), (1, 1));
    grid.step(Direction::Down);
    assert_eq!(grid.position(), (3, 1));
    for _ in 0..all().len() {
        grid.step(Direction::Down);
    }
    let last = grid.rows().len() - 1;
    assert_eq!(grid.position().0, last);
}

#[test]
fn search_fills_rows_without_headings() {
    let grid = Grid::new("face", &[]);
    assert!(grid.rows().iter().all(|row| matches!(row, GridRow::Cells(cells) if cells.len() <= COLUMNS)));
    let mut empty = Grid::new("qqqq", &[]);
    empty.step(Direction::Down);
    empty.step(Direction::Left);
    assert!(empty.selected().is_none());
}
