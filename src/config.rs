use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const DEFAULT_HOMEPAGE: &str = "https://duckduckgo.com";
pub const DEFAULT_SEARCH_ENGINE: &str = "duckduckgo";
pub const DEFAULT_DOH_RESOLVER: &str = "https://cloudflare-dns.com/dns-query";
pub const DEFAULT_MEMORY_LIMIT_MB: u32 = 1024;
pub const MIN_MEMORY_LIMIT_MB: u32 = 256;
pub const MAX_MEMORY_LIMIT_MB: u32 = 32768;
pub const DEFAULT_MEMORY_SAVER_TIMEOUT_MINUTES: u32 = 15;
pub const DEFAULT_DOWNLOAD_DIR: &str = "%USERPROFILE%\\Downloads";

pub fn default_download_dir() -> String {
    DEFAULT_DOWNLOAD_DIR.to_string()
}

pub fn default_downloads_show_bar() -> bool {
    true
}

pub fn default_downloads_auto_hide_bar() -> bool {
    true
}

pub fn default_history_record() -> bool {
    true
}

pub fn default_history_auto_delete() -> String {
    "never".to_string()
}

pub fn default_omnibox_filter_enabled() -> bool {
    true
}

pub fn default_search_suggestions_enabled() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OmniboxFiltersConfig {
    #[serde(default = "default_omnibox_filter_enabled")]
    pub history: bool,
    #[serde(default = "default_omnibox_filter_enabled")]
    pub bookmarks: bool,
    #[serde(default = "default_omnibox_filter_enabled")]
    pub tabs: bool,
}

impl Default for OmniboxFiltersConfig {
    fn default() -> Self {
        Self {
            history: true,
            bookmarks: true,
            tabs: true,
        }
    }
}

/// Normalizes persisted history auto-delete policies to one of `never`, `30d`, `90d`, `1y`.
pub fn normalize_history_auto_delete(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "30d" => "30d".to_string(),
        "90d" => "90d".to_string(),
        "1y" => "1y".to_string(),
        _ => "never".to_string(),
    }
}

