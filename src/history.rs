use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::config::app_data_dir;
use crate::util::{is_history_url, is_newtab_url, is_settings_url, unix_to_utc_parts};

const DEDUP_WINDOW_SECS: i64 = 1800; // 30 minutes

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visited_at: i64,
    pub visit_count: i64,
}

/// Returns `%APPDATA%\MyBrowser\history.db`.
pub fn history_db_path() -> Result<PathBuf> {
    Ok(app_data_dir()?.join("history.db"))
}

/// Opens (or initializes) `%APPDATA%\MyBrowser\history.db` with WAL and 3s busy timeout.
pub fn open_history_db() -> Result<Connection> {
    let path = history_db_path()?;
    open_history_db_at(&path)
}

pub fn open_history_db_at(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create history directory {}", parent.display()))?;
    }
    let conn = Connection::open(path)
        .with_context(|| format!("Failed to open history DB at {}", path.display()))?;
    configure_and_init_schema(&conn)?;
    Ok(conn)
}

pub fn configure_and_init_schema(conn: &Connection) -> Result<()> {
    conn.busy_timeout(std::time::Duration::from_millis(3000))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE IF NOT EXISTS history (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           url TEXT NOT NULL,
           title TEXT NOT NULL,
           visited_at INTEGER NOT NULL,
           visit_count INTEGER NOT NULL DEFAULT 1
         );
         CREATE INDEX IF NOT EXISTS idx_history_visited_at ON history(visited_at DESC);
         CREATE INDEX IF NOT EXISTS idx_history_url_lower ON history(LOWER(url));",
    )?;
    Ok(())
}

/// Excludes InPrivate sessions and internal Chrome/WebView/Myna synthetic URLs from history.
pub fn should_record_history(url: &str, is_private: bool) -> bool {
    if is_private {
        return false;
    }
    let trimmed = url.trim();
    !(trimmed.is_empty()
        || is_newtab_url(trimmed)
        || is_settings_url(trimmed)
        || is_history_url(trimmed)
        || trimmed.eq_ignore_ascii_case("about:blank")
        || trimmed.starts_with("data:"))
}

/// Inserts a visit or increments `visit_count` if the same URL was visited within 30 minutes.
pub fn record_visit(conn: &Connection, url: &str, title: &str, now_unix: i64) -> Result<()> {
    let trimmed_url = url.trim();
    if trimmed_url.is_empty() {
        return Ok(());
    }
    let clean_title = title.trim();
    let cutoff = now_unix.saturating_sub(DEDUP_WINDOW_SECS);
    let existing_id: Option<i64> = conn
        .query_row(
            "SELECT id FROM history WHERE LOWER(url) = LOWER(?1) AND visited_at >= ?2 ORDER BY visited_at DESC LIMIT 1",
            params![trimmed_url, cutoff],
            |row| row.get(0),
        )
        .optional()?;

    if let Some(id) = existing_id {
        if clean_title.is_empty() {
            conn.execute(
                "UPDATE history SET visited_at = ?2, visit_count = visit_count + 1 WHERE id = ?1",
                params![id, now_unix],
            )?;
        } else {
            conn.execute(
                "UPDATE history SET visited_at = ?2, visit_count = visit_count + 1, title = ?3 WHERE id = ?1",
                params![id, now_unix, clean_title],
            )?;
        }
    } else {
        let initial_title = if clean_title.is_empty() {
            trimmed_url
        } else {
            clean_title
        };
        conn.execute(
            "INSERT INTO history (url, title, visited_at, visit_count) VALUES (?1, ?2, ?3, 1)",
            params![trimmed_url, initial_title, now_unix],
        )?;
    }
    Ok(())
}

