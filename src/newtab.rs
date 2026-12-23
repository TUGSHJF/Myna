use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::config::QuickLink;
use crate::ui::theme::EffectiveTheme;

static CACHED_LOGO_DATA_URI: OnceLock<Option<String>> = OnceLock::new();

/// Loads `logo.png` from next to `myna.exe` once and encodes it as a PNG data URI.
pub fn cached_logo_data_uri() -> Option<&'static str> {
    CACHED_LOGO_DATA_URI
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            let dir = exe.parent()?;
            load_logo_data_uri_from(&dir.join("logo.png"))
        })
        .as_deref()
}

fn load_logo_data_uri_from(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(format!("data:image/png;base64,{}", encode_base64(&bytes)))
}

#[allow(dead_code)]
pub fn logo_path_next_to_exe() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("logo.png")))
}

/// Renders the built-in Candy New Tab Page (`myna://newtab`).
pub fn render_newtab_page(
    links: &[QuickLink],
    effective: EffectiveTheme,
    is_private: bool,
) -> String {
    let logo_uri = cached_logo_data_uri();
    render_newtab_html(links, effective, is_private, logo_uri)
}

fn render_newtab_html(
    links: &[QuickLink],
    effective: EffectiveTheme,
    is_private: bool,
    logo_data_uri: Option<&str>,
) -> String {
    let is_dark = effective.is_dark();
    let (
        bg_css,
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
            "rgba(255, 255, 255, 0.06)",
            "rgba(255, 255, 255, 0.12)",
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
            "rgba(255, 255, 255, 0.72)",
            "rgba(255, 255, 255, 0.94)",
            "#FFB3D1",
            "#FFFFFF",
            "#2A1B3D",
            "#6B4C7A",
            "#A56EFF",
            "#FF7EB3",
            "#FFA07A",
        )
    };

    let logo_html = match logo_data_uri {
        Some(uri) => format!(
            r#"<img class="brand-logo" src="{}" alt="Myna" />"#,
            escape_html(uri)
        ),
        None => r#"<h1 class="brand-text">Myna</h1>"#.to_string(),
    };

    let private_pill = if is_private {
        r#"<div class="private-pill">InPrivate Session</div>"#
    } else {
        ""
    };

    let mut tiles_html = String::new();
    for link in links.iter().take(8) {
        let initial = tile_initial(&link.title, &link.url);
        tiles_html.push_str(&format!(
            r#"<button type="button" class="tile" data-url="{url}" title="{title}">
  <span class="tile-badge">{initial}</span>
  <span class="tile-label">{title}</span>
</button>"#,
            url = escape_html(&link.url),
            title = escape_html(&link.title),
            initial = escape_html(&initial),
        ));
    }

    let version = env!("CARGO_PKG_VERSION");

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>New Tab</title>
<style>
  :root {{
    color-scheme: {scheme};
  }}
  * {{
    box-sizing: border-box;
  }}
  html, body {{
    margin: 0;
    padding: 0;
    min-height: 100vh;
    font-family: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
    background: {bg_css};
    color: {text};
  }}
  body {{
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 32px 20px 64px;
  }}
  main {{
    width: 100%;
    max-width: 720px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 24px;
  }}
  .brand {{
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
  }}
  .brand-logo {{
    max-height: 80px;
    width: auto;
    display: block;
    object-fit: contain;
    filter: drop-shadow(0 8px 18px rgba(0, 0, 0, 0.14));
  }}
  .brand-text {{
    margin: 0;
    font-size: 64px;
    font-weight: 800;
    letter-spacing: -0.03em;
    line-height: 1.05;
    background: linear-gradient(90deg, {accent_start}, {accent_mid}, {accent_end});
    -webkit-background-clip: text;
    background-clip: text;
    color: transparent;
    user-select: none;
  }}
  .private-pill {{
    padding: 4px 12px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    color: #FFFFFF;
    background: linear-gradient(90deg, {accent_start}, {accent_mid}, {accent_end});
  }}
  .search-form {{
    width: 100%;
    max-width: 580px;
  }}
  .search-input {{
    width: 100%;
    height: 48px;
    padding: 0 22px;
    border-radius: 24px;
    border: 1.5px solid {border};
    background: {input_bg};
    color: {text};
    font-size: 15px;
    font-family: inherit;
    outline: none;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.08);
    transition: border-color 140ms ease, box-shadow 140ms ease;
  }}
  .search-input::placeholder {{
    color: {muted};
  }}
  .search-input:focus {{
    border-color: {accent_mid};
    box-shadow: 0 0 0 4px rgba(255, 77, 166, 0.20), 0 10px 28px rgba(0, 0, 0, 0.12);
  }}
  .tiles {{
    width: 100%;
    max-width: 640px;
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 14px;
    margin-top: 4px;
  }}
  .tile {{
    width: 96px;
    height: 96px;
    padding: 10px 8px;
    border-radius: 18px;
    border: 1px solid {border};
    background: {card_bg};
    color: {text};
    font-family: inherit;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    backdrop-filter: blur(8px);
    transition: transform 120ms ease, background 120ms ease, border-color 120ms ease;
  }}
  .tile:hover {{
    transform: translateY(-2px);
    background: {card_hover};
    border-color: {accent_mid};
  }}
  .tile-badge {{
    width: 40px;
    height: 40px;
    border-radius: 12px;
    background: linear-gradient(135deg, {accent_start}, {accent_mid}, {accent_end});
    color: #FFFFFF;
    font-size: 18px;
    font-weight: 700;
    display: flex;
    align-items: center;
    justify-content: center;
  }}
  .tile-label {{
    width: 100%;
    font-size: 12px;
    font-weight: 600;
    color: {text};
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    text-align: center;
  }}
  footer {{
    position: fixed;
    bottom: 14px;
    left: 0;
    right: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 12px;
    font-size: 12px;
    color: {muted};
  }}
  .set-home {{
    border: 1px solid {border};
    background: transparent;
    color: {muted};
    border-radius: 999px;
    padding: 3px 10px;
    font-size: 11px;
    font-family: inherit;
    cursor: pointer;
  }}
  .set-home:hover {{
    color: {text};
    border-color: {accent_mid};
  }}
