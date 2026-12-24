use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use serde::Deserialize;
use url::{form_urlencoded, Url};
use windows::core::PCWSTR;
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

use crate::bookmarks::BookmarkEntry;
use crate::config::{OmniboxFiltersConfig, QuickLink};
use crate::history::HistoryEntry;
use crate::util::{build_search_url, is_newtab_url, resolve_navigation_target, to_wide};

pub const MAX_OMNIBOX_INPUT_CHARS: usize = 200;
pub const MAX_SECTION_TABS: usize = 3;
pub const MAX_SECTION_BOOKMARKS: usize = 3;
pub const MAX_SECTION_HISTORY: usize = 3;
pub const MAX_SECTION_DDG: usize = 5;
pub const MAX_SECTION_QUICKLINKS: usize = 3;
pub const DDG_DEBOUNCE_MS: u32 = 200;
pub const DDG_CACHE_TTL: Duration = Duration::from_secs(60);
const DDG_TIMEOUT_MS: i32 = 2500;
const DDG_ENDPOINT: &str = "https://duckduckgo.com/ac/?q=";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OmniboxFilter {
    History,
    Bookmarks,
    Tabs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OmniboxSection {
    TopMatch,
    Typed,
    Tabs,
    Bookmarks,
    History,
    SearchSuggestions,
    QuickLinks,
}

impl OmniboxSection {
    pub fn header_label(self) -> Option<&'static str> {
        match self {
            Self::TopMatch | Self::Typed => None,
            Self::Tabs => Some("Tabs"),
            Self::Bookmarks => Some("Bookmarks"),
            Self::History => Some("History"),
            Self::SearchSuggestions => Some("Search suggestions"),
            Self::QuickLinks => Some("Quick links"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OmniboxTarget {
    Navigate(String),
    SwitchTab(u64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OmniboxSuggestion {
    pub section: OmniboxSection,
    pub title: String,
    pub subtitle: Option<String>,
    pub target: OmniboxTarget,
    pub history_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenTabSummary {
    pub id: u64,
    pub title: String,
    pub url: String,
}

pub struct OmniboxQueryContext<'a> {
    pub raw_input: &'a str,
    pub search_engine: &'a str,
    pub tabs: &'a [OpenTabSummary],
    pub bookmarks: &'a [BookmarkEntry],
    pub history: &'a [HistoryEntry],
    pub ddg_suggestions: &'a [String],
    pub quick_links: &'a [QuickLink],
    pub show_search_suggestions: bool,
    pub filters: &'a OmniboxFiltersConfig,
}

/// Returns `true` when omnibox suggestions should be computed and shown for `raw_input`.
pub fn should_show_omnibox(raw_input: &str) -> bool {
    let trimmed = raw_input.trim();
    let len = trimmed.chars().count();
    if len == 0 || len > MAX_OMNIBOX_INPUT_CHARS {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("myna://") || lower.starts_with("about:") {
        return false;
    }
    if (lower.starts_with("http://") || lower.starts_with("https://")) && len > 30 {
        return false;
    }
    true
}

/// Builds ranked omnibox suggestions in priority order:
/// 0) Optional Top Match (when History/Bookmarks/QuickLinks strongly match),
/// 1) What you typed, 2) Tabs, 3) Bookmarks, 4) History,
/// 5) DuckDuckGo Search suggestions, 6) Quick links fallback.
pub fn build_omnibox_suggestions(ctx: &OmniboxQueryContext<'_>) -> Vec<OmniboxSuggestion> {
    if !should_show_omnibox(ctx.raw_input) {
        return Vec::new();
    }

    let trimmed = ctx.raw_input.trim();
    let query_lower = trimmed.to_ascii_lowercase();
    let mut out = Vec::new();

    // 0) Optional "Top Match" row (highlighted at index 0 when strong match exists)
    if let Some(top_match) = compute_top_match(ctx, &query_lower) {
        out.push(top_match);
    }

    // 1) "What you typed" row
    let resolved = resolve_navigation_target(trimmed, ctx.search_engine)
        .unwrap_or_else(|| build_search_url(trimmed, ctx.search_engine));
    let search_fallback_url = build_search_url(trimmed, ctx.search_engine);
    let looks_like_url = resolved != search_fallback_url;

    if looks_like_url {
        out.push(OmniboxSuggestion {
            section: OmniboxSection::Typed,
            title: format!("Open {trimmed}"),
            subtitle: Some(strip_scheme_for_display(&resolved)),
            target: OmniboxTarget::Navigate(resolved),
            history_id: None,
        });
    } else {
        let engine_name = search_engine_display_name(ctx.search_engine);
        out.push(OmniboxSuggestion {
            section: OmniboxSection::Typed,
            title: format!("Search for '{trimmed}' with {engine_name}"),
            subtitle: None,
            target: OmniboxTarget::Navigate(search_fallback_url),
            history_id: None,
        });
    }

    let mut matched_non_typed = 0usize;

    // 2) Tabs (max 3)
    if ctx.filters.tabs {
        let mut tab_matches: Vec<(u8, usize, OmniboxSuggestion)> = Vec::new();
        for (idx, tab) in ctx.tabs.iter().enumerate() {
            if is_newtab_url(&tab.url) && tab.title.eq_ignore_ascii_case("New Tab") {
                continue;
            }
            if let Some(score) = match_score(&tab.title, &tab.url, &query_lower) {
                let title = if tab.title.trim().is_empty() {
                    strip_scheme_for_display(&tab.url)
                } else {
                    tab.title.clone()
                };
                tab_matches.push((
                    score,
                    idx,
                    OmniboxSuggestion {
                        section: OmniboxSection::Tabs,
                        title,
                        subtitle: Some(strip_scheme_for_display(&tab.url)),
                        target: OmniboxTarget::SwitchTab(tab.id),
                        history_id: None,
                    },
                ));
            }
        }
        tab_matches.sort_by_key(|(score, idx, _)| (*score, *idx));
        for (_, _, row) in tab_matches.into_iter().take(MAX_SECTION_TABS) {
            out.push(row);
            matched_non_typed += 1;
        }
    }

    // 3) Bookmarks (max 3)
    if ctx.filters.bookmarks {
        let mut bm_matches: Vec<(u8, usize, OmniboxSuggestion)> = Vec::new();
        for (idx, bm) in ctx.bookmarks.iter().enumerate() {
            if let Some(score) = match_score(&bm.title, &bm.url, &query_lower) {
                let title = if bm.title.trim().is_empty() {
                    strip_scheme_for_display(&bm.url)
                } else {
                    bm.title.clone()
                };
                bm_matches.push((
                    score,
                    idx,
                    OmniboxSuggestion {
                        section: OmniboxSection::Bookmarks,
                        title,
                        subtitle: Some(strip_scheme_for_display(&bm.url)),
                        target: OmniboxTarget::Navigate(bm.url.clone()),
                        history_id: None,
                    },
                ));
            }
        }
        bm_matches.sort_by_key(|(score, idx, _)| (*score, *idx));
        for (_, _, row) in bm_matches.into_iter().take(MAX_SECTION_BOOKMARKS) {
            out.push(row);
            matched_non_typed += 1;
        }
    }

    // 4) History (most recent first, max 3)
    if ctx.filters.history {
        let mut seen_hist_urls: HashSet<String> = HashSet::new();
        let mut added_hist = 0usize;
        for h in ctx.history {
            if added_hist >= MAX_SECTION_HISTORY {
                break;
            }
            if match_score(&h.title, &h.url, &query_lower).is_none() {
                continue;
            }
            let norm = h.url.trim().trim_end_matches('/').to_ascii_lowercase();
            if !seen_hist_urls.insert(norm) {
                continue;
            }
            let title = if h.title.trim().is_empty() {
                strip_scheme_for_display(&h.url)
            } else {
                h.title.clone()
            };
            out.push(OmniboxSuggestion {
                section: OmniboxSection::History,
                title,
                subtitle: Some(strip_scheme_for_display(&h.url)),
                target: OmniboxTarget::Navigate(h.url.clone()),
                history_id: Some(h.id),
            });
            added_hist += 1;
            matched_non_typed += 1;
        }
    }

    // 5) DuckDuckGo Search suggestions (max 5)
    if ctx.show_search_suggestions && !looks_like_url {
        let mut seen_phrases: HashSet<String> = HashSet::new();
        seen_phrases.insert(query_lower.clone());
        let mut added_ddg = 0usize;
        for phrase in ctx.ddg_suggestions {
            if added_ddg >= MAX_SECTION_DDG {
                break;
            }
            let clean = phrase.trim();
            if clean.is_empty() {
                continue;
            }
            if !seen_phrases.insert(clean.to_ascii_lowercase()) {
                continue;
            }
            out.push(OmniboxSuggestion {
                section: OmniboxSection::SearchSuggestions,
                title: clean.to_string(),
                subtitle: Some("DuckDuckGo".to_string()),
                target: OmniboxTarget::Navigate(build_search_url(clean, ctx.search_engine)),
                history_id: None,
            });
            added_ddg += 1;
            matched_non_typed += 1;
        }
    }

    // 6) Quick links fallback when no other matches exist
    if matched_non_typed == 0 {
        let mut ql_matches: Vec<(u8, usize, OmniboxSuggestion)> = Vec::new();
        for (idx, link) in ctx.quick_links.iter().enumerate() {
            if let Some(score) = match_score(&link.title, &link.url, &query_lower) {
                ql_matches.push((
                    score,
                    idx,
                    OmniboxSuggestion {
                        section: OmniboxSection::QuickLinks,
                        title: link.title.clone(),
                        subtitle: Some(strip_scheme_for_display(&link.url)),
                        target: OmniboxTarget::Navigate(link.url.clone()),
                        history_id: None,
                    },
                ));
            }
        }
        ql_matches.sort_by_key(|(score, idx, _)| (*score, *idx));
        for (_, _, row) in ql_matches.into_iter().take(MAX_SECTION_QUICKLINKS) {
            out.push(row);
        }
    }

    out
}

/// Built-in popular domains considered exclusively as Top Match fallbacks
/// (never injected into the Quick Links section or New Tab tiles).
const WELL_KNOWN_TOP_MATCH_DOMAINS: &[(&str, &str)] = &[
    ("Google", "https://google.com"),
    ("YouTube", "https://youtube.com"),
    ("Facebook", "https://facebook.com"),
    ("X", "https://x.com"),
    ("Instagram", "https://instagram.com"),
    ("TikTok", "https://tiktok.com"),
    ("GitHub", "https://github.com"),
    ("Reddit", "https://reddit.com"),
    ("Wikipedia", "https://wikipedia.org"),
    ("Amazon", "https://amazon.com"),
    ("Netflix", "https://netflix.com"),
    ("LinkedIn", "https://linkedin.com"),
    ("WhatsApp", "https://whatsapp.com"),
    ("Telegram", "https://telegram.org"),
    ("Meta", "https://meta.com"),
];

type TopMatchKey = (
    u8,
    usize,
    std::cmp::Reverse<i64>,
    std::cmp::Reverse<i64>,
    u8,
    usize,
);

/// Computes the best strong-match row (History / Bookmarks / QuickLinks / Well-known)
/// above "What you typed". Strict tier ordering takes precedence over visit count;
/// within a tier, shortest display URL wins first.
fn compute_top_match(
    ctx: &OmniboxQueryContext<'_>,
    query_lower: &str,
) -> Option<OmniboxSuggestion> {
    if query_lower.is_empty() {
        return None;
    }

    let mut best: Option<(TopMatchKey, String, String, String)> = None;
    let mut try_push = |source_rank: u8,
                        max_tier: u8,
                        visit_count: i64,
                        visited_at: i64,
                        idx: usize,
                        title: &str,
                        url: &str| {
        let trimmed_url = url.trim();
        if trimmed_url.is_empty() || is_newtab_url(trimmed_url) {
            return;
        }
        let Some(tier) = top_match_tier(title, trimmed_url, query_lower) else {
            return;
        };
        if tier > max_tier {
            return;
        }
        let display_url = strip_www(&strip_scheme_for_display(trimmed_url));
        let key: TopMatchKey = (
            tier,
            display_url.len(),
            std::cmp::Reverse(visit_count),
            std::cmp::Reverse(visited_at),
            source_rank,
            idx,
        );
        if best.as_ref().is_none_or(|(b_key, _, _, _)| key < *b_key) {
            best = Some((key, display_url, title.to_string(), trimmed_url.to_string()));
        }
    };

    if ctx.filters.history {
        for (idx, item) in ctx.history.iter().enumerate() {
            try_push(
                0,
                4,
                item.visit_count,
                item.visited_at,
                idx,
                &item.title,
                &item.url,
            );
        }
    }
    if ctx.filters.bookmarks {
        for (idx, bm) in ctx.bookmarks.iter().enumerate() {
            try_push(1, 4, 0, 0, idx, &bm.title, &bm.url);
        }
    }
    for (idx, link) in ctx.quick_links.iter().enumerate() {
        try_push(2, 4, 0, 0, idx, &link.title, &link.url);
    }
    for (idx, &(title, url)) in WELL_KNOWN_TOP_MATCH_DOMAINS.iter().enumerate() {
        try_push(3, 1, 0, 0, idx, title, url);
    }

    let (_, display_url, title, url) = best?;
    let subtitle = if title.trim().is_empty() {
        None
    } else {
        Some(title)
    };
    Some(OmniboxSuggestion {
        section: OmniboxSection::TopMatch,
        title: display_url,
        subtitle,
        target: OmniboxTarget::Navigate(url),
        history_id: None,
    })
}

/// Returns the remaining suffix of `top_match_title` to append inline in the address bar
/// when `top_match_title` starts with `typed` (case-insensitive) and has extra characters.
pub fn inline_completion_suffix<'a>(typed: &str, top_match_title: &'a str) -> Option<&'a str> {
    if typed.is_empty() || typed.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    let mut m_indices = top_match_title.char_indices();
    for tc in typed.chars() {
        let (_, mc) = m_indices.next()?;
        if !tc.eq_ignore_ascii_case(&mc) && tc.to_lowercase().ne(mc.to_lowercase()) {
            return None;
        }
    }
    let (next_idx, _) = m_indices.next()?;
    Some(&top_match_title[next_idx..])
}

fn strip_www(display: &str) -> String {
    let lower = display.to_ascii_lowercase();
    if lower.starts_with("www.") {
        display[4..].to_string()
    } else {
        display.to_string()
    }
}

/// Returns strict strong-match tier (lower is stronger; visit_count never overrides tier):
/// 0: exact root host match (host without www. or primary label == query, root path)
/// 1: root host without www. starts with query (e.g. "faceb" -> facebook.com)
/// 2: dot/hyphen host segment starts with query, or matched host with a sub-path
/// 3: page title starts with query (for queries >= 2 chars)
/// 4: URL contains query as a substring (for queries >= 2 chars)
fn top_match_tier(title: &str, url: &str, query_lower: &str) -> Option<u8> {
    if let Ok(parsed) = Url::parse(url) {
        if let Some(host_raw) = parsed.host_str() {
            let host_lower = host_raw.to_ascii_lowercase();
            let host = host_lower.strip_prefix("www.").unwrap_or(&host_lower);
            let primary_label = host.split('.').next().unwrap_or("");
            let is_root = (parsed.path().is_empty() || parsed.path() == "/")
                && parsed.query().is_none()
                && parsed.fragment().is_none();

            if is_root && (host == query_lower || primary_label == query_lower) {
                return Some(0);
            }
            if is_root && host.starts_with(query_lower) {
                return Some(1);
            }
            if host.starts_with(query_lower)
                || host
                    .split(['.', '-'])
                    .any(|seg| !seg.is_empty() && seg.starts_with(query_lower))
            {
                return Some(2);
            }
        }
    }

    if query_lower.len() >= 2 && title.trim().to_ascii_lowercase().starts_with(query_lower) {
        return Some(3);
    }

    if query_lower.len() >= 2
        && strip_scheme_for_display(url)
            .to_ascii_lowercase()
            .contains(query_lower)
    {
        return Some(4);
    }

    None
}

fn match_score(title: &str, url: &str, query_lower: &str) -> Option<u8> {
    if query_lower.is_empty() {
        return None;
    }
    let title_lower = title.to_ascii_lowercase();
    let display_lower = strip_scheme_for_display(url).to_ascii_lowercase();
    let url_lower = url.to_ascii_lowercase();
    if title_lower.starts_with(query_lower) || display_lower.starts_with(query_lower) {
        Some(0)
    } else if title_lower.contains(query_lower)
        || display_lower.contains(query_lower)
        || url_lower.contains(query_lower)
    {
        Some(1)
    } else {
        None
    }
}

pub fn strip_scheme_for_display(url: &str) -> String {
    let stripped = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    stripped.trim_end_matches('/').to_string()
}

pub fn search_engine_display_name(search_engine: &str) -> &'static str {
    match search_engine.trim().to_ascii_lowercase().as_str() {
        "" | "duckduckgo" | "ddg" => "DuckDuckGo",
        "google" => "Google",
        "bing" => "Bing",
        "brave" => "Brave",
        "startpage" => "Startpage",
        _ => "Custom Search",
    }
}

#[derive(Deserialize)]
struct DdgAcItem {
    phrase: String,
}

/// Parses DuckDuckGo `/ac/?q=...` JSON response (`[{"phrase":"..."}, ...]`), capped at 5 items.
pub fn parse_ddg_autocomplete_json(raw: &str) -> Vec<String> {
    let clean = raw.trim_start_matches('\u{FEFF}');
    let Ok(items) = serde_json::from_str::<Vec<DdgAcItem>>(clean) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(MAX_SECTION_DDG);
    let mut seen = HashSet::new();
    for item in items {
        let phrase = item.phrase.trim();
        if phrase.is_empty() {
            continue;
        }
        if seen.insert(phrase.to_ascii_lowercase()) {
            out.push(phrase.to_string());
            if out.len() >= MAX_SECTION_DDG {
                break;
            }
        }
    }
    out
}

/// 60-second TTL in-memory cache for DuckDuckGo autocomplete queries.
pub struct DdgSuggestionCache {
    entries: HashMap<String, (Instant, Vec<String>)>,
}

impl DdgSuggestionCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn get(&mut self, query: &str) -> Option<Vec<String>> {
        let key = query.trim().to_ascii_lowercase();
        let now = Instant::now();
        if let Some((ts, list)) = self.entries.get(&key) {
            if now.duration_since(*ts) <= DDG_CACHE_TTL {
                return Some(list.clone());
            }
        }
        self.entries.remove(&key);
        None
    }

    pub fn insert(&mut self, query: &str, suggestions: Vec<String>) {
        let key = query.trim().to_ascii_lowercase();
        if self.entries.len() >= 128 {
            let now = Instant::now();
            self.entries
                .retain(|_, (ts, _)| now.duration_since(*ts) <= DDG_CACHE_TTL);
            if self.entries.len() >= 128 {
                self.entries.clear();
            }
        }
        self.entries.insert(key, (Instant::now(), suggestions));
    }
}

/// Fetches search suggestions from DuckDuckGo (`https://duckduckgo.com/ac/?q=QUERY`) via WinHTTP.
pub fn fetch_ddg_suggestions(query: &str) -> Vec<String> {
    let encoded: String = form_urlencoded::byte_serialize(query.trim().as_bytes()).collect();
    if encoded.is_empty() {
        return Vec::new();
    }
    let base = std::env::var("MYNA_DDG_AC_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DDG_ENDPOINT.to_string());
    let full_url = if base.contains("{query}") {
        base.replace("{query}", &encoded)
    } else {
        format!("{base}{encoded}")
    };
    fetch_ddg_suggestions_url(&full_url)
}

pub fn fetch_ddg_suggestions_url(raw_url: &str) -> Vec<String> {
    http_get_text(raw_url)
        .map(|raw| parse_ddg_autocomplete_json(&raw))
        .unwrap_or_default()
}

struct WinHttpGuard(*mut core::ffi::c_void);

impl Drop for WinHttpGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn http_get_text(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url).ok()?;
    let is_https = match parsed.scheme() {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let host = parsed.host_str()?;
    let port = parsed.port_or_known_default()?;
    let mut path_and_query = parsed.path().to_string();
    if path_and_query.is_empty() {
        path_and_query.push('/');
    }
    if let Some(q) = parsed.query() {
        path_and_query.push('?');
        path_and_query.push_str(q);
    }

    let agent_w = to_wide(concat!("Myna/", env!("CARGO_PKG_VERSION")));
    let host_w = to_wide(host);
    let verb_w = to_wide("GET");
    let path_w = to_wide(&path_and_query);

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return None;
        }
        let _sg = WinHttpGuard(session);
        let _ = WinHttpSetTimeouts(
            session,
            DDG_TIMEOUT_MS,
            DDG_TIMEOUT_MS,
            DDG_TIMEOUT_MS,
            DDG_TIMEOUT_MS,
        );

        let conn = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), port, 0);
        if conn.is_null() {
            return None;
        }
        let _cg = WinHttpGuard(conn);

        let flags = if is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let req = WinHttpOpenRequest(
            conn,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if req.is_null() {
            return None;
        }
        let _rg = WinHttpGuard(req);

        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        let redirect_bytes = redirect_policy.to_ne_bytes();
        let _ = WinHttpSetOption(
            Some(req),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirect_bytes),
        );

        WinHttpSendRequest(req, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(req, std::ptr::null_mut()).ok()?;

        let mut status_code = 0u32;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut _),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .ok()?;
        if !(200..300).contains(&status_code) {
            return None;
        }

        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let mut read = 0u32;
            WinHttpReadData(req, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut read).ok()?;
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
            if out.len() > 64 * 1024 {
                break;
            }
        }
        String::from_utf8(out).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_newtab_links;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn suppresses_empty_internal_and_long_pasted_urls() {
        assert!(!should_show_omnibox(""));
        assert!(!should_show_omnibox("   "));
        assert!(!should_show_omnibox("myna://settings"));
        assert!(!should_show_omnibox("about:blank"));
        assert!(!should_show_omnibox(
            "https://example.com/some/very/long/pasted/path"
        ));
        assert!(should_show_omnibox("https://git"));
        assert!(should_show_omnibox("meta"));
    }

    #[test]
    fn ranks_typed_tabs_bookmarks_history_ddg_and_filters() {
        let tabs = vec![OpenTabSummary {
            id: 42,
            title: "Meta Business Suite".to_string(),
            url: "https://business.facebook.com".to_string(),
        }];
        let bookmarks = vec![BookmarkEntry {
            title: "Meta Business Suite".to_string(),
            url: "https://business.facebook.com/".to_string(),
            added: "2026-12-24T00:00:00Z".to_string(),
        }];
        let history = vec![HistoryEntry {
            id: 7,
            url: "https://developers.facebook.com/docs".to_string(),
            title: "Meta for Developers".to_string(),
            visited_at: 100,
            visit_count: 1,
        }];
        let ddg = vec![
            "meta business suite".to_string(),
            "meta business manager".to_string(),
        ];
        let filters = OmniboxFiltersConfig::default();

        let rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "meta",
            search_engine: "duckduckgo",
            tabs: &tabs,
            bookmarks: &bookmarks,
            history: &history,
            ddg_suggestions: &ddg,
            quick_links: &default_newtab_links(),
            show_search_suggestions: true,
            filters: &filters,
        });

        assert_eq!(rows[0].section, OmniboxSection::TopMatch);
        assert_eq!(rows[0].title, "meta.com");
        assert_eq!(rows[0].subtitle.as_deref(), Some("Meta"));
        assert_eq!(
            rows[0].target,
            OmniboxTarget::Navigate("https://meta.com".to_string())
        );
        assert_eq!(rows[1].section, OmniboxSection::Typed);
        assert!(rows[1].title.contains("Search for 'meta' with DuckDuckGo"));
        assert_eq!(rows[2].section, OmniboxSection::Tabs);
        assert_eq!(rows[2].target, OmniboxTarget::SwitchTab(42));
        assert_eq!(rows[3].section, OmniboxSection::Bookmarks);
        assert_eq!(rows[4].section, OmniboxSection::History);
        assert_eq!(rows[4].history_id, Some(7));
        assert_eq!(rows[5].section, OmniboxSection::SearchSuggestions);
        assert_eq!(rows[6].section, OmniboxSection::SearchSuggestions);

        // Toggle History filter off -> History section omitted cleanly.
        let no_hist = OmniboxFiltersConfig {
            history: false,
            bookmarks: true,
            tabs: true,
        };
        let filtered_rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "meta",
            search_engine: "duckduckgo",
            tabs: &tabs,
            bookmarks: &bookmarks,
            history: &history,
            ddg_suggestions: &ddg,
            quick_links: &default_newtab_links(),
            show_search_suggestions: true,
            filters: &no_hist,
        });
        assert!(!filtered_rows
            .iter()
            .any(|r| r.section == OmniboxSection::History));
    }

    #[test]
    fn parses_and_fetches_ddg_autocomplete_over_local_http() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local listener");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req = [0u8; 512];
                let _ = stream.read(&mut req);
                let body = r#"[{"phrase":"meta business suite"},{"phrase":"meta business manager"},{"phrase":"meta"}] "#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let url = format!("http://{addr}/ac/?q=meta");
        let got = fetch_ddg_suggestions_url(&url);
        let _ = server.join();
        assert_eq!(
            got,
            vec!["meta business suite", "meta business manager", "meta"]
        );
    }

    #[test]
    fn top_match_ranks_exact_root_host_above_high_visit_deep_urls() {
        let filters = OmniboxFiltersConfig::default();

        // 1) "facebook": root facebook.com (visit 1) must beat deep Meta Business URL (visit 50)
        let fb_history = vec![
            HistoryEntry {
                id: 1,
                url: "https://www.facebook.com/business/tools/meta-business-suite?bm=1".to_string(),
                title: "Meta Business Suite - Facebook".to_string(),
                visited_at: 500,
                visit_count: 50,
            },
            HistoryEntry {
                id: 2,
                url: "https://www.facebook.com/".to_string(),
                title: "Facebook".to_string(),
                visited_at: 100,
                visit_count: 1,
            },
        ];
        let fb_rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "facebook",
            search_engine: "duckduckgo",
            tabs: &[],
            bookmarks: &[],
            history: &fb_history,
            ddg_suggestions: &[],
            quick_links: &default_newtab_links(),
            show_search_suggestions: false,
            filters: &filters,
        });
        assert_eq!(fb_rows[0].section, OmniboxSection::TopMatch);
        assert_eq!(fb_rows[0].title, "facebook.com");
        assert_eq!(
            fb_rows[0].target,
            OmniboxTarget::Navigate("https://www.facebook.com/".to_string())
        );

        // 2) "youtube": root youtube.com (visit 3) beats youtube.com/watch?v=abc (visit 20) & m.youtube.com (visit 25)
        let yt_history = vec![
            HistoryEntry {
                id: 1,
                url: "https://m.youtube.com/watch?v=abc".to_string(),
                title: "Subdomain video".to_string(),
                visited_at: 200,
                visit_count: 25,
            },
            HistoryEntry {
                id: 2,
                url: "https://www.youtube.com/watch?v=abc".to_string(),
                title: "Video - YouTube".to_string(),
                visited_at: 220,
                visit_count: 20,
            },
            HistoryEntry {
                id: 3,
                url: "https://www.youtube.com/".to_string(),
                title: "YouTube".to_string(),
                visited_at: 180,
                visit_count: 3,
            },
        ];
        let yt_rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "youtube",
            search_engine: "duckduckgo",
            tabs: &[],
            bookmarks: &[],
            history: &yt_history,
            ddg_suggestions: &[],
            quick_links: &default_newtab_links(),
            show_search_suggestions: false,
            filters: &filters,
        });
        assert_eq!(yt_rows[0].section, OmniboxSection::TopMatch);
        assert_eq!(yt_rows[0].title, "youtube.com");
        assert_eq!(yt_rows[0].subtitle.as_deref(), Some("YouTube"));
        assert_eq!(
            yt_rows[0].target,
            OmniboxTarget::Navigate("https://www.youtube.com/".to_string())
        );
        assert_eq!(yt_rows[1].section, OmniboxSection::Typed);

        // 3) "meta": Tier 0 exact host meta.com (visit 2) beats Tier 3 business.facebook.com (visit 10)
        let meta_history = vec![
            HistoryEntry {
                id: 10,
                url: "https://business.facebook.com/".to_string(),
                title: "Meta Business Suite".to_string(),
                visited_at: 400,
                visit_count: 10,
            },
            HistoryEntry {
                id: 11,
                url: "https://meta.com/".to_string(),
                title: "Meta".to_string(),
                visited_at: 200,
                visit_count: 2,
            },
        ];
        let meta_rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "meta",
            search_engine: "duckduckgo",
            tabs: &[],
            bookmarks: &[],
            history: &meta_history,
            ddg_suggestions: &[],
            quick_links: &default_newtab_links(),
            show_search_suggestions: false,
            filters: &filters,
        });
        assert_eq!(meta_rows[0].section, OmniboxSection::TopMatch);
        assert_eq!(meta_rows[0].title, "meta.com");
        assert_eq!(
            meta_rows[0].target,
            OmniboxTarget::Navigate("https://meta.com/".to_string())
        );

        // 4) Quick links fallback yields Top Match for "github"
        let gh_rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "github",
            search_engine: "duckduckgo",
            tabs: &[],
            bookmarks: &[],
            history: &[],
            ddg_suggestions: &[],
            quick_links: &default_newtab_links(),
            show_search_suggestions: false,
            filters: &filters,
        });
        assert_eq!(gh_rows[0].section, OmniboxSection::TopMatch);
        assert_eq!(gh_rows[0].title, "github.com");
        assert_eq!(
            gh_rows[0].target,
            OmniboxTarget::Navigate("https://github.com".to_string())
        );

        // 5) Unmatched query has no Top Match; "What you typed" stays index 0
        let none_rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "xyzabc123",
            search_engine: "duckduckgo",
            tabs: &[],
            bookmarks: &[],
            history: &fb_history,
            ddg_suggestions: &[],
            quick_links: &default_newtab_links(),
            show_search_suggestions: false,
            filters: &filters,
        });
        assert_eq!(none_rows[0].section, OmniboxSection::Typed);
        assert!(none_rows[0]
            .title
            .contains("Search for 'xyzabc123' with DuckDuckGo"));

        // 6) Short 1-char query skips title/path Top Match (tiers 3 and 4 require >= 2 chars)
        let short_history = vec![HistoryEntry {
            id: 99,
            url: "https://example.org/q-guide".to_string(),
            title: "Quail Reference".to_string(),
            visited_at: 999,
            visit_count: 50,
        }];
        let short_rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "q",
            search_engine: "duckduckgo",
            tabs: &[],
            bookmarks: &[],
            history: &short_history,
            ddg_suggestions: &[],
            quick_links: &default_newtab_links(),
            show_search_suggestions: false,
            filters: &filters,
        });
        assert_eq!(short_rows[0].section, OmniboxSection::Typed);

        // 7) adsmanager.facebook.com deep URL in History vs built-in well-known facebook.com fallback
        let ads_only_history = vec![
            HistoryEntry {
                id: 201,
                url: "https://adsmanager.facebook.com/adsmanager/manage/campaigns?nav_source=no_referrer"
                    .to_string(),
                title: "Ads Manager".to_string(),
                visited_at: 800,
                visit_count: 40,
            },
            HistoryEntry {
                id: 202,
                url: "https://m.facebook.com/".to_string(),
                title: "Mobile Facebook".to_string(),
                visited_at: 700,
                visit_count: 5,
            },
        ];
        let fb_builtin_rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "facebook",
            search_engine: "duckduckgo",
            tabs: &[],
            bookmarks: &[],
            history: &ads_only_history,
            ddg_suggestions: &[],
            quick_links: &default_newtab_links(),
            show_search_suggestions: false,
            filters: &filters,
        });
        assert_eq!(fb_builtin_rows[0].section, OmniboxSection::TopMatch);
        assert_eq!(fb_builtin_rows[0].title, "facebook.com");
        assert_eq!(
            fb_builtin_rows[0].target,
            OmniboxTarget::Navigate("https://facebook.com".to_string())
        );

        // 8) Inline completion suffix matches prefix only
        assert_eq!(
            inline_completion_suffix("facebook", "facebook.com"),
            Some(".com")
        );
        assert_eq!(
            inline_completion_suffix("Face", "facebook.com"),
            Some("book.com")
        );
        assert_eq!(
            inline_completion_suffix("facebook.com", "facebook.com"),
            None
        );
        assert_eq!(
            inline_completion_suffix("meta", "business.facebook.com"),
            None
        );
        assert_eq!(inline_completion_suffix("facebookx", "facebook.com"), None);
    }
}
