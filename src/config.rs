use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const DEFAULT_HOMEPAGE: &str = "https://duckduckgo.com";
pub const DEFAULT_SEARCH_ENGINE: &str = "duckduckgo";
pub const DEFAULT_DOH_RESOLVER: &str = "https://cloudflare-dns.com/dns-query";

pub fn default_check_updates() -> bool {
    true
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
pub struct Config {
    pub homepage: String,
    pub search_engine: String,
    pub theme: Theme,
    pub private_window_default: bool,
    #[serde(default = "default_check_updates")]
    pub check_updates: bool,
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
            Ok(contents) => serde_json::from_str(&contents)
                .with_context(|| format!("Failed to parse config at {}", path.display())),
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
        assert_eq!(value["newtab_links"].as_array().map(|a| a.len()), Some(6));
        assert_eq!(value["phase2"]["adblock"], false);
        assert_eq!(value["phase2"]["doh"], false);
        assert_eq!(
            value["phase2"]["doh_resolver"],
            "https://cloudflare-dns.com/dns-query"
        );
    }
}