</style>
</head>
<body>
  <main>
    <div class="brand">
      {logo_html}
      {private_pill}
    </div>
    <form class="search-form" id="searchForm">
      <input class="search-input" id="searchInput" type="text" placeholder="Search or type URL..." autocomplete="off" autofocus />
    </form>
    <section class="tiles" id="tiles">
      {tiles_html}
    </section>
  </main>
  <footer>
    <span>Myna {version} · A lightweight web browser written in Rust</span>
    <button type="button" class="set-home" id="setHomeBtn">Set homepage</button>
  </footer>
<script>
  const form = document.getElementById("searchForm");
  const input = document.getElementById("searchInput");
  form.addEventListener("submit", (e) => {{
    e.preventDefault();
    const q = input.value.trim();
    if (q && window.chrome && window.chrome.webview) {{
      window.chrome.webview.postMessage("search:" + q);
    }}
  }});
  document.getElementById("tiles").addEventListener("click", (e) => {{
    const btn = e.target.closest(".tile");
    if (!btn) return;
    const url = btn.getAttribute("data-url");
    if (url && window.chrome && window.chrome.webview) {{
      window.chrome.webview.postMessage("navigate:" + url);
    }}
  }});
  document.getElementById("setHomeBtn").addEventListener("click", () => {{
    if (window.chrome && window.chrome.webview) {{
      window.chrome.webview.postMessage("set_homepage");
    }}
  }});
</script>
</body>
</html>
"#,
        scheme = if is_dark { "dark" } else { "light" },
    )
}

fn tile_initial(title: &str, url: &str) -> String {
    if let Some(ch) = title.trim().chars().find(|c| c.is_alphanumeric()) {
        return ch.to_uppercase().to_string();
    }
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .trim_start_matches("www.");
    host.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_newtab_links;

    #[test]
    fn encodes_base64_and_renders_text_fallback_or_logo_uri() {
        assert_eq!(encode_base64(b"Hi!"), "SGkh");
        assert_eq!(encode_base64(b"Man"), "TWFu");

        let links = default_newtab_links();
        let html_text = render_newtab_html(&links, EffectiveTheme::Dark, false, None);
        assert!(html_text.contains(r#"<h1 class="brand-text">Myna</h1>"#));
        assert!(html_text.contains("DuckDuckGo"));
        assert!(html_text.contains("postMessage(\"search:\" + q)"));

        let html_img = render_newtab_html(
            &links,
            EffectiveTheme::Light,
            true,
            Some("data:image/png;base64,SGkh"),
        );
        assert!(html_img.contains(r#"src="data:image/png;base64,SGkh""#));
        assert!(html_img.contains("InPrivate Session"));
    }

    #[test]
    fn loads_logo_png_when_present_and_returns_none_when_missing() {
        let base = std::env::temp_dir().join(format!("myna_logo_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).expect("mkdir");
        let logo = base.join("logo.png");
        assert!(load_logo_data_uri_from(&logo).is_none());

        fs::write(&logo, b"PNG!").expect("write");
        assert_eq!(
            load_logo_data_uri_from(&logo).as_deref(),
            Some("data:image/png;base64,UE5HIQ==")
        );
        let _ = fs::remove_dir_all(&base);
    }
}
