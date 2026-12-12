// SPDX-License-Identifier: MIT OR Apache-2.0

//! Keeps what a scan of the installed fonts found in a file, so that the next start does not
//! have to open every font. The index is only used while no font folder or fontconfig file
//! changed.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use fontdb::{Database, FaceInfo, Family, Language, Source, Stretch, Style, Weight, ID};

use super::system::WeightAxes;

const HEADER: &str = "fonts 1";
const FIELD: char = '\u{1f}';
const NAME: char = '\u{1e}';
const STRETCHES: [Stretch; 9] = [
    Stretch::UltraCondensed,
    Stretch::ExtraCondensed,
    Stretch::Condensed,
    Stretch::SemiCondensed,
    Stretch::Normal,
    Stretch::SemiExpanded,
    Stretch::Expanded,
    Stretch::ExtraExpanded,
    Stretch::UltraExpanded,
];

pub(crate) fn load(file: &Path) -> Option<(Database, WeightAxes)> {
    let text = std::fs::read_to_string(file).ok()?;
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    let mut db = Database::new();
    let mut axes = WeightAxes::default();
    for line in lines {
        let mut fields = line.split(FIELD);
        match fields.next()? {
            "path" => {
                let changed: u128 = fields.next()?.parse().ok()?;
                if changed_at(Path::new(fields.next()?)) != changed {
                    return None;
                }
            }
            "generic" => {
                db.set_cursive_family(fields.next()?);
                db.set_fantasy_family(fields.next()?);
            }
            "face" => {
                let path = PathBuf::from(fields.next()?);
                let index = fields.next()?.parse().ok()?;
                let style = match fields.next()? {
                    "0" => Style::Normal,
                    "1" => Style::Italic,
                    _ => Style::Oblique,
                };
                let weight = Weight(fields.next()?.parse().ok()?);
                let stretch: usize = fields.next()?.parse().ok()?;
                let monospaced = fields.next()? == "1";
                let axis = match (fields.next()?.parse(), fields.next()?.parse()) {
                    (Ok(min), Ok(max)) => Some((min, max)),
                    _ => None,
                };
                let post_script_name = fields.next()?.to_string();
                let families = fields
                    .next()?
                    .split(NAME)
                    .map(|name| (name.to_string(), Language::English_UnitedStates))
                    .collect();
                let id = db.push_face_info(FaceInfo {
                    id: ID::dummy(),
                    source: Source::File(path),
                    index,
                    families,
                    post_script_name,
                    style,
                    weight,
                    stretch: *STRETCHES.get(stretch.checked_sub(1)?)?,
                    monospaced,
                });
                axes.insert(id, axis);
            }
            _ => return None,
        }
    }
    (!db.is_empty()).then_some((db, axes))
}

pub(crate) fn describe(db: &Database, axes: &WeightAxes) -> Option<String> {
    let mut text = format!("{HEADER}\n");
    let mut folders = BTreeSet::new();
    for face in db.faces() {
        let Source::File(path) = &face.source else {
            return None;
        };
        folders.extend(path.parent().map(Path::to_path_buf));
    }
    for path in watched_paths(folders) {
        let path = plain(path.to_str()?)?;
        writeln!(
            text,
            "path{FIELD}{}{FIELD}{path}",
            changed_at(Path::new(path))
        )
        .ok()?;
    }
    let cursive = plain(db.family_name(&Family::Cursive))?;
    let fantasy = plain(db.family_name(&Family::Fantasy))?;
    writeln!(text, "generic{FIELD}{cursive}{FIELD}{fantasy}").ok()?;
    for face in db.faces() {
        let Source::File(path) = &face.source else {
            return None;
        };
        let path = plain(path.to_str()?)?;
        let style = match face.style {
            Style::Normal => 0,
            Style::Italic => 1,
            Style::Oblique => 2,
        };
        let (min, max) = match axes.get(&face.id).copied().flatten() {
            Some((min, max)) => (min.to_string(), max.to_string()),
            None => Default::default(),
        };
        let name = plain(&face.post_script_name)?;
        let families = face
            .families
            .iter()
            .map(|(name, _)| plain(name))
            .collect::<Option<Vec<_>>>()?
            .join(&NAME.to_string());
        writeln!(
            text,
            "face{FIELD}{path}{FIELD}{}{FIELD}{style}{FIELD}{}{FIELD}{}{FIELD}{}{FIELD}{min}{FIELD}{max}{FIELD}{name}{FIELD}{families}",
            face.index,
            face.weight.0,
            face.stretch.to_number(),
            u8::from(face.monospaced),
        )
        .ok()?;
    }
    Some(text)
}

pub(crate) fn save(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&temporary, text)?;
    std::fs::rename(temporary, file)
}

fn plain(text: &str) -> Option<&str> {
    (!text.contains(|c: char| c.is_control())).then_some(text)
}

fn changed_at(path: &Path) -> u128 {
    std::fs::metadata(path)
        .and_then(|details| details.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_nanos())
}

/// The folders that had fonts, the usual font folders and everything below them, and the
/// places where fontconfig is told about other folders.
fn watched_paths(font_folders: BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let base = |variable: &str, fallback: &str| {
        std::env::var_os(variable)
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(fallback)))
    };
    let mut roots: Vec<PathBuf> = font_folders.into_iter().collect();
    roots.push("/usr/share/fonts".into());
    roots.push("/usr/local/share/fonts".into());
    roots.extend(home.as_ref().map(|home| home.join(".fonts")));
    roots.extend(base("XDG_DATA_HOME", ".local/share").map(|data| data.join("fonts")));

    let mut watched = BTreeSet::new();
    while let Some(folder) = roots.pop() {
        if !watched.insert(folder.clone()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let is_folder = entry
                .file_type()
                .is_ok_and(|kind| kind.is_dir() || (kind.is_symlink() && entry.path().is_dir()));
            if is_folder {
                roots.push(entry.path().canonicalize().unwrap_or_else(|_| entry.path()));
            }
        }
    }
    watched.insert("/etc/fonts/fonts.conf".into());
    watched.insert("/etc/fonts/local.conf".into());
    watched.insert("/etc/fonts/conf.d".into());
    if let Some(config) = base("XDG_CONFIG_HOME", ".config") {
        watched.insert(config.join("fontconfig/fonts.conf"));
        watched.insert(config.join("fontconfig/conf.d"));
    }
    watched
}
