use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::app_data_dir;
use crate::util::{format_iso_utc, unix_timestamp_now};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkEntry {
    pub title: String,
    pub url: String,
    pub added: String,
}

/// Returns `%APPDATA%\MyBrowser\bookmarks.json`.
pub fn bookmarks_file_path() -> Result<PathBuf> {
    Ok(app_data_dir()?.join("bookmarks.json"))
}

pub fn load_bookmarks() -> Result<Vec<BookmarkEntry>> {
    load_bookmarks_from(&bookmarks_file_path()?)
}

pub fn save_bookmarks(entries: &[BookmarkEntry]) -> Result<()> {
    save_bookmarks_to(&bookmarks_file_path()?, entries)
}

pub fn load_bookmarks_from(path: &Path) -> Result<Vec<BookmarkEntry>> {
    match fs::read_to_string(path) {
        Ok(raw) => {
            let clean = raw.trim_start_matches('\u{FEFF}');
            let list: Vec<BookmarkEntry> = serde_json::from_str(clean)
                .with_context(|| format!("Failed to parse bookmarks at {}", path.display()))?;
            Ok(list)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err).with_context(|| format!("Failed to read {}", path.display())),
    }
}

pub fn save_bookmarks_to(path: &Path, entries: &[BookmarkEntry]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!("Failed to create bookmarks directory {}", parent.display())
        })?;
    }
    let json = serde_json::to_string_pretty(entries).context("Failed to serialize bookmarks")?;
    fs::write(path, format!("{json}\n"))
        .with_context(|| format!("Failed to write {}", path.display()))?;
    Ok(())
}

fn normalized_bookmark_key(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.len() > "https://x".len() && trimmed.ends_with('/') {
        let without_slash = trimmed.trim_end_matches('/');
        if !without_slash.ends_with(':') {
            return without_slash.to_ascii_lowercase();
        }
    }
    trimmed.to_ascii_lowercase()
}

pub fn is_bookmarked(entries: &[BookmarkEntry], url: &str) -> bool {
    let needle = normalized_bookmark_key(url);
    if needle.is_empty() {
        return false;
    }
    entries
        .iter()
        .any(|b| normalized_bookmark_key(&b.url) == needle)
}

/// Adds or removes a bookmark by URL (case-insensitive). Returns `true` if added, `false` if removed.
pub fn toggle_bookmark(entries: &mut Vec<BookmarkEntry>, title: &str, url: &str) -> bool {
    let trimmed_url = url.trim();
    let needle = normalized_bookmark_key(trimmed_url);
    if needle.is_empty() {
        return false;
    }
    if let Some(idx) = entries
        .iter()
        .position(|b| normalized_bookmark_key(&b.url) == needle)
    {
        entries.remove(idx);
        false
    } else {
        let clean_title = title.trim();
        entries.insert(
            0,
            BookmarkEntry {
                title: if clean_title.is_empty() {
                    trimmed_url.to_string()
                } else {
                    clean_title.to_string()
                },
                url: trimmed_url.to_string(),
                added: format_iso_utc(unix_timestamp_now()),
            },
        );
        true
    }
}

pub fn remove_bookmark_by_url(entries: &mut Vec<BookmarkEntry>, url: &str) -> bool {
    let needle = normalized_bookmark_key(url);
    let before = entries.len();
    entries.retain(|b| normalized_bookmark_key(&b.url) != needle);
    entries.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_deduplicates_case_insensitively_and_persists_json() {
        let mut list = Vec::new();
        assert!(toggle_bookmark(&mut list, "GitHub", "https://github.com"));
        assert!(is_bookmarked(&list, "HTTPS://GitHub.com/"));
        assert_eq!(list.len(), 1);
        assert!(list[0].added.ends_with('Z'));

        // Toggling existing URL (different casing/trailing slash) removes instead of duplicating.
        assert!(!toggle_bookmark(&mut list, "GitHub", "https://GITHUB.com/"));
        assert!(list.is_empty());

        assert!(toggle_bookmark(&mut list, "", "https://example.org"));
        assert_eq!(list[0].title, "https://example.org");

        let dir = std::env::temp_dir().join(format!("myna_bm_test_{}", std::process::id()));
        let path = dir.join("bookmarks.json");
        save_bookmarks_to(&path, &list).expect("save bookmarks");
        let loaded = load_bookmarks_from(&path).expect("load bookmarks");
        assert_eq!(loaded, list);

        let _ = fs::remove_dir_all(&dir);
    }
}
