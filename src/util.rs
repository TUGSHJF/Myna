use std::net::Ipv4Addr;
use std::time::{SystemTime, UNIX_EPOCH};

use url::{form_urlencoded, Url};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowTextLengthW, GetWindowTextW, SetWindowTextW,
};

/// Converts a Rust `&str` to a null-terminated UTF-16 buffer for Win32 APIs.
pub fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads the text of a Win32 window or edit control.
pub fn get_window_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..copied as usize])
}

/// Sets the text of a Win32 window or edit control.
pub fn set_window_text(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    let _ = unsafe { SetWindowTextW(hwnd, PCWSTR(wide.as_ptr())) };
}

pub const NEWTAB_URL: &str = "myna://newtab";
pub const SETTINGS_URL: &str = "myna://settings";
pub const HISTORY_URL: &str = "myna://history";

/// Returns true when `input` refers to Myna's built-in New Tab page.
pub fn is_newtab_url(input: &str) -> bool {
    let trimmed = input.trim().trim_end_matches('/');
    trimmed.eq_ignore_ascii_case("myna://newtab") || trimmed.eq_ignore_ascii_case("about:newtab")
}

/// Returns true when `input` refers to Myna's built-in Settings page.
pub fn is_settings_url(input: &str) -> bool {
    let trimmed = input.trim().trim_end_matches('/');
    trimmed.eq_ignore_ascii_case("myna://settings")
        || trimmed.eq_ignore_ascii_case("about:settings")
}

/// Returns true when `input` refers to Myna's built-in History page.
pub fn is_history_url(input: &str) -> bool {
    let trimmed = input.trim().trim_end_matches('/');
    trimmed.eq_ignore_ascii_case("myna://history") || trimmed.eq_ignore_ascii_case("about:history")
}

/// Current UTC epoch seconds.
pub fn unix_timestamp_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Converts UNIX epoch seconds into UTC `(year, month, day, hour, minute, second)`.
pub fn unix_to_utc_parts(ts: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = ts.div_euclid(86_400);
    let secs_of_day = ts.rem_euclid(86_400) as u32;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    (year, m as u32, d as u32, hour, minute, second)
}

/// Formats UNIX timestamp as RFC-3339 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn format_iso_utc(ts: i64) -> String {
    let (y, m, d, hh, mm, ss) = unix_to_utc_parts(ts);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// Normalizes user input from the address bar into a navigable URL, adding
/// `https://` to bare domains or falling back to the configured search engine.
pub fn resolve_navigation_target(input: &str, search_engine: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    if is_newtab_url(trimmed) {
        return Some(NEWTAB_URL.to_string());
    }

    if is_settings_url(trimmed) {
        return Some(SETTINGS_URL.to_string());
    }

    if is_history_url(trimmed) {
        return Some(HISTORY_URL.to_string());
    }

    if let Some(explicit) = parse_explicit_scheme_url(trimmed) {
        return Some(explicit);
    }

    if !trimmed.chars().any(char::is_whitespace) && looks_like_host_or_domain(trimmed) {
        let candidate = format!("https://{trimmed}");
        if let Ok(parsed) = Url::parse(&candidate) {
            if parsed.has_host() {
                return Some(parsed.into());
            }
        }
    }

    Some(build_search_url(trimmed, search_engine))
}

/// Builds a search query URL for the configured search engine.
pub fn build_search_url(query: &str, search_engine: &str) -> String {
    let encoded: String = form_urlencoded::byte_serialize(query.as_bytes()).collect();
    let engine = search_engine.trim();

    if engine.contains("{query}") {
        return engine.replace("{query}", &encoded);
    }

    match engine.to_ascii_lowercase().as_str() {
        "" | "duckduckgo" | "ddg" => format!("https://duckduckgo.com/?q={encoded}"),
        "google" => format!("https://www.google.com/search?q={encoded}"),
        "bing" => format!("https://www.bing.com/search?q={encoded}"),
        "brave" => format!("https://search.brave.com/search?q={encoded}"),
        "startpage" => format!("https://www.startpage.com/do/search?q={encoded}"),
        other if other.starts_with("http://") || other.starts_with("https://") => {
            if engine.contains('?') {
                format!("{engine}&q={encoded}")
            } else {
                format!("{engine}?q={encoded}")
            }
        }
        _ => format!("https://duckduckgo.com/?q={encoded}"),
    }
}

fn parse_explicit_scheme_url(input: &str) -> Option<String> {
    let parsed = Url::parse(input).ok()?;
    match parsed.scheme() {
        "http" | "https" | "file" | "about" | "data" | "edge" => Some(parsed.into()),
        // Treat "localhost:8080" as host:port rather than a "localhost" URL scheme.
        _ => None,
    }
}

fn looks_like_host_or_domain(input: &str) -> bool {
    let authority_and_rest = input.split(['/', '?', '#']).next().unwrap_or("");
    if authority_and_rest.is_empty() {
        return false;
    }

    // Strip optional port if numeric.
    let host = match authority_and_rest.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => h,
        _ => authority_and_rest,
    };

    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }

    if host.parse::<Ipv4Addr>().is_ok() {
        return true;
    }

    if !host.contains('.') || host.starts_with('.') || host.ends_with('.') || host.contains("..") {
        return false;
    }

    let labels: Vec<&str> = host.split('.').collect();
    let Some(tld) = labels.last() else {
        return false;
    };
    if tld.len() < 2 || !tld.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return false;
    }

    labels.iter().all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_end_dash()
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

trait LabelExt {
    fn ends_end_dash(&self) -> bool;
}

impl LabelExt for &str {
    fn ends_end_dash(&self) -> bool {
        self.ends_with('-')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_urls_domains_and_searches() {
        assert_eq!(
            resolve_navigation_target("https://example.com/test", "duckduckgo").as_deref(),
            Some("https://example.com/test")
        );
        assert_eq!(
            resolve_navigation_target("example.com", "duckduckgo").as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(
            resolve_navigation_target("localhost:3000/api", "duckduckgo").as_deref(),
            Some("https://localhost:3000/api")
        );
        assert_eq!(
            resolve_navigation_target("rust programming", "duckduckgo").as_deref(),
            Some("https://duckduckgo.com/?q=rust+programming")
        );
        assert_eq!(
            resolve_navigation_target("rust", "duckduckgo").as_deref(),
            Some("https://duckduckgo.com/?q=rust")
        );
        assert_eq!(resolve_navigation_target("   ", "duckduckgo"), None);
        assert_eq!(
            resolve_navigation_target("myna://newtab", "duckduckgo").as_deref(),
            Some("myna://newtab")
        );
        assert_eq!(
            resolve_navigation_target("about:newtab", "duckduckgo").as_deref(),
            Some("myna://newtab")
        );
        assert_eq!(
            resolve_navigation_target("myna://history", "duckduckgo").as_deref(),
            Some("myna://history")
        );
        assert_eq!(
            resolve_navigation_target("about:history", "duckduckgo").as_deref(),
            Some("myna://history")
        );
        assert_eq!(
            resolve_navigation_target("myna://settings", "duckduckgo").as_deref(),
            Some("myna://settings")
        );
        assert_eq!(
            resolve_navigation_target("about:settings/", "duckduckgo").as_deref(),
            Some("myna://settings")
        );
        assert_eq!(format_iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_iso_utc(1_735_034_400), "2024-12-24T10:00:00Z");
    }
}
