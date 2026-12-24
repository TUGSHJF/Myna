use serde::{Deserialize, Serialize};

use crate::config::{
    clamp_memory_limit_mb, clamp_renderer_process_limit, default_download_dir,
    default_downloads_auto_hide_bar, default_downloads_show_bar, default_history_auto_delete,
    default_history_record, default_memory_limit_auto_discard, normalize_history_auto_delete,
    Config, Theme, DEFAULT_MEMORY_LIMIT_MB, MAX_MEMORY_LIMIT_MB, MIN_MEMORY_LIMIT_MB,
};
use crate::downloads::download_dir as resolve_download_dir;
use crate::ui::theme::EffectiveTheme;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsSavePayload {
    pub theme: Theme,
    pub search_engine: String,
    pub custom_search_url: String,
    pub homepage: String,
    #[serde(default = "crate::config::default_search_suggestions_enabled")]
    pub search_suggestions_enabled: bool,
    #[serde(default = "crate::config::default_omnibox_filter_enabled")]
    pub omnibox_history: bool,
    #[serde(default = "crate::config::default_omnibox_filter_enabled")]
    pub omnibox_bookmarks: bool,
    #[serde(default = "crate::config::default_omnibox_filter_enabled")]
    pub omnibox_tabs: bool,
    pub check_updates: bool,
    #[serde(default = "crate::config::default_show_memory_indicator")]
    pub show_memory_indicator: bool,
    pub memory_saver_enabled: bool,
    pub memory_saver_timeout_minutes: u32,
    pub memory_saver_aggressive: bool,
    pub memory_saver_hidden_grace_secs: u32,
    pub memory_limit_enabled: bool,
    pub memory_limit_mb: u32,
    #[serde(default = "default_memory_limit_auto_discard")]
    pub memory_limit_auto_discard: bool,
    pub renderer_process_limit: u32,
    #[serde(default = "default_download_dir")]
    pub download_dir: String,
    #[serde(default)]
    pub download_ask_where_to_save: bool,
    #[serde(default = "default_downloads_show_bar")]
    pub download_show_bar: bool,
    #[serde(default = "default_downloads_auto_hide_bar")]
    pub download_auto_hide_bar: bool,
    #[serde(default = "default_history_record")]
    pub history_record: bool,
    #[serde(default = "default_history_auto_delete")]
    pub history_auto_delete: String,
}

impl Default for SettingsSavePayload {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            search_engine: "duckduckgo".to_string(),
            custom_search_url: String::new(),
            homepage: "https://duckduckgo.com".to_string(),
            search_suggestions_enabled: true,
            omnibox_history: true,
            omnibox_bookmarks: true,
            omnibox_tabs: true,
            check_updates: true,
            show_memory_indicator: true,
            memory_saver_enabled: true,
            memory_saver_timeout_minutes: 15,
            memory_saver_aggressive: false,
            memory_saver_hidden_grace_secs: 0,
            memory_limit_enabled: false,
            memory_limit_mb: DEFAULT_MEMORY_LIMIT_MB,
            memory_limit_auto_discard: default_memory_limit_auto_discard(),
            renderer_process_limit: 0,
            download_dir: default_download_dir(),
            download_ask_where_to_save: false,
            download_show_bar: default_downloads_show_bar(),
            download_auto_hide_bar: default_downloads_auto_hide_bar(),
            history_record: default_history_record(),
            history_auto_delete: default_history_auto_delete(),
        }
    }
}

/// Applies a JSON payload sent from `myna://settings` onto `config`, returning
/// whether the theme changed.
pub fn apply_settings_json(config: &mut Config, json_str: &str) -> Result<bool, String> {
    let payload: SettingsSavePayload =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid settings payload: {e}"))?;

    let theme_changed = config.theme != payload.theme;
    config.theme = payload.theme;

    let engine = match payload.search_engine.trim().to_ascii_lowercase().as_str() {
        "duckduckgo" | "ddg" => "duckduckgo".to_string(),
        "google" => "google".to_string(),
        "bing" => "bing".to_string(),
        "custom" => {
            let custom = payload.custom_search_url.trim();
            if custom.is_empty() {
                config.search_engine.clone()
            } else {
                custom.to_string()
            }
        }
        other if !other.is_empty() => payload.search_engine.trim().to_string(),
        _ => "duckduckgo".to_string(),
    };
    config.search_engine = engine;

    let homepage = payload.homepage.trim();
    if !homepage.is_empty() {
        config.homepage = homepage.to_string();
    }
    config.search_suggestions_enabled = payload.search_suggestions_enabled;
    config.omnibox_filters.history = payload.omnibox_history;
    config.omnibox_filters.bookmarks = payload.omnibox_bookmarks;
    config.omnibox_filters.tabs = payload.omnibox_tabs;
    config.check_updates = payload.check_updates;
    config.show_memory_indicator = payload.show_memory_indicator;
    config.memory_saver.enabled = payload.memory_saver_enabled;
    config.memory_saver.timeout_minutes = payload.memory_saver_timeout_minutes;
    config.memory_saver.aggressive = payload.memory_saver_aggressive;
    config.memory_saver.hidden_grace_secs = payload.memory_saver_hidden_grace_secs;
    config.memory_limit.enabled = payload.memory_limit_enabled;
    config.memory_limit.limit_mb = clamp_memory_limit_mb(payload.memory_limit_mb);
    config.memory_limit.auto_discard = payload.memory_limit_auto_discard;
    config.memory_limit.renderer_process_limit =
        clamp_renderer_process_limit(payload.renderer_process_limit);
    let dl_dir = payload.download_dir.trim();
    config.download.dir = if dl_dir.is_empty() {
        default_download_dir()
    } else {
        dl_dir.to_string()
    };
    config.download.ask_where_to_save = payload.download_ask_where_to_save;
    config.download.show_bar = payload.download_show_bar;
    config.download.auto_hide_bar = payload.download_auto_hide_bar;
    config.history.record = payload.history_record;
    config.history.auto_delete = normalize_history_auto_delete(&payload.history_auto_delete);
    Ok(theme_changed)
}

#[derive(Serialize)]
struct InitialSettingsState<'a> {
    theme: &'static str,
    search_engine: &'static str,
    custom_search_url: &'a str,
    homepage: &'a str,
    search_suggestions_enabled: bool,
    omnibox_history: bool,
    omnibox_bookmarks: bool,
    omnibox_tabs: bool,
    check_updates: bool,
    show_memory_indicator: bool,
    memory_saver_enabled: bool,
    memory_saver_timeout_minutes: u32,
    memory_saver_aggressive: bool,
    memory_saver_hidden_grace_secs: u32,
    memory_limit_enabled: bool,
    memory_limit_mb: u32,
    memory_limit_auto_discard: bool,
    renderer_process_limit: u32,
    download_dir: &'a str,
    download_dir_resolved: String,
    download_ask_where_to_save: bool,
    download_show_bar: bool,
    download_auto_hide_bar: bool,
    history_record: bool,
    history_auto_delete: &'a str,
    active_section: &'a str,
    version: &'static str,
    arch: &'static str,
    last_checked: &'a str,
}