/// Expands Windows `%VAR%` environment variables using an explicit lookup function.
pub fn expand_env_vars_with<F>(raw: &str, mut lookup: F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 1..];
        if let Some(end) = after_start.find('%') {
            let var_name = &after_start[..end];
            if !var_name.is_empty() {
                if let Some(val) = lookup(var_name) {
                    out.push_str(&val);
                    rest = &after_start[end + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(var_name);
            out.push('%');
            rest = &after_start[end + 1..];
        } else {
            out.push('%');
            out.push_str(after_start);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Expands `%VAR%` placeholders against the process environment.
pub fn expand_env_vars(raw: &str) -> String {
    expand_env_vars_with(raw, |name| std::env::var(name).ok())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadConfig {
    #[serde(default = "default_download_dir")]
    pub dir: String,
    pub ask_where_to_save: bool,
    #[serde(default = "default_downloads_show_bar")]
    pub show_bar: bool,
    #[serde(default = "default_downloads_auto_hide_bar")]
    pub auto_hide_bar: bool,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            dir: default_download_dir(),
            ask_where_to_save: false,
            show_bar: default_downloads_show_bar(),
            auto_hide_bar: default_downloads_auto_hide_bar(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryConfig {
    #[serde(default = "default_history_record")]
    pub record: bool,
    #[serde(default = "default_history_auto_delete")]
    pub auto_delete: String,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            record: default_history_record(),
            auto_delete: default_history_auto_delete(),
        }
    }
}

pub fn default_check_updates() -> bool {
    true
}

pub fn default_show_memory_indicator() -> bool {
    true
}

pub fn default_memory_limit_auto_discard() -> bool {
    true
}

pub fn clamp_memory_limit_mb(limit_mb: u32) -> u32 {
    limit_mb.clamp(MIN_MEMORY_LIMIT_MB, MAX_MEMORY_LIMIT_MB)
}

pub fn clamp_renderer_process_limit(limit: u32) -> u32 {
    if limit == 0 {
        0
    } else {
        limit.clamp(2, 8)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickLink {
    pub title: String,
    pub url: String,
}

pub fn default_newtab_links() -> Vec<QuickLink> {
    vec![
        QuickLink {
            title: "Google".to_string(),
            url: "https://google.com".to_string(),
        },
        QuickLink {
            title: "DuckDuckGo".to_string(),
            url: "https://duckduckgo.com".to_string(),
        },
        QuickLink {
            title: "GitHub".to_string(),
            url: "https://github.com".to_string(),
        },
        QuickLink {
            title: "YouTube".to_string(),
            url: "https://youtube.com".to_string(),
        },
        QuickLink {
            title: "Wikipedia".to_string(),
            url: "https://wikipedia.org".to_string(),
        },
        QuickLink {
            title: "Reddit".to_string(),
            url: "https://reddit.com".to_string(),
        },
    ]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Phase2Config {
    pub adblock: bool,
    pub doh: bool,
    pub doh_resolver: String,
}

impl Default for Phase2Config {
    fn default() -> Self {
        Self {
            adblock: false,
            doh: false,
            doh_resolver: DEFAULT_DOH_RESOLVER.to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemorySaverConfig {
    pub enabled: bool,
    pub timeout_minutes: u32,
    pub aggressive: bool,
    pub hidden_grace_secs: u32,
}

impl Default for MemorySaverConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            timeout_minutes: DEFAULT_MEMORY_SAVER_TIMEOUT_MINUTES,
            aggressive: false,
            hidden_grace_secs: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryLimitConfig {
    pub enabled: bool,
    pub limit_mb: u32,
    #[serde(default = "default_memory_limit_auto_discard")]
    pub auto_discard: bool,
    pub renderer_process_limit: u32,
}

impl Default for MemoryLimitConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            limit_mb: DEFAULT_MEMORY_LIMIT_MB,
            auto_discard: default_memory_limit_auto_discard(),
            renderer_process_limit: 0,
        }
    }
}

impl MemoryLimitConfig {
    pub fn effective_limit_mb(&self) -> u32 {
        clamp_memory_limit_mb(self.limit_mb)
    }

    pub fn effective_renderer_limit(&self) -> u32 {
        clamp_renderer_process_limit(self.renderer_process_limit)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub homepage: String,
    pub search_engine: String,
    pub theme: Theme,
    pub private_window_default: bool,
    #[serde(default = "default_check_updates")]
    pub check_updates: bool,
    #[serde(default = "default_show_memory_indicator")]
    pub show_memory_indicator: bool,
    #[serde(default)]
    pub memory_saver: MemorySaverConfig,
    #[serde(default)]
    pub memory_limit: MemoryLimitConfig,
    #[serde(default)]
    pub download: DownloadConfig,
    #[serde(default)]
    pub history: HistoryConfig,
    #[serde(default = "default_search_suggestions_enabled")]
    pub search_suggestions_enabled: bool,
    #[serde(default)]
    pub omnibox_filters: OmniboxFiltersConfig,
    #[serde(default = "default_newtab_links")]
    pub newtab_links: Vec<QuickLink>,
    pub phase2: Phase2Config,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            homepage: DEFAULT_HOMEPAGE.to_string(),
            search_engine: DEFAULT_SEARCH_ENGINE.to_string(),
            theme: Theme::System,
            private_window_default: false,
            check_updates: default_check_updates(),
            show_memory_indicator: default_show_memory_indicator(),
            memory_saver: MemorySaverConfig::default(),
            memory_limit: MemoryLimitConfig::default(),
            download: DownloadConfig::default(),
            history: HistoryConfig::default(),
            search_suggestions_enabled: default_search_suggestions_enabled(),
            omnibox_filters: OmniboxFiltersConfig::default(),
            newtab_links: default_newtab_links(),
            phase2: Phase2Config::default(),
        }
    }
}

impl Config {
    /// Loads `%APPDATA%\MyBrowser\config.json`, creating a default file if absent.
    pub fn load_or_create() -> Result<Self> {
        let path = config_file_path()?;
        match fs::read_to_string(&path) {
            Ok(contents) => {
                let clean = contents.trim_start_matches('\u{FEFF}');
                let mut cfg: Config = serde_json::from_str(clean)
                    .with_context(|| format!("Failed to parse config at {}", path.display()))?;
                cfg.memory_limit.limit_mb = clamp_memory_limit_mb(cfg.memory_limit.limit_mb);
                cfg.memory_limit.renderer_process_limit =
                    clamp_renderer_process_limit(cfg.memory_limit.renderer_process_limit);
                if cfg.download.dir.trim().is_empty() {
                    cfg.download.dir = default_download_dir();
                }
                cfg.history.auto_delete = normalize_history_auto_delete(&cfg.history.auto_delete);
                Ok(cfg)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let config = Self::default();
                config.save()?;
                Ok(config)
            }
            Err(err) => {
                Err(err).with_context(|| format!("Failed to read config at {}", path.display()))
            }
        }
    }

    /// Persists the configuration to `%APPDATA%\MyBrowser\config.json`.
    pub fn save(&self) -> Result<()> {
        let path = config_file_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create config directory {}", parent.display())
            })?;
        }
        let json = serde_json::to_string_pretty(self).context("Failed to serialize config")?;
        fs::write(&path, format!("{json}\n"))
            .with_context(|| format!("Failed to write config at {}", path.display()))?;
        Ok(())
    }
}

/// Returns `%APPDATA%\MyBrowser`.
pub fn app_data_dir() -> Result<PathBuf> {
    let appdata = std::env::var_os("APPDATA").context("APPDATA environment variable is not set")?;
    Ok(PathBuf::from(appdata).join("MyBrowser"))
}

/// Returns `%APPDATA%\MyBrowser\config.json`.
pub fn config_file_path() -> Result<PathBuf> {
    Ok(app_data_dir()?.join("config.json"))
}

/// Returns `%LOCALAPPDATA%\MyBrowser\WebView2` for WebView2 runtime user data.
pub fn webview_user_data_dir() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .context("Neither LOCALAPPDATA nor APPDATA environment variable is set")?;
    Ok(PathBuf::from(base).join("MyBrowser").join("WebView2"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_and_unknown_fields_load_with_defaults() {
        let raw = r#"{
            "homepage": "https://example.com",
            "unknown_key": 123,
            "phase2": {
                "adblock": true,
                "extra": "ignored"
            }
        }"#;
        let cfg: Config = serde_json::from_str(raw).expect("parse partial config");
        assert_eq!(cfg.homepage, "https://example.com");
        assert_eq!(cfg.search_engine, DEFAULT_SEARCH_ENGINE);
        assert_eq!(cfg.theme, Theme::System);
        assert!(!cfg.private_window_default);
        assert!(cfg.check_updates);
        assert!(cfg.show_memory_indicator);
        assert!(cfg.memory_saver.enabled);
        assert_eq!(cfg.memory_saver.timeout_minutes, 15);
        assert!(!cfg.memory_saver.aggressive);
        assert_eq!(cfg.memory_saver.hidden_grace_secs, 0);
        assert!(!cfg.memory_limit.enabled);
        assert_eq!(cfg.memory_limit.limit_mb, DEFAULT_MEMORY_LIMIT_MB);
        assert!(cfg.memory_limit.auto_discard);
        assert_eq!(cfg.memory_limit.renderer_process_limit, 0);
        assert_eq!(cfg.download.dir, DEFAULT_DOWNLOAD_DIR);
        assert!(!cfg.download.ask_where_to_save);
        assert!(cfg.download.show_bar);
        assert!(cfg.download.auto_hide_bar);
        assert!(cfg.history.record);
        assert_eq!(cfg.history.auto_delete, "never");
        assert!(cfg.search_suggestions_enabled);
        assert!(cfg.omnibox_filters.history);
        assert!(cfg.omnibox_filters.bookmarks);
        assert!(cfg.omnibox_filters.tabs);
        assert_eq!(cfg.newtab_links.len(), 6);
        assert!(cfg.phase2.adblock);
        assert!(!cfg.phase2.doh);
        assert_eq!(cfg.phase2.doh_resolver, DEFAULT_DOH_RESOLVER);
    }

    #[test]
    fn default_config_serializes_expected_schema() {
        let json = serde_json::to_string_pretty(&Config::default()).expect("serialize default");
        let value: serde_json::Value = serde_json::from_str(&json).expect("reparse json");
        assert_eq!(value["homepage"], "https://duckduckgo.com");
        assert_eq!(value["search_engine"], "duckduckgo");
        assert_eq!(value["theme"], "system");
        assert_eq!(value["private_window_default"], false);
        assert_eq!(value["check_updates"], true);
        assert_eq!(value["show_memory_indicator"], true);
        assert_eq!(value["memory_saver"]["enabled"], true);
        assert_eq!(value["memory_saver"]["timeout_minutes"], 15);
        assert_eq!(value["memory_saver"]["aggressive"], false);
        assert_eq!(value["memory_saver"]["hidden_grace_secs"], 0);
        assert_eq!(value["memory_limit"]["enabled"], false);
        assert_eq!(value["memory_limit"]["limit_mb"], 1024);
        assert_eq!(value["memory_limit"]["auto_discard"], true);
        assert_eq!(value["memory_limit"]["renderer_process_limit"], 0);
        assert_eq!(value["download"]["dir"], DEFAULT_DOWNLOAD_DIR);
        assert_eq!(value["download"]["ask_where_to_save"], false);
        assert_eq!(value["download"]["show_bar"], true);
        assert_eq!(value["download"]["auto_hide_bar"], true);
        assert_eq!(value["history"]["record"], true);
        assert_eq!(value["history"]["auto_delete"], "never");
        assert_eq!(value["search_suggestions_enabled"], true);
        assert_eq!(value["omnibox_filters"]["history"], true);
        assert_eq!(value["omnibox_filters"]["bookmarks"], true);
        assert_eq!(value["omnibox_filters"]["tabs"], true);
        assert_eq!(value["newtab_links"].as_array().map(|a| a.len()), Some(6));
        assert_eq!(value["phase2"]["adblock"], false);
        assert_eq!(value["phase2"]["doh"], false);
        assert_eq!(
            value["phase2"]["doh_resolver"],
            "https://cloudflare-dns.com/dns-query"
        );
    }

    #[test]
    fn expands_env_vars_and_normalizes_history_policy() {
        let out = expand_env_vars_with(r"%USERPROFILE%\Downloads\%UNKNOWN%", |k| {
            if k == "USERPROFILE" {
                Some(r"C:\Users\Alice".to_string())
            } else {
                None
            }
        });
        assert_eq!(out, r"C:\Users\Alice\Downloads\%UNKNOWN%");
        assert_eq!(normalize_history_auto_delete("30D"), "30d");
        assert_eq!(normalize_history_auto_delete("90d"), "90d");
        assert_eq!(normalize_history_auto_delete("1y"), "1y");
        assert_eq!(normalize_history_auto_delete("invalid"), "never");
    }
}