/// Updates the title of the most recent visit row for `url` once `DocumentTitleChanged` fires.
pub fn update_visit_title(conn: &Connection, url: &str, title: &str, now_unix: i64) -> Result<()> {
    let clean_title = title.trim();
    let trimmed_url = url.trim();
    if clean_title.is_empty() || trimmed_url.is_empty() {
        return Ok(());
    }
    let cutoff = now_unix.saturating_sub(DEDUP_WINDOW_SECS);
    conn.execute(
        "UPDATE history SET title = ?1 WHERE id = (
            SELECT id FROM history WHERE LOWER(url) = LOWER(?2) AND visited_at >= ?3
            ORDER BY visited_at DESC LIMIT 1
        )",
        params![clean_title, trimmed_url, cutoff],
    )?;
    Ok(())
}

/// Queries history rows matching optional substring `query` ordered newest-first.
pub fn query_history(
    conn: &Connection,
    query: &str,
    limit: usize,
    offset: usize,
) -> Result<(Vec<HistoryEntry>, usize)> {
    let q = query.trim();
    if q.is_empty() {
        let total: i64 = conn.query_row("SELECT COUNT(*) FROM history", [], |r| r.get(0))?;
        let mut stmt = conn.prepare(
            "SELECT id, url, title, visited_at, visit_count
             FROM history ORDER BY visited_at DESC, id DESC LIMIT ?1 OFFSET ?2",
        )?;
        let rows = stmt
            .query_map(params![limit as i64, offset as i64], |r| {
                Ok(HistoryEntry {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    title: r.get(2)?,
                    visited_at: r.get(3)?,
                    visit_count: r.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok((rows, total.max(0) as usize))
    } else {
        let pattern = format!("%{q}%");
        let total: i64 = conn.query_row(
            "SELECT COUNT(*) FROM history WHERE url LIKE ?1 OR title LIKE ?1",
            params![&pattern],
            |r| r.get(0),
        )?;
        let mut stmt = conn.prepare(
            "SELECT id, url, title, visited_at, visit_count
             FROM history WHERE url LIKE ?1 OR title LIKE ?1
             ORDER BY visited_at DESC, id DESC LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt
            .query_map(params![&pattern, limit as i64, offset as i64], |r| {
                Ok(HistoryEntry {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    title: r.get(2)?,
                    visited_at: r.get(3)?,
                    visit_count: r.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok((rows, total.max(0) as usize))
    }
}

pub fn delete_history_item(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM history WHERE id = ?1", params![id])?;
    Ok(())
}

pub fn clear_history(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM history", [])?;
    Ok(())
}

/// Returns the age window in seconds for `auto_delete`, or `None` when set to `"never"`.
pub fn auto_delete_cutoff_secs(policy: &str) -> Option<i64> {
    match policy.trim().to_ascii_lowercase().as_str() {
        "30d" => Some(30 * 86_400),
        "90d" => Some(90 * 86_400),
        "1y" => Some(365 * 86_400),
        _ => None,
    }
}

/// Deletes history entries strictly older than the configured policy window relative to `now_unix`.
pub fn prune_old_history(conn: &Connection, policy: &str, now_unix: i64) -> Result<usize> {
    let Some(window) = auto_delete_cutoff_secs(policy) else {
        return Ok(0);
    };
    let cutoff = now_unix.saturating_sub(window);
    let deleted = conn.execute("DELETE FROM history WHERE visited_at < ?1", params![cutoff])?;
    Ok(deleted)
}

/// Returns total row count stored in `history.db`.
pub fn count_history_entries(conn: &Connection) -> Result<usize> {
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM history", [], |r| r.get(0))?;
    Ok(total.max(0) as usize)
}

/// Bucket label used for unit tests and initial formatting checks.
#[allow(dead_code)]
pub fn date_bucket_for_timestamp(visited_at: i64, now_unix: i64) -> &'static str {
    let today_day = now_unix.div_euclid(86_400);
    let visit_day = visited_at.div_euclid(86_400);
    let delta = today_day - visit_day;
    if delta <= 0 {
        "Today"
    } else if delta == 1 {
        "Yesterday"
    } else if delta <= 7 {
        "This week"
    } else {
        "Older"
    }
}

#[allow(dead_code)]
pub fn format_utc_hhmm(visited_at: i64) -> String {
    let (_, _, _, hh, mm, _) = unix_to_utc_parts(visited_at);
    format!("{hh:02}:{mm:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_dedups_within_30_minutes_searches_and_deletes() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        configure_and_init_schema(&conn).expect("init schema");

        let t0 = 1_735_034_400; // 2024-12-24T10:00:00Z
        record_visit(&conn, "https://github.com/rust-lang", "", t0).expect("insert 1");
        record_visit(
            &conn,
            "https://github.com/rust-lang",
            "Rust GitHub",
            t0 + 600,
        )
        .expect("dedup visit");
        record_visit(
            &conn,
            "https://doc.rust-lang.org/",
            "The Rust Book",
            t0 + 900,
        )
        .expect("insert 2");
        record_visit(
            &conn,
            "https://github.com/rust-lang",
            "Rust GitHub",
            t0 + 2500,
        )
        .expect("insert 3 after 30m");

        let (all, total) = query_history(&conn, "", 50, 0).expect("query all");
        assert_eq!(total, 3);
        assert_eq!(all[0].visited_at, t0 + 2500);
        assert_eq!(all[1].url, "https://doc.rust-lang.org/");
        assert_eq!(all[2].visit_count, 2);
        assert_eq!(all[2].title, "Rust GitHub");

        let (filtered, ftotal) = query_history(&conn, "Book", 50, 0).expect("search");
        assert_eq!(ftotal, 1);
        assert_eq!(filtered[0].url, "https://doc.rust-lang.org/");

        delete_history_item(&conn, filtered[0].id).expect("delete single");
        let (_, after_del) = query_history(&conn, "", 50, 0).expect("after del");
        assert_eq!(after_del, 2);

        clear_history(&conn).expect("clear all");
        let (_, after_clear) = query_history(&conn, "", 50, 0).expect("after clear");
        assert_eq!(after_clear, 0);
    }

    #[test]
    fn guards_skip_private_and_internal_myna_urls() {
        assert!(!should_record_history("https://example.com", true));
        assert!(!should_record_history("myna://newtab", false));
        assert!(!should_record_history("about:settings", false));
        assert!(!should_record_history("myna://history", false));
        assert!(!should_record_history("about:blank", false));
        assert!(!should_record_history("data:text/html,hi", false));
        assert!(should_record_history("https://example.com", false));

        let now = 1_735_034_400;
        assert_eq!(date_bucket_for_timestamp(now, now), "Today");
        assert_eq!(date_bucket_for_timestamp(now - 86_400, now), "Yesterday");
        assert_eq!(
            date_bucket_for_timestamp(now - 4 * 86_400, now),
            "This week"
        );
        assert_eq!(date_bucket_for_timestamp(now - 20 * 86_400, now), "Older");
    }

    #[test]
    fn auto_delete_prunes_entries_older_than_policy_threshold() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        configure_and_init_schema(&conn).expect("init schema");

        let now = 1_735_034_400;
        record_visit(&conn, "https://old.example", "Old", now - 40 * 86_400).expect("insert old");
        record_visit(&conn, "https://recent.example", "Recent", now - 10 * 86_400)
            .expect("insert recent");

        assert_eq!(count_history_entries(&conn).expect("count"), 2);
        let kept_never = prune_old_history(&conn, "never", now).expect("never prune");
        assert_eq!(kept_never, 0);
        assert_eq!(count_history_entries(&conn).expect("count"), 2);

        let pruned = prune_old_history(&conn, "30d", now).expect("30d prune");
        assert_eq!(pruned, 1);
        assert_eq!(count_history_entries(&conn).expect("count after prune"), 1);
        let (rows, _) = query_history(&conn, "", 10, 0).expect("remaining");
        assert_eq!(rows[0].url, "https://recent.example");
    }
}