/// Renders the built-in Candy Settings page (`myna://settings`).
pub fn render_settings_page(
    config: &Config,
    effective: EffectiveTheme,
    active_section: &str,
    last_checked: Option<&str>,
) -> String {
    let (engine_kind, custom_url) = split_search_engine(&config.search_engine);
    let theme_key = match config.theme {
        Theme::System => "system",
        Theme::Light => "light",
        Theme::Dark => "dark",
    };
    let section = match active_section {
        "appearance" | "search" | "downloads" | "history" | "performance" | "privacy"
        | "updates" | "about" => active_section,
        _ => "appearance",
    };
    let resolved_dl_dir = resolve_download_dir(&config.download)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| config.download.dir.clone());

    let state = InitialSettingsState {
        theme: theme_key,
        search_engine: engine_kind,
        custom_search_url: custom_url,
        homepage: &config.homepage,
        search_suggestions_enabled: config.search_suggestions_enabled,
        omnibox_history: config.omnibox_filters.history,
        omnibox_bookmarks: config.omnibox_filters.bookmarks,
        omnibox_tabs: config.omnibox_filters.tabs,
        check_updates: config.check_updates,
        show_memory_indicator: config.show_memory_indicator,
        memory_saver_enabled: config.memory_saver.enabled,
        memory_saver_timeout_minutes: config.memory_saver.timeout_minutes,
        memory_saver_aggressive: config.memory_saver.aggressive,
        memory_saver_hidden_grace_secs: config.memory_saver.hidden_grace_secs,
        memory_limit_enabled: config.memory_limit.enabled,
        memory_limit_mb: config.memory_limit.effective_limit_mb(),
        memory_limit_auto_discard: config.memory_limit.auto_discard,
        renderer_process_limit: config.memory_limit.effective_renderer_limit(),
        download_dir: &config.download.dir,
        download_dir_resolved: resolved_dl_dir,
        download_ask_where_to_save: config.download.ask_where_to_save,
        download_show_bar: config.download.show_bar,
        download_auto_hide_bar: config.download.auto_hide_bar,
        history_record: config.history.record,
        history_auto_delete: &config.history.auto_delete,
        active_section: section,
        version: env!("CARGO_PKG_VERSION"),
        arch: std::env::consts::ARCH,
        last_checked: last_checked.unwrap_or("Not checked manually this session"),
    };
    let state_json = serde_json::to_string(&state)
        .unwrap_or_else(|_| "{}".to_string())
        .replace('<', "\\u003c");

    let is_dark = effective.is_dark();
    let (
        bg_css,
        panel_bg,
        card_bg,
        card_hover,
        border,
        input_bg,
        text,
        muted,
        accent_start,
        accent_mid,
        accent_end,
    ) = if is_dark {
        (
            "linear-gradient(135deg, #1B1230 0%, #2A1B3D 52%, #3A1F3A 100%)",
            "rgba(255, 255, 255, 0.05)",
            "rgba(255, 255, 255, 0.07)",
            "rgba(255, 255, 255, 0.13)",
            "#5C3A6E",
            "#2A1B3D",
            "#F5E6FF",
            "#C9B3E0",
            "#7B3FFF",
            "#FF4DA6",
            "#FF7F6A",
        )
    } else {
        (
            "linear-gradient(135deg, #F8E8FF 0%, #FFD6E8 52%, #FFE9D6 100%)",
            "rgba(255, 255, 255, 0.62)",
            "rgba(255, 255, 255, 0.78)",
            "rgba(255, 255, 255, 0.96)",
            "#FFB3D1",
            "#FFFFFF",
            "#2A1B3D",
            "#6B4C7A",
            "#A56EFF",
            "#FF7EB3",
            "#FFA07A",
        )
    };

    let version = env!("CARGO_PKG_VERSION");

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>Settings</title>
<style>
  :root {{
    color-scheme: {color_scheme};
    --panel-bg: {panel_bg};
    --card-bg: {card_bg};
    --card-hover: {card_hover};
    --border: {border};
    --input-bg: {input_bg};
    --text: {text};
    --muted: {muted};
    --accent: linear-gradient(135deg, {accent_start}, {accent_mid} 55%, {accent_end});
    --accent-focus: {accent_mid};
  }}
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  html, body {{ min-height: 100%; }}
  body {{
    font-family: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
    background: {bg_css};
    color: var(--text);
    display: flex;
    flex-direction: column;
    min-height: 100vh;
    padding: 24px 28px 20px;
  }}
  .shell {{
    width: 100%;
    max-width: 920px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    flex: 1;
    gap: 18px;
  }}
  .topbar {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 20px;
    border-radius: 18px;
    background: var(--card-bg);
    border: 1px solid var(--border);
    backdrop-filter: blur(18px);
  }}
  .topbar h1 {{
    font-size: 20px;
    font-weight: 700;
    letter-spacing: -0.02em;
    background: var(--accent);
    -webkit-background-clip: text;
    -webkit-text-fill-color: transparent;
  }}
  .btn-subtle {{
    padding: 8px 16px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.14s ease, border-color 0.14s ease;
  }}
  .btn-subtle:hover {{
    background: var(--card-hover);
    border-color: var(--accent-focus);
  }}
  .btn-accent {{
    padding: 9px 20px;
    border-radius: 999px;
    border: none;
    background: var(--accent);
    color: #ffffff;
    font: inherit;
    font-size: 13px;
    font-weight: 700;
    cursor: pointer;
    box-shadow: 0 6px 18px rgba(0, 0, 0, 0.18);
    transition: transform 0.12s ease, opacity 0.12s ease;
  }}
  .btn-accent:hover:not(:disabled) {{ transform: translateY(-1px); }}
  .btn-accent:disabled {{ opacity: 0.6; cursor: default; }}
  .layout {{
    display: flex;
    gap: 20px;
    flex: 1;
    align-items: flex-start;
  }}
  .sidebar {{
    width: 180px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px;
    border-radius: 18px;
    background: var(--panel-bg);
    border: 1px solid var(--border);
    backdrop-filter: blur(18px);
  }}
  .nav-btn {{
    text-align: left;
    padding: 10px 14px;
    border-radius: 12px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--muted);
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.12s ease, color 0.12s ease, border-color 0.12s ease;
  }}
  .nav-btn:hover {{
    background: var(--card-bg);
    color: var(--text);
  }}
  .nav-btn.active {{
    background: var(--card-hover);
    color: var(--text);
    border-color: var(--accent-focus);
  }}
  .content {{
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }}
  .section {{ display: none; flex-direction: column; gap: 14px; }}
  .section.active {{ display: flex; }}
  .card {{
    padding: 20px 22px;
    border-radius: 18px;
    background: var(--card-bg);
    border: 1px solid var(--border);
    backdrop-filter: blur(18px);
    display: flex;
    flex-direction: column;
    gap: 14px;
  }}
  .card h2 {{
    font-size: 16px;
    font-weight: 700;
  }}
  .desc {{
    font-size: 13px;
    color: var(--muted);
    line-height: 1.5;
  }}
  .pill-group {{
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }}
  .pill-radio {{
    padding: 8px 18px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--input-bg);
    color: var(--text);
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    cursor: pointer;
    transition: border-color 0.14s ease, background 0.14s ease;
  }}
  .pill-radio:hover {{
    border-color: var(--accent-focus);
  }}
  .pill-radio.active {{
    background: var(--accent);
    border-color: transparent;
    color: #ffffff;
  }}
  .field {{
    display: flex;
    flex-direction: column;
    gap: 6px;
  }}
  .field.hidden {{
    display: none;
  }}
  .field label {{
    font-size: 13px;
    font-weight: 600;
    color: var(--muted);
  }}
  .input {{
    width: 100%;
    height: 38px;
    padding: 0 14px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--input-bg);
    color: var(--text);
    font: inherit;
    font-size: 14px;
    outline: none;
    transition: border-color 0.14s ease, box-shadow 0.14s ease;
  }}
  .input:focus {{
    border-color: var(--accent-focus);
    box-shadow: 0 0 0 3px rgba(255, 77, 166, 0.18);
  }}
  .check-row {{
    display: flex;
    align-items: center;
    gap: 10px;
    cursor: pointer;
    font-size: 14px;
    font-weight: 500;
  }}
  .check-row input[type="checkbox"] {{
    width: 17px;
    height: 17px;
    accent-color: var(--accent-focus);
    cursor: pointer;
  }}
  .update-bar {{
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 12px;
  }}
  .status-pill {{
    font-size: 13px;
    color: var(--muted);
  }}
  .status-pill.ok {{ color: #6ee7b7; font-weight: 600; }}
  .status-pill.err {{ color: #fda4af; font-weight: 600; }}
  .badge {{
    display: inline-block;
    align-self: flex-start;
    padding: 4px 10px;
    border-radius: 999px;
    border: 1px solid var(--border);
    font-size: 11px;
    font-weight: 600;
    color: var(--muted);
  }}
  .path-row {{
    display: flex;
    align-items: center;
    gap: 10px;
  }}
  .path-row .input {{
    flex: 1;
    min-width: 0;
  }}
  .list-toolbar {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
  }}
  .dl-list {{
    max-height: 280px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-right: 4px;
  }}
  .dl-row {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 14px;
    border-radius: 12px;
    border: 1px solid var(--border);
    background: var(--input-bg);
  }}
  .dl-info {{
    min-width: 0;
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }}
  .dl-name {{
    font-size: 13px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }}
  .dl-meta {{
    font-size: 12px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }}
  .dl-actions {{
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }}
  .btn-mini {{
    padding: 5px 11px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
    transition: background 0.12s ease, border-color 0.12s ease;
  }}
  .btn-mini:hover {{
    background: var(--card-hover);
    border-color: var(--accent-focus);
  }}
  .confirm-box {{
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 10px;
    padding: 12px 14px;
    border-radius: 12px;
    border: 1px solid var(--accent-focus);
    background: var(--input-bg);
  }}
  .confirm-box.hidden {{ display: none; }}
  footer {{
    text-align: center;
    font-size: 12px;
    color: var(--muted);
    padding-top: 8px;
  }}
  @media (max-width: 680px) {{
    .layout {{ flex-direction: column; }}
    .sidebar {{ width: 100%; flex-direction: row; flex-wrap: wrap; }}
  }}
</style>
</head>
<body>
  <div class="shell">
    <header class="topbar">
      <h1>Settings</h1>
      <button type="button" id="close-tab" class="btn-subtle">Close tab</button>
    </header>

    <div class="layout">
      <aside class="sidebar" aria-label="Settings categories">
        <button type="button" class="nav-btn" data-section="appearance">Appearance</button>
        <button type="button" class="nav-btn" data-section="search">Search</button>
        <button type="button" class="nav-btn" data-section="downloads">Downloads</button>
        <button type="button" class="nav-btn" data-section="history">History</button>
        <button type="button" class="nav-btn" data-section="privacy">Privacy</button>
        <button type="button" class="nav-btn" data-section="performance">Performance</button>
        <button type="button" class="nav-btn" data-section="updates">Updates</button>
        <button type="button" class="nav-btn" data-section="about">About</button>
      </aside>

      <main class="content">
        <section class="section" id="sec-appearance">
          <div class="card">
            <h2>Theme</h2>
            <p class="desc">Choose how Myna styles native chrome and built-in pages. Changes apply immediately.</p>
            <div class="pill-group" id="theme-group">
              <button type="button" class="pill-radio" data-theme="system">System</button>
              <button type="button" class="pill-radio" data-theme="light">Light</button>
              <button type="button" class="pill-radio" data-theme="dark">Dark</button>
            </div>
          </div>
          <div class="card">
            <h2>Typography &amp; Density</h2>
            <span class="badge">Planned</span>
            <p class="desc">Additional appearance options (font size and compact toolbar density) will appear here in a future release.</p>
          </div>
        </section>

        <section class="section" id="sec-search">
          <div class="card">
            <h2>Default Search Engine</h2>
            <p class="desc">Used when typing search queries in the address bar or New Tab page.</p>
            <div class="pill-group" id="engine-group">
              <button type="button" class="pill-radio" data-engine="duckduckgo">DuckDuckGo</button>
              <button type="button" class="pill-radio" data-engine="google">Google</button>
              <button type="button" class="pill-radio" data-engine="bing">Bing</button>
              <button type="button" class="pill-radio" data-engine="custom">Custom</button>
            </div>
            <div class="field" id="custom-url-field">
              <label for="custom-search-url">Custom search URL (use &#123;query&#125; placeholder)</label>
              <input id="custom-search-url" class="input" type="text" placeholder="https://example.com/search?q=&#123;query&#125;" spellcheck="false" />
            </div>
          </div>
          <div class="card">
            <h2>Homepage</h2>
            <div class="field">
              <label for="homepage-url">Homepage URL</label>
              <input id="homepage-url" class="input" type="text" placeholder="https://duckduckgo.com" spellcheck="false" />
            </div>
          </div>
          <div class="card">
            <h2>Address bar suggestions</h2>
            <label class="check-row">
              <input type="checkbox" id="omnibox-search-box" />
              <span>Show search suggestions</span>
            </label>
            <label class="check-row">
              <input type="checkbox" id="omnibox-history-box" />
              <span>Show history suggestions</span>
            </label>
            <label class="check-row">
              <input type="checkbox" id="omnibox-bookmarks-box" />
              <span>Show bookmark suggestions</span>
            </label>
            <label class="check-row">
              <input type="checkbox" id="omnibox-tabs-box" />
              <span>Show tab suggestions</span>
            </label>
            <p class="desc">Search suggestions provider: DuckDuckGo</p>
          </div>
        </section>

        <section class="section" id="sec-downloads">
          <div class="card">
            <h2>Downloads</h2>
            <div class="field">
              <label for="download-dir-input">Location</label>
              <div class="path-row">
                <input id="download-dir-input" class="input" type="text" placeholder="%USERPROFILE%\Downloads" spellcheck="false" />
                <button type="button" id="change-download-dir-btn" class="btn-subtle">Change&#8230;</button>
              </div>
              <p class="desc" id="download-dir-resolved"></p>
            </div>
            <label class="check-row">
              <input type="checkbox" id="ask-where-to-save-box" />
              <span>Ask where to save each file</span>
            </label>
            <label class="check-row">
              <input type="checkbox" id="download-show-bar-box" />
              <span>Show downloads bar</span>
            </label>
            <label class="check-row">
              <input type="checkbox" id="download-auto-hide-box" />
              <span>Auto-hide downloads bar after 5s</span>
            </label>
            <p class="desc">Open downloads on Ctrl+J</p>
          </div>
          <div class="card">
            <h2>Downloads list</h2>
            <div class="list-toolbar">
              <span class="desc" id="downloads-total-text">Total: 0 downloads &middot; 0 B</span>
              <button type="button" id="clear-downloads-list-btn" class="btn-subtle">Clear downloads list</button>
            </div>
            <div class="dl-list" id="downloads-list-box">
              <p class="desc">No downloads yet.</p>
            </div>
          </div>
        </section>

        <section class="section" id="sec-history">
          <div class="card">
            <h2>History</h2>
            <label class="check-row">
              <input type="checkbox" id="history-record-box" />
              <span>Record browsing history</span>
            </label>
            <div class="list-toolbar">
              <span class="desc" id="history-count-text">History entries: --</span>
              <button type="button" id="manage-history-btn" class="btn-subtle">Manage history &#8594;</button>
            </div>
            <div class="field">
              <label for="history-auto-delete">Auto-delete history older than</label>
              <select id="history-auto-delete" class="input">
                <option value="never">Never</option>
                <option value="30d">30 days</option>
                <option value="90d">90 days</option>
                <option value="1y">1 year</option>
              </select>
            </div>
            <div class="update-bar">
              <button type="button" id="clear-history-ask-btn" class="btn-subtle">Clear all history</button>
              <span id="history-clear-status" class="status-pill"></span>
            </div>
            <div class="confirm-box hidden" id="clear-history-confirm-box">
              <span class="desc">Clear all history? This cannot be undone.</span>
              <div class="dl-actions">
                <button type="button" id="clear-history-confirm-btn" class="btn-accent">Clear</button>
                <button type="button" id="clear-history-cancel-btn" class="btn-subtle">Cancel</button>
              </div>
            </div>
          </div>
        </section>

        <section class="section" id="sec-performance">
          <div class="card">
            <h2>Memory</h2>
            <p class="desc" id="mem-sum-current">Current: -- MB</p>
            <p class="desc" id="mem-sum-base">Chromium base: ~430 MB (cannot be reduced)</p>
            <p class="desc" id="mem-sum-active">Active tab (estimated): -- MB</p>
            <p class="desc" id="mem-sum-inactive">Inactive renderers: -- MB</p>
            <p class="desc" id="mem-sum-saver">Memory Saver: --</p>
            <p class="desc" id="mem-sum-limit">Memory Limit: --</p>
            <p class="desc" id="mem-sum-renderer">Renderer process limit: Unlimited</p>
            <p class="desc">Hint: For YouTube/1080p, ~1000 MB is normal for Chromium-based browsers. Chrome/Edge use 1200–1500 MB for the same page.</p>
          </div>
          <div class="card">
            <h2>Memory Saver</h2>
            <p class="desc">Automatically freeze inactive background tabs to free WebView2 memory. Discarded tabs reload when clicked.</p>
            <label class="check-row">
              <input type="checkbox" id="memory-saver-box" />
              <span>Memory Saver</span>
            </label>
            <label class="check-row">
              <input type="checkbox" id="memory-saver-aggressive-box" />
              <span>Aggressive mode (discard inactive tabs even if playing audio)</span>
            </label>
            <div class="field">
              <label for="memory-saver-timeout">Discard inactive tabs after</label>
              <select id="memory-saver-timeout" class="input">
                <option value="5">5 minutes</option>
                <option value="15">15 minutes</option>
                <option value="30">30 minutes</option>
                <option value="60">60 minutes</option>
                <option value="0">Never</option>
              </select>
            </div>
            <div class="field">
              <label for="memory-saver-grace">Also discard after tab is hidden for</label>
              <select id="memory-saver-grace" class="input">
                <option value="0">Disabled</option>
                <option value="30">30 seconds</option>
                <option value="60">60 seconds</option>
                <option value="180">3 minutes</option>
                <option value="300">5 minutes</option>
              </select>
            </div>
            <div class="update-bar">
              <button type="button" id="discard-now-btn" class="btn-accent">Discard inactive tabs now</button>
              <span id="discard-status" class="status-pill"></span>
            </div>
            <p class="desc">Hardware acceleration: Enabled (default)</p>
          </div>
          <div class="card">
            <h2>Memory Limit &amp; Process Cap</h2>
            <p class="desc">When total memory exceeds this limit, inactive tabs are discarded automatically. Active tab is never discarded.</p>
            <label class="check-row">
              <input type="checkbox" id="memory-limit-box" />
              <span>Memory limit</span>
            </label>
            <div class="field">
              <label for="memory-limit-mb">Limit (MB) ({MIN_MEMORY_LIMIT_MB}–{MAX_MEMORY_LIMIT_MB})</label>
              <input id="memory-limit-mb" class="input" type="number" min="{MIN_MEMORY_LIMIT_MB}" max="{MAX_MEMORY_LIMIT_MB}" step="64" />
            </div>
            <label class="check-row">
              <input type="checkbox" id="memory-limit-auto-discard-box" />
              <span>Auto-discard on limit hit</span>
            </label>
            <div class="field">
              <label for="renderer-process-limit">Limit WebView2 renderer processes</label>
              <select id="renderer-process-limit" class="input">
                <option value="0">Unlimited (default)</option>
                <option value="2">2</option>
                <option value="3">3</option>
                <option value="4">4</option>
              </select>
            </div>
            <p class="desc">Lower = less memory, but tabs may share processes (takes effect on restart).</p>
          </div>
          <div class="card">
            <h2>Toolbar Indicator</h2>
            <p class="desc">Control live memory telemetry shown in the browser toolbar.</p>
            <label class="check-row">
              <input type="checkbox" id="show-memory-indicator-box" />
              <span>Show memory usage indicator</span>
            </label>
          </div>
        </section>

        <section class="section" id="sec-privacy">
          <div class="card">
            <h2>Clear Browsing Data</h2>
            <p class="desc">Remove saved history entries, completed downloads metadata, or bookmarks without deleting files on disk.</p>
            <label class="check-row">
              <input type="checkbox" id="clear-history-box" checked />
              <span>Browsing history (history.db)</span>
            </label>
            <label class="check-row">
              <input type="checkbox" id="clear-downloads-box" />
              <span>Download history list</span>
            </label>
            <label class="check-row">
              <input type="checkbox" id="clear-bookmarks-box" />
              <span>Saved bookmarks (bookmarks.json)</span>
            </label>
            <div class="update-bar">
              <button type="button" id="clear-data-btn" class="btn-accent">Clear browsing data</button>
              <span id="clear-data-status" class="status-pill"></span>
            </div>
          </div>
          <div class="card">
            <h2>Privacy &amp; Security</h2>
            <span class="badge">Phase 2 Placeholder</span>
            <p class="desc">Built-in Ad &amp; tracker blocking and DNS over HTTPS (DoH) controls will arrive later.</p>
          </div>
        </section>

        <section class="section" id="sec-updates">
          <div class="card">
            <h2>Myna Updates</h2>
            <p class="desc" id="current-version-text"></p>
            <label class="check-row">
              <input type="checkbox" id="check-updates-box" />
              <span>Check for updates on startup</span>
            </label>
            <div class="update-bar">
              <button type="button" id="check-now-btn" class="btn-accent">Check Now</button>
              <span id="update-status" class="status-pill"></span>
            </div>
            <p class="desc" id="last-checked-text"></p>
          </div>
        </section>

        <section class="section" id="sec-about">
          <div class="card">
            <h2>About Myna</h2>
            <p class="desc">Myna — A lightweight web browser written in Rust.</p>
            <p class="desc" id="about-build-info"></p>
            <p class="desc">Powered by Microsoft WebView2 &amp; native Win32 chrome. Licensed under the MIT License.</p>
          </div>
        </section>
      </main>
    </div>

    <footer>Myna v{version} &middot; Configuration synced to config.json</footer>
  </div>

<script>
  const state = {state_json};

  function post(msg) {{
    if (window.chrome && window.chrome.webview) {{
      window.chrome.webview.postMessage(msg);
    }}
  }}

  function setSection(name) {{
    state.active_section = name;
    document.querySelectorAll('.nav-btn').forEach(btn => {{
      btn.classList.toggle('active', btn.dataset.section === name);
    }});
    document.querySelectorAll('.section').forEach(sec => {{
      sec.classList.toggle('active', sec.id === 'sec-' + name);
    }});
    post('settings:section:' + name);
  }}

  function renderForm() {{
    document.querySelectorAll('[data-theme]').forEach(btn => {{
      btn.classList.toggle('active', btn.dataset.theme === state.theme);
    }});
    document.querySelectorAll('[data-engine]').forEach(btn => {{
      btn.classList.toggle('active', btn.dataset.engine === state.search_engine);
    }});
    const customField = document.getElementById('custom-url-field');
    customField.classList.toggle('hidden', state.search_engine !== 'custom');
    document.getElementById('custom-search-url').value = state.custom_search_url || '';
    document.getElementById('homepage-url').value = state.homepage || '';
    document.getElementById('omnibox-search-box').checked = state.search_suggestions_enabled !== false;
    document.getElementById('omnibox-history-box').checked = state.omnibox_history !== false;
    document.getElementById('omnibox-bookmarks-box').checked = state.omnibox_bookmarks !== false;
    document.getElementById('omnibox-tabs-box').checked = state.omnibox_tabs !== false;
    document.getElementById('download-dir-input').value = state.download_dir || '';
    const dlResolvedEl = document.getElementById('download-dir-resolved');
    dlResolvedEl.textContent = state.download_dir_resolved
      ? ('Resolved path: ' + state.download_dir_resolved)
      : '';
    document.getElementById('ask-where-to-save-box').checked = !!state.download_ask_where_to_save;
    document.getElementById('download-show-bar-box').checked = state.download_show_bar !== false;
    document.getElementById('download-auto-hide-box').checked = state.download_auto_hide_bar !== false;
    document.getElementById('history-record-box').checked = state.history_record !== false;
    const autoDelSel = document.getElementById('history-auto-delete');
    const autoDelVal = String(state.history_auto_delete || 'never');
    autoDelSel.value = ['never', '30d', '90d', '1y'].includes(autoDelVal) ? autoDelVal : 'never';
    document.getElementById('check-updates-box').checked = !!state.check_updates;
    document.getElementById('show-memory-indicator-box').checked = !!state.show_memory_indicator;
    document.getElementById('memory-saver-box').checked = !!state.memory_saver_enabled;
    document.getElementById('memory-saver-aggressive-box').checked = !!state.memory_saver_aggressive;
    const timeoutSel = document.getElementById('memory-saver-timeout');
    const timeoutVal = String(state.memory_saver_timeout_minutes ?? 15);
    timeoutSel.value = ['5','15','30','60','0'].includes(timeoutVal) ? timeoutVal : '15';
    const graceSel = document.getElementById('memory-saver-grace');
    const graceVal = String(state.memory_saver_hidden_grace_secs ?? 0);
    graceSel.value = ['0','30','60','180','300'].includes(graceVal) ? graceVal : '0';
    document.getElementById('memory-limit-box').checked = !!state.memory_limit_enabled;
    const limitInput = document.getElementById('memory-limit-mb');
    limitInput.value = String(state.memory_limit_mb ?? 1024);
    limitInput.disabled = !state.memory_limit_enabled;
    const autoDiscardBox = document.getElementById('memory-limit-auto-discard-box');
    autoDiscardBox.checked = state.memory_limit_auto_discard !== false;
    autoDiscardBox.disabled = !state.memory_limit_enabled;
    const rendSel = document.getElementById('renderer-process-limit');
    const rendVal = String(state.renderer_process_limit ?? 0);
    rendSel.value = ['0','2','3','4'].includes(rendVal) ? rendVal : '0';
    renderMemorySummary(null);
    document.getElementById('current-version-text').textContent = 'Current version: ' + state.version;
    document.getElementById('last-checked-text').textContent = 'Last checked: ' + state.last_checked;
    document.getElementById('about-build-info').textContent = 'Version ' + state.version + ' (' + state.arch + ', Windows)';
  }}

  function renderMemorySummary(live) {{
    if (live) {{
      document.getElementById('mem-sum-current').textContent = 'Current: ~' + live.total_mb + ' MB';
      document.getElementById('mem-sum-base').textContent = 'Chromium base: ~' + live.base_mb + ' MB (cannot be reduced)';
      document.getElementById('mem-sum-active').textContent = 'Active tab: ~' + live.per_tab_mb + ' MB';
      document.getElementById('mem-sum-inactive').textContent = 'Inactive tabs: ~' + live.renderers_mb + ' MB (' + live.sleeping_tabs + ' sleeping)';
    }}
    document.getElementById('mem-sum-saver').textContent = 'Memory Saver: ' + (state.memory_saver_enabled ? 'ON' : 'OFF') + (state.memory_saver_aggressive ? ' (Aggressive)' : '');
    document.getElementById('mem-sum-limit').textContent = 'Memory Limit: ' + (state.memory_limit_enabled ? (state.memory_limit_mb + ' MB (ON)') : (state.memory_limit_mb + ' MB (OFF)'));
    document.getElementById('mem-sum-renderer').textContent = 'Renderer process limit: ' + (state.renderer_process_limit > 0 ? String(state.renderer_process_limit) : 'Unlimited');
  }}

  function applyThemeCss(isDark) {{
    const root = document.documentElement;
    if (isDark) {{
      root.style.colorScheme = 'dark';
      root.style.setProperty('--panel-bg', 'rgba(255, 255, 255, 0.05)');
      root.style.setProperty('--card-bg', 'rgba(255, 255, 255, 0.07)');
      root.style.setProperty('--card-hover', 'rgba(255, 255, 255, 0.13)');
      root.style.setProperty('--border', '#5C3A6E');
      root.style.setProperty('--input-bg', '#2A1B3D');
      root.style.setProperty('--text', '#F5E6FF');
      root.style.setProperty('--muted', '#C9B3E0');
      root.style.setProperty('--accent', 'linear-gradient(135deg, #7B3FFF, #FF4DA6 55%, #FF7F6A)');
      root.style.setProperty('--accent-focus', '#FF4DA6');
      document.body.style.background = 'linear-gradient(135deg, #1B1230 0%, #2A1B3D 52%, #3A1F3A 100%)';
    }} else {{
      root.style.colorScheme = 'light';
      root.style.setProperty('--panel-bg', 'rgba(255, 255, 255, 0.62)');
      root.style.setProperty('--card-bg', 'rgba(255, 255, 255, 0.78)');
      root.style.setProperty('--card-hover', 'rgba(255, 255, 255, 0.96)');
      root.style.setProperty('--border', '#FFB3D1');
      root.style.setProperty('--input-bg', '#FFFFFF');
      root.style.setProperty('--text', '#2A1B3D');
      root.style.setProperty('--muted', '#6B4C7A');
      root.style.setProperty('--accent', 'linear-gradient(135deg, #A56EFF, #FF7EB3 55%, #FFA07A)');
      root.style.setProperty('--accent-focus', '#FF7EB3');
      document.body.style.background = 'linear-gradient(135deg, #F8E8FF 0%, #FFD6E8 52%, #FFE9D6 100%)';
    }}
  }}

  function clampLimitMb(val) {{
    const n = parseInt(val, 10);
    if (Number.isNaN(n)) return 1024;
    return Math.min({MAX_MEMORY_LIMIT_MB}, Math.max({MIN_MEMORY_LIMIT_MB}, n));
  }}

  function saveNow() {{
    const limitMb = clampLimitMb(document.getElementById('memory-limit-mb').value);
    state.memory_limit_mb = limitMb;
    renderMemorySummary(null);
    post('settings:save:' + JSON.stringify({{
      theme: state.theme,
      search_engine: state.search_engine,
      custom_search_url: document.getElementById('custom-search-url').value,
      homepage: document.getElementById('homepage-url').value,
      search_suggestions_enabled: !!document.getElementById('omnibox-search-box').checked,
      omnibox_history: !!document.getElementById('omnibox-history-box').checked,
      omnibox_bookmarks: !!document.getElementById('omnibox-bookmarks-box').checked,
      omnibox_tabs: !!document.getElementById('omnibox-tabs-box').checked,
      check_updates: !!document.getElementById('check-updates-box').checked,
      show_memory_indicator: !!document.getElementById('show-memory-indicator-box').checked,
      memory_saver_enabled: !!document.getElementById('memory-saver-box').checked,
      memory_saver_timeout_minutes: parseInt(document.getElementById('memory-saver-timeout').value, 10) || 0,
      memory_saver_aggressive: !!document.getElementById('memory-saver-aggressive-box').checked,
      memory_saver_hidden_grace_secs: parseInt(document.getElementById('memory-saver-grace').value, 10) || 0,
      memory_limit_enabled: !!document.getElementById('memory-limit-box').checked,
      memory_limit_mb: limitMb,
      memory_limit_auto_discard: !!document.getElementById('memory-limit-auto-discard-box').checked,
      renderer_process_limit: parseInt(document.getElementById('renderer-process-limit').value, 10) || 0,
      download_dir: document.getElementById('download-dir-input').value,
      download_ask_where_to_save: !!document.getElementById('ask-where-to-save-box').checked,
      download_show_bar: !!document.getElementById('download-show-bar-box').checked,
      download_auto_hide_bar: !!document.getElementById('download-auto-hide-box').checked,
      history_record: !!document.getElementById('history-record-box').checked,
      history_auto_delete: document.getElementById('history-auto-delete').value || 'never'
    }}));
  }}

  let inputTimer = null;
  function scheduleInputSave() {{
    clearTimeout(inputTimer);
    inputTimer = setTimeout(saveNow, 250);
  }}

  document.querySelectorAll('.nav-btn').forEach(btn => {{
    btn.addEventListener('click', () => setSection(btn.dataset.section));
  }});

  document.querySelectorAll('[data-theme]').forEach(btn => {{
    btn.addEventListener('click', () => {{
      state.theme = btn.dataset.theme;
      renderForm();
      saveNow();
    }});
  }});

  document.querySelectorAll('[data-engine]').forEach(btn => {{
    btn.addEventListener('click', () => {{
      state.search_engine = btn.dataset.engine;
      renderForm();
      saveNow();
    }});
  }});

  const customInput = document.getElementById('custom-search-url');
  customInput.addEventListener('input', scheduleInputSave);
  customInput.addEventListener('change', saveNow);

  const homepageInput = document.getElementById('homepage-url');
  homepageInput.addEventListener('input', scheduleInputSave);
  homepageInput.addEventListener('change', saveNow);

  ['omnibox-search-box', 'omnibox-history-box', 'omnibox-bookmarks-box', 'omnibox-tabs-box'].forEach(id => {{
    document.getElementById(id).addEventListener('change', saveNow);
  }});

  const downloadDirInput = document.getElementById('download-dir-input');
  downloadDirInput.addEventListener('input', scheduleInputSave);
  downloadDirInput.addEventListener('change', () => {{
    state.download_dir = downloadDirInput.value;
    saveNow();
    post('settings:request_downloads_and_history');
  }});

  document.getElementById('change-download-dir-btn').addEventListener('click', () => {{
    post('settings:change_download_dir');
  }});

  document.getElementById('ask-where-to-save-box').addEventListener('change', () => {{
    state.download_ask_where_to_save = document.getElementById('ask-where-to-save-box').checked;
    saveNow();
  }});

  document.getElementById('download-show-bar-box').addEventListener('change', () => {{
    state.download_show_bar = document.getElementById('download-show-bar-box').checked;
    saveNow();
  }});

  document.getElementById('download-auto-hide-box').addEventListener('change', () => {{
    state.download_auto_hide_bar = document.getElementById('download-auto-hide-box').checked;
    saveNow();
  }});

  document.getElementById('clear-downloads-list-btn').addEventListener('click', () => {{
    post('settings:clear_downloads');
  }});

  document.getElementById('history-record-box').addEventListener('change', () => {{
    state.history_record = document.getElementById('history-record-box').checked;
    saveNow();
  }});

  document.getElementById('history-auto-delete').addEventListener('change', () => {{
    state.history_auto_delete = document.getElementById('history-auto-delete').value;
    saveNow();
  }});

  document.getElementById('manage-history-btn').addEventListener('click', () => {{
    post('settings:open_history_tab');
  }});

  const clearHistConfirmBox = document.getElementById('clear-history-confirm-box');
  const clearHistStatusEl = document.getElementById('history-clear-status');
  document.getElementById('clear-history-ask-btn').addEventListener('click', () => {{
    clearHistStatusEl.textContent = '';
    clearHistConfirmBox.classList.remove('hidden');
  }});
  document.getElementById('clear-history-cancel-btn').addEventListener('click', () => {{
    clearHistConfirmBox.classList.add('hidden');
  }});
  document.getElementById('clear-history-confirm-btn').addEventListener('click', () => {{
    clearHistConfirmBox.classList.add('hidden');
    post('settings:clear_history_confirm');
  }});

  function renderDownloadsList(data) {{
    const totalEl = document.getElementById('downloads-total-text');
    const listEl = document.getElementById('downloads-list-box');
    const items = Array.isArray(data && data.items) ? data.items : [];
    const totalCount = (data && typeof data.total_count === 'number') ? data.total_count : items.length;
    const totalBytesText = (data && data.total_bytes_text) ? data.total_bytes_text : '0 B';
    totalEl.textContent = 'Total: ' + totalCount + (totalCount === 1 ? ' download · ' : ' downloads · ') + totalBytesText;
    listEl.innerHTML = '';
    if (items.length === 0) {{
      const empty = document.createElement('p');
      empty.className = 'desc';
      empty.textContent = 'No downloads yet.';
      listEl.appendChild(empty);
      return;
    }}
    items.forEach(item => {{
      const row = document.createElement('div');
      row.className = 'dl-row';

      const info = document.createElement('div');
      info.className = 'dl-info';
      const name = document.createElement('div');
      name.className = 'dl-name';
      name.textContent = item.file_name || 'download';
      name.title = item.target_path || '';
      const meta = document.createElement('div');
      meta.className = 'dl-meta';
      meta.textContent = (item.size_text || '0 B') + ' · ' + (item.status_text || '') + ' · ' + (item.time_text || '—');
      info.appendChild(name);
      info.appendChild(meta);

      const actions = document.createElement('div');
      actions.className = 'dl-actions';
      const showBtn = document.createElement('button');
      showBtn.type = 'button';
      showBtn.className = 'btn-mini';
      showBtn.textContent = 'Show in folder';
      showBtn.addEventListener('click', () => post('settings:reveal_download:' + item.id));
      const delBtn = document.createElement('button');
      delBtn.type = 'button';
      delBtn.className = 'btn-mini';
      delBtn.textContent = '×';
      delBtn.title = 'Remove from downloads list';
      delBtn.addEventListener('click', () => post('settings:remove_download:' + item.id));
      actions.appendChild(showBtn);
      actions.appendChild(delBtn);

      row.appendChild(info);
      row.appendChild(actions);
      listEl.appendChild(row);
    }});
  }}

  document.getElementById('check-updates-box').addEventListener('change', () => {{
    state.check_updates = document.getElementById('check-updates-box').checked;
    saveNow();
  }});

  document.getElementById('show-memory-indicator-box').addEventListener('change', () => {{
    state.show_memory_indicator = document.getElementById('show-memory-indicator-box').checked;
    saveNow();
  }});

  document.getElementById('memory-saver-box').addEventListener('change', () => {{
    state.memory_saver_enabled = document.getElementById('memory-saver-box').checked;
    saveNow();
  }});

  document.getElementById('memory-saver-aggressive-box').addEventListener('change', () => {{
    state.memory_saver_aggressive = document.getElementById('memory-saver-aggressive-box').checked;
    saveNow();
  }});

  document.getElementById('memory-saver-timeout').addEventListener('change', () => {{
    state.memory_saver_timeout_minutes = parseInt(document.getElementById('memory-saver-timeout').value, 10) || 0;
    saveNow();
  }});

  document.getElementById('memory-saver-grace').addEventListener('change', () => {{
    state.memory_saver_hidden_grace_secs = parseInt(document.getElementById('memory-saver-grace').value, 10) || 0;
    saveNow();
  }});

  document.getElementById('memory-limit-box').addEventListener('change', () => {{
    state.memory_limit_enabled = document.getElementById('memory-limit-box').checked;
    renderForm();
    saveNow();
  }});

  const limitInputEl = document.getElementById('memory-limit-mb');
  limitInputEl.addEventListener('input', scheduleInputSave);
  limitInputEl.addEventListener('change', () => {{
    const clamped = clampLimitMb(limitInputEl.value);
    limitInputEl.value = String(clamped);
    state.memory_limit_mb = clamped;
    saveNow();
  }});

  document.getElementById('memory-limit-auto-discard-box').addEventListener('change', () => {{
    state.memory_limit_auto_discard = document.getElementById('memory-limit-auto-discard-box').checked;
    saveNow();
  }});

  document.getElementById('renderer-process-limit').addEventListener('change', () => {{
    state.renderer_process_limit = parseInt(document.getElementById('renderer-process-limit').value, 10) || 0;
    saveNow();
  }});

  const discardBtn = document.getElementById('discard-now-btn');
  const discardStatusEl = document.getElementById('discard-status');
  discardBtn.addEventListener('click', () => {{
    post('settings:discard_now');
  }});

  document.getElementById('close-tab').addEventListener('click', () => {{
    post('settings:close');
  }});

  const checkBtn = document.getElementById('check-now-btn');
  const statusEl = document.getElementById('update-status');
  const lastCheckedEl = document.getElementById('last-checked-text');
  checkBtn.addEventListener('click', () => {{
    checkBtn.disabled = true;
    statusEl.className = 'status-pill';
    statusEl.textContent = 'Checking for updates...';
    post('settings:check_update');
  }});

  const clearDataBtn = document.getElementById('clear-data-btn');
  const clearDataStatus = document.getElementById('clear-data-status');
  clearDataBtn.addEventListener('click', () => {{
    post('settings:clear_data:' + JSON.stringify({{
      history: !!document.getElementById('clear-history-box').checked,
      downloads: !!document.getElementById('clear-downloads-box').checked,
      bookmarks: !!document.getElementById('clear-bookmarks-box').checked
    }}));
  }});

  if (window.chrome && window.chrome.webview) {{
    window.chrome.webview.addEventListener('message', event => {{
      const msg = typeof event.data === 'string' ? event.data : '';
      if (msg === 'theme_changed:dark') {{
        applyThemeCss(true);
        return;
      }}
      if (msg === 'theme_changed:light') {{
        applyThemeCss(false);
        return;
      }}
      if (msg.startsWith('memory_stats:')) {{
        try {{
          renderMemorySummary(JSON.parse(msg.slice('memory_stats:'.length)));
        }} catch (_e) {{}}
        return;
      }}
      if (msg.startsWith('discard_status:')) {{
        const info = msg.slice('discard_status:'.length);
        discardStatusEl.className = 'status-pill ok';
        discardStatusEl.textContent = info;
        return;
      }}
      if (msg.startsWith('clear_data_status:')) {{
        clearDataStatus.className = 'status-pill ok';
        clearDataStatus.textContent = msg.slice('clear_data_status:'.length);
        return;
      }}
      if (msg.startsWith('download_dir_picked:')) {{
        try {{
          const info = JSON.parse(msg.slice('download_dir_picked:'.length));
          if (info && typeof info.dir === 'string') {{
            state.download_dir = info.dir;
            state.download_dir_resolved = info.resolved || info.dir;
            document.getElementById('download-dir-input').value = info.dir;
            document.getElementById('download-dir-resolved').textContent = 'Resolved path: ' + state.download_dir_resolved;
          }}
        }} catch (_e) {{}}
        return;
      }}
      if (msg.startsWith('downloads_list:')) {{
        try {{
          renderDownloadsList(JSON.parse(msg.slice('downloads_list:'.length)));
        }} catch (_e) {{}}
        return;
      }}
      if (msg.startsWith('history_stats:')) {{
        try {{
          const stats = JSON.parse(msg.slice('history_stats:'.length));
          if (stats && typeof stats.count === 'number') {{
            document.getElementById('history-count-text').textContent = 'History entries: ' + stats.count;
          }}
          if (stats && stats.cleared) {{
            clearHistStatusEl.className = 'status-pill ok';
            clearHistStatusEl.textContent = 'History cleared';
          }}
        }} catch (_e) {{}}
        return;
      }}
      if (!msg.startsWith('update_status:')) return;
      checkBtn.disabled = false;
      const now = new Date().toLocaleTimeString();
      state.last_checked = now;
      lastCheckedEl.textContent = 'Last checked: ' + now;
      if (msg === 'update_status:up_to_date') {{
        statusEl.className = 'status-pill ok';
        statusEl.textContent = "You're up to date";
      }} else if (msg === 'update_status:offline') {{
        statusEl.className = 'status-pill err';
        statusEl.textContent = 'Could not check for updates (offline)';
      }} else if (msg.startsWith('update_status:available:')) {{
        const ver = msg.slice('update_status:available:'.length);
        statusEl.className = 'status-pill ok';
        statusEl.textContent = 'Update available: v' + ver;
      }}
    }});
  }}

  renderForm();
  setSection(state.active_section || 'appearance');
  post('settings:request_memory_stats');
  post('settings:request_downloads_and_history');
</script>
</body>
</html>
"##,
        color_scheme = if is_dark { "dark" } else { "light" },
        panel_bg = panel_bg,
        card_bg = card_bg,
        card_hover = card_hover,
        border = border,
        input_bg = input_bg,
        text = text,
        muted = muted,
        accent_start = accent_start,
        accent_mid = accent_mid,
        accent_end = accent_end,
        bg_css = bg_css,
        version = version,
        state_json = state_json,
    )
}

fn split_search_engine(raw: &str) -> (&'static str, &str) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "duckduckgo" | "ddg" => ("duckduckgo", ""),
        "google" => ("google", ""),
        "bing" => ("bing", ""),
        _ => ("custom", raw.trim()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_settings_html_with_expected_sections_and_state() {
        let cfg = Config::default();
        let html = render_settings_page(&cfg, EffectiveTheme::Dark, "search", None);
        assert!(html.contains("Appearance"));
        assert!(html.contains("Search"));
        assert!(html.contains("Downloads"));
        assert!(html.contains("History"));
        assert!(html.contains("Performance"));
        assert!(html.contains("Memory Saver"));
        assert!(html.contains("Aggressive mode"));
        assert!(html.contains("Memory Limit"));
        assert!(html.contains("Limit WebView2 renderer processes"));
        assert!(html.contains("Auto-discard on limit hit"));
        assert!(html.contains("Privacy"));
        assert!(html.contains("Updates"));
        assert!(html.contains("About"));
        assert!(html.contains("Ask where to save each file"));
        assert!(html.contains("Address bar suggestions"));
        assert!(html.contains("Search suggestions provider: DuckDuckGo"));
        assert!(html.contains("Record browsing history"));
        assert!(html.contains("Auto-delete history older than"));
        assert!(html.contains("Clear all history"));
        assert!(html.contains("Check Now"));
        assert!(html.contains("settings:check_update"));
        assert!(html.contains("settings:discard_now"));
        assert!(html.contains(r#""active_section":"search""#));
    }

    #[test]
    fn applies_settings_json_and_detects_theme_change() {
        let mut cfg = Config::default();
        let changed = apply_settings_json(
            &mut cfg,
            r#"{"theme":"dark","search_engine":"custom","custom_search_url":"https://kagi.com/search?q={query}","homepage":"myna://newtab","check_updates":false,"show_memory_indicator":false,"memory_saver_enabled":false,"memory_saver_timeout_minutes":15,"memory_saver_aggressive":true,"memory_saver_hidden_grace_secs":60,"memory_limit_enabled":true,"memory_limit_mb":128,"memory_limit_auto_discard":false,"renderer_process_limit":2,"download_dir":"D:\\CustomDownloads","download_ask_where_to_save":true,"download_show_bar":false,"download_auto_hide_bar":false,"history_record":false,"history_auto_delete":"30d"}"#,
        )
        .expect("payload should parse");
        assert!(changed);
        assert_eq!(cfg.theme, Theme::Dark);
        assert_eq!(cfg.search_engine, "https://kagi.com/search?q={query}");
        assert_eq!(cfg.homepage, "myna://newtab");
        assert!(!cfg.check_updates);
        assert!(!cfg.show_memory_indicator);
        assert!(!cfg.memory_saver.enabled);
        assert_eq!(cfg.memory_saver.timeout_minutes, 15);
        assert!(cfg.memory_saver.aggressive);
        assert_eq!(cfg.memory_saver.hidden_grace_secs, 60);
        assert!(cfg.memory_limit.enabled);
        assert_eq!(cfg.memory_limit.limit_mb, 256);
        assert!(!cfg.memory_limit.auto_discard);
        assert_eq!(cfg.memory_limit.renderer_process_limit, 2);
        assert_eq!(cfg.download.dir, r"D:\CustomDownloads");
        assert!(cfg.download.ask_where_to_save);
        assert!(!cfg.download.show_bar);
        assert!(!cfg.download.auto_hide_bar);
        assert!(!cfg.history.record);
        assert_eq!(cfg.history.auto_delete, "30d");
    }
}
