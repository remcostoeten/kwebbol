use std::sync::OnceLock;

const TABLE: &str = include_str!("../assets/emoji.tsv");
const GROUPS: [&str; 9] = [
    "Smileys and emotion",
    "People and body",
    "Animals and nature",
    "Food and drink",
    "Travel and places",
    "Activities",
    "Objects",
    "Symbols",
    "Flags",
];
pub const COLUMNS: usize = 8;

#[derive(PartialEq, Eq, Debug)]
pub struct Emoji {
    pub glyph: &'static str,
    pub label: &'static str,
    group: usize,
    names: Vec<&'static str>,
    keywords: Vec<&'static str>,
}

impl Emoji {
    /**
     * @name name
     * @description The name to type between colons.
     *
     * @example
     * assert_eq!(named("smirk").map(|emoji| emoji.name()), Some("smirk"));
     */
    pub fn name(&self) -> &'static str {
        self.names.first().copied().unwrap_or_default()
    }

    fn rank(&self, query: &str) -> Option<u8> {
        if self.names.contains(&query) {
            return Some(0);
        }
        if self.names.iter().any(|name| name.starts_with(query)) {
            return Some(1);
        }
        let starts_a_word = |text: &&str| {
            text.match_indices(query).any(|(ix, _)| ix == 0 || text.as_bytes()[ix - 1] == b'_')
        };
        if self.names.iter().any(starts_a_word) || self.keywords.iter().any(starts_a_word) {
            return Some(2);
        }
        let contains = |text: &&str| text.contains(query);
        (self.names.iter().any(contains) || self.keywords.iter().any(contains)).then_some(3)
    }
}

fn parse(line: &'static str) -> Option<Emoji> {
    let mut fields = line.split('\t');
    Some(Emoji {
        glyph: fields.next()?,
        group: fields.next()?.parse().ok()?,
        label: fields.next()?,
        names: fields.next()?.split(' ').collect(),
        keywords: fields.next()?.split_whitespace().collect(),
    })
}

/**
 * @name all
 * @description Every emoji in the order of the Unicode standard.
 *
 * @example
 * let first = all().first();
 */
pub fn all() -> &'static [Emoji] {
    static EMOJI: OnceLock<Vec<Emoji>> = OnceLock::new();
    EMOJI.get_or_init(|| TABLE.lines().filter_map(parse).collect())
}

fn normalize(query: &str) -> String {
    query
        .trim()
        .char_indices()
        .map(|(ix, c)| if c == ' ' || (c == '-' && ix > 0) { '_' } else { c.to_ascii_lowercase() })
        .collect()
}

/**
 * @name search
 * @description Emoji whose name or keywords match. Exact names come first, then names that start with the query, then the rest.
 *
 * @example
 * let matches = search("laug", 8);
 */
pub fn search(query: &str, limit: usize) -> Vec<&'static Emoji> {
    let query = normalize(query);
    if query.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u8, &'static Emoji)> = all()
        .iter()
        .filter_map(|emoji| emoji.rank(&query).map(|rank| (rank, emoji)))
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().take(limit).map(|(_, emoji)| emoji).collect()
}

/**
 * @name named
 * @description The emoji with exactly this name.
 *
 * @example
 * assert_eq!(named("smirk").map(|emoji| emoji.glyph), Some("😏"));
 */
pub fn named(name: &str) -> Option<&'static Emoji> {
    let name = normalize(name);
    if name.is_empty() {
        return None;
    }
    all().iter().find(|emoji| emoji.names.contains(&name.as_str()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum GridRow {
    Heading(&'static str),
    Cells(Vec<&'static Emoji>),
}

pub struct Grid {
    rows: Vec<GridRow>,
    row: usize,
    column: usize,
}

impl Grid {
    /**
     * @name new
     * @description The emoji picker's rows: the matches for a search, or recent emoji and every group without one.
     *
     * @example
     * let grid = Grid::new("", &settings.recent_emoji);
     */
    pub fn new(query: &str, recent: &[String]) -> Self {
        let mut rows = Vec::new();
        if query.trim().is_empty() {
            let recent: Vec<&'static Emoji> = recent
                .iter()
                .filter_map(|glyph| all().iter().find(|emoji| emoji.glyph == glyph))
                .collect();
            push_section(&mut rows, "Recently used", &recent);
            for (ix, title) in GROUPS.into_iter().enumerate() {
                let group: Vec<&'static Emoji> = all().iter().filter(|emoji| emoji.group == ix).collect();
                push_section(&mut rows, title, &group);
            }
        } else {
            rows.extend(search(query, usize::MAX).chunks(COLUMNS).map(|cells| GridRow::Cells(cells.to_vec())));
        }
        let row = rows.iter().position(|row| matches!(row, GridRow::Cells(_))).unwrap_or(0);
        Self { rows, row, column: 0 }
    }

    pub fn rows(&self) -> &[GridRow] {
        &self.rows
    }

    /**
     * @name position
     * @description The row and column of the selected emoji.
     *
     * @example
     * let (row, column) = grid.position();
     */
    pub fn position(&self) -> (usize, usize) {
        (self.row, self.column.min(self.cells(self.row).len().saturating_sub(1)))
    }

    pub fn selected(&self) -> Option<&'static Emoji> {
        let (row, column) = self.position();
        self.cells(row).get(column).copied()
    }

    /**
     * @name step
     * @description Moves the selection one emoji, skipping headings and stopping at the ends.
     *
     * @example
     * grid.step(Direction::Down);
     */
    pub fn step(&mut self, direction: Direction) {
        let (row, column) = self.position();
        match direction {
            Direction::Left if column > 0 => self.column = column - 1,
            Direction::Right if column + 1 < self.cells(row).len() => self.column = column + 1,
            Direction::Left => {
                if let Some(previous) = self.row_before(row) {
                    self.row = previous;
                    self.column = self.cells(previous).len() - 1;
                }
            }
            Direction::Right => {
                if let Some(next) = self.row_after(row) {
                    self.row = next;
                    self.column = 0;
                }
            }
            Direction::Up => self.row = self.row_before(row).unwrap_or(row),
            Direction::Down => self.row = self.row_after(row).unwrap_or(row),
        }
    }

    fn cells(&self, row: usize) -> &[&'static Emoji] {
        match self.rows.get(row) {
            Some(GridRow::Cells(cells)) => cells,
            _ => &[],
        }
    }

    fn row_before(&self, row: usize) -> Option<usize> {
        (0..row).rev().find(|ix| !self.cells(*ix).is_empty())
    }

    fn row_after(&self, row: usize) -> Option<usize> {
        (row + 1..self.rows.len()).find(|ix| !self.cells(*ix).is_empty())
    }
}

fn push_section(rows: &mut Vec<GridRow>, title: &'static str, emoji: &[&'static Emoji]) {
    if emoji.is_empty() {
        return;
    }
    rows.push(GridRow::Heading(title));
    rows.extend(emoji.chunks(COLUMNS).map(|cells| GridRow::Cells(cells.to_vec())));
}
