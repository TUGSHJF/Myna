use crate::ui::theme::EffectiveTheme;

/// Renders the Candy-styled `myna://history` HTML page with live search, date grouping,
/// virtualized windowed rendering, single/ctrl-click open, delete, and confirmation clear.
pub fn render_history_page(effective: EffectiveTheme, initial_query: &str) -> String {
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
    let initial_q_json = serde_json::to_string(initial_query)
        .unwrap_or_else(|_| "\"\"".to_string())
        .replace('<', "\\u003c");

    format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>History</title>
<style>
  :root {{
    color-scheme: {color_scheme};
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
    max-width: 900px;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 16px;
    flex: 1;
  }}
  .topbar {{
    display: flex;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    padding: 14px 18px;
    border-radius: 18px;
    background: var(--card-bg);
    border: 1px solid var(--border);
    backdrop-filter: blur(18px);
  }}
  .topbar h1 {{
    font-size: 20px;
    font-weight: 700;
    background: var(--accent);
    -webkit-background-clip: text;
    -webkit-text-fill-color: transparent;
    margin-right: 6px;
  }}
  .search-input {{
    flex: 1;
    min-width: 180px;
    height: 36px;
    padding: 0 14px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--input-bg);
    color: var(--text);
    font: inherit;
    font-size: 13px;
    outline: none;
  }}
  .search-input:focus {{
    border-color: var(--accent-focus);
    box-shadow: 0 0 0 3px rgba(255, 77, 166, 0.18);
  }}
  .btn-subtle {{
    padding: 8px 15px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    cursor: pointer;
  }}
  .btn-subtle:hover {{ background: var(--card-hover); border-color: var(--accent-focus); }}
  .btn-danger {{
    padding: 8px 16px;
    border-radius: 999px;
    border: none;
    background: linear-gradient(135deg, #ff6b4a, #ff4da6);
    color: #fff;
    font: inherit;
    font-size: 13px;
    font-weight: 700;
    cursor: pointer;
  }}
  .list-card {{
    flex: 1;
    border-radius: 18px;
    background: var(--card-bg);
    border: 1px solid var(--border);
    backdrop-filter: blur(18px);
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }}
  .viewport {{
    position: relative;
    height: calc(100vh - 180px);
    min-height: 320px;
    overflow-y: auto;
  }}
  .spacer {{
    position: relative;
    width: 100%;
  }}
  .row-layer {{
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
  }}
  .group-hdr {{
    height: 34px;
    padding: 8px 18px 4px;
    font-size: 12px;
    font-weight: 700;
    color: var(--muted);
    letter-spacing: 0.03em;
    text-transform: uppercase;
  }}
  .hist-row {{
    height: 52px;
    padding: 8px 18px;
    display: flex;
    align-items: center;
    gap: 12px;
    cursor: pointer;
    border-radius: 12px;
    margin: 0 8px;
  }}
  .hist-row:hover {{ background: var(--card-hover); }}
  .hist-main {{
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }}
  .hist-title {{
    font-size: 13.5px;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }}
  .hist-url {{
    font-size: 12px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }}
  .hist-time {{
    font-size: 12px;
    color: var(--muted);
    flex-shrink: 0;
  }}
  .del-btn {{
    width: 24px;
    height: 24px;
    border-radius: 999px;
    border: none;
    background: transparent;
    color: var(--muted);
    font-size: 15px;
    cursor: pointer;
    flex-shrink: 0;
  }}
  .del-btn:hover {{
    background: rgba(255, 77, 166, 0.25);
    color: #ff4da6;
  }}
  .empty {{
    padding: 48px 20px;
    text-align: center;
    color: var(--muted);
    font-size: 14px;
  }}
  .confirm-backdrop {{
    position: fixed;
    inset: 0;
    background: rgba(10, 6, 18, 0.55);
    display: none;
    align-items: center;
    justify-content: center;
    z-index: 40;
  }}
  .confirm-backdrop.open {{ display: flex; }}
  .confirm-box {{
    width: 340px;
    padding: 22px;
    border-radius: 18px;
    background: var(--input-bg);
    border: 1px solid var(--border);
    box-shadow: 0 18px 42px rgba(0,0,0,0.35);
    display: flex;
    flex-direction: column;
    gap: 14px;
  }}
  .confirm-box h3 {{ font-size: 16px; }}
  .confirm-box p {{ font-size: 13px; color: var(--muted); }}
  .confirm-actions {{ display: flex; justify-content: flex-end; gap: 10px; }}
  .ctx-menu {{
    position: fixed;
    display: none;
    padding: 6px;
    border-radius: 10px;
    background: var(--input-bg);
    border: 1px solid var(--border);
    box-shadow: 0 10px 26px rgba(0,0,0,0.35);
    z-index: 50;
  }}
  .ctx-menu.open {{ display: block; }}
  .ctx-menu button {{
    border: none;
    background: transparent;
    color: var(--text);
    padding: 7px 12px;
    border-radius: 7px;
    cursor: pointer;
    font: inherit;
    font-size: 13px;
  }}
  .ctx-menu button:hover {{ background: var(--card-hover); }}
</style>
</head>
<body>
  <div class="shell">
    <header class="topbar">
      <h1>History</h1>
      <input id="history-search" class="search-input" type="search" placeholder="Search history by title or URL..." />
      <span id="history-count" class="hist-time"></span>
      <button type="button" id="clear-history-btn" class="btn-danger">Clear history</button>
    </header>

    <div class="list-card">
      <div id="viewport" class="viewport">
        <div id="spacer" class="spacer">
          <div id="row-layer" class="row-layer"></div>
        </div>
        <div id="empty-state" class="empty" style="display:none;">No browsing history yet.</div>
      </div>
    </div>
  </div>

  <div id="confirm-modal" class="confirm-backdrop" role="dialog" aria-modal="true">
    <div class="confirm-box">
      <h3>Clear all history?</h3>
      <p>This removes all saved browsing history from history.db. Bookmarks and downloaded files are kept.</p>
      <div class="confirm-actions">
        <button type="button" id="confirm-cancel" class="btn-subtle">Cancel</button>
        <button type="button" id="confirm-clear" class="btn-danger">Clear</button>
      </div>
    </div>
  </div>

  <div id="ctx-menu" class="ctx-menu">
    <button type="button" id="ctx-remove">Remove from history</button>
  </div>

<script>
  const ROW_HEIGHT = 54;
  let allItems = [];
  let flatRows = [];
  let totalCount = 0;
  let currentQuery = {initial_q_json};
  let ctxTargetId = null;

  function post(msg) {{
    if (window.chrome && window.chrome.webview) {{
      window.chrome.webview.postMessage(msg);
    }}
  }}

  function bucketLabel(ts) {{
    const now = new Date();
    const startToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
    const d = new Date(ts * 1000);
    const startVisit = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
    const diffDays = Math.round((startToday - startVisit) / 86400000);
    if (diffDays <= 0) return 'Today';
    if (diffDays === 1) return 'Yesterday';
    if (diffDays <= 7) return 'This week';
    return 'Older';
  }}

  function formatTime(ts) {{
    const d = new Date(ts * 1000);
    return d.toLocaleTimeString([], {{ hour: '2-digit', minute: '2-digit' }});
  }}

  function rebuildFlatRows() {{
    flatRows = [];
    let lastBucket = '';
    for (const item of allItems) {{
      const b = bucketLabel(item.visited_at);
      if (b !== lastBucket) {{
        lastBucket = b;
        flatRows.push({{ kind: 'group', label: b }});
      }}
      flatRows.push({{ kind: 'item', item }});
    }}
    document.getElementById('history-count').textContent = totalCount + (totalCount === 1 ? ' item' : ' items');
    const emptyEl = document.getElementById('empty-state');
    const spacer = document.getElementById('spacer');
    if (flatRows.length === 0) {{
      emptyEl.style.display = 'block';
      spacer.style.height = '0px';
      document.getElementById('row-layer').innerHTML = '';
    }} else {{
      emptyEl.style.display = 'none';
      spacer.style.height = (flatRows.length * ROW_HEIGHT) + 'px';
      renderVisibleWindow();
    }}
  }}

  function renderVisibleWindow() {{
    if (flatRows.length === 0) return;
    const vp = document.getElementById('viewport');
    const layer = document.getElementById('row-layer');
    const scrollTop = vp.scrollTop || 0;
    const viewH = vp.clientHeight || 500;
    const startIdx = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - 4);
    const endIdx = Math.min(flatRows.length, Math.ceil((scrollTop + viewH) / ROW_HEIGHT) + 6);
    layer.style.transform = 'translateY(' + (startIdx * ROW_HEIGHT) + 'px)';
    layer.innerHTML = '';

    for (let i = startIdx; i < endIdx; i++) {{
      const row = flatRows[i];
      if (row.kind === 'group') {{
        const div = document.createElement('div');
        div.className = 'group-hdr';
        div.style.height = ROW_HEIGHT + 'px';
        div.textContent = row.label;
        layer.appendChild(div);
      }} else {{
        const it = row.item;
        const el = document.createElement('div');
        el.className = 'hist-row';
        el.style.height = (ROW_HEIGHT - 2) + 'px';
        el.innerHTML = '<div class="hist-main"><div class="hist-title"></div><div class="hist-url"></div></div><span class="hist-time"></span><button class="del-btn" title="Remove">&times;</button>';
        el.querySelector('.hist-title').textContent = it.title || it.url;
        el.querySelector('.hist-url').textContent = it.url;
        el.querySelector('.hist-time').textContent = formatTime(it.visited_at);
        el.addEventListener('click', ev => {{
          if (ev.target.closest('.del-btn')) return;
          if (ev.ctrlKey || ev.metaKey) {{
            post('history:open_new_tab:' + it.url);
          }} else {{
            post('navigate:' + it.url);
          }}
        }});
        el.addEventListener('contextmenu', ev => {{
          ev.preventDefault();
          ctxTargetId = it.id;
          const m = document.getElementById('ctx-menu');
          m.style.left = Math.min(window.innerWidth - 190, ev.clientX) + 'px';
          m.style.top = Math.min(window.innerHeight - 50, ev.clientY) + 'px';
          m.classList.add('open');
        }});
        el.querySelector('.del-btn').addEventListener('click', ev => {{
          ev.stopPropagation();
          post('history:delete:' + it.id);
        }});
        layer.appendChild(el);
      }}
    }}
  }}

  function requestQuery(offset) {{
    post('history:query:' + offset + ':300:' + currentQuery);
  }}

  const searchInput = document.getElementById('history-search');
  searchInput.value = currentQuery || '';
  let qTimer = null;
  searchInput.addEventListener('input', () => {{
    clearTimeout(qTimer);
    qTimer = setTimeout(() => {{
      currentQuery = searchInput.value || '';
      allItems = [];
      requestQuery(0);
    }}, 140);
  }});

  document.getElementById('viewport').addEventListener('scroll', () => {{
    renderVisibleWindow();
    const vp = document.getElementById('viewport');
    if (allItems.length < totalCount && vp.scrollTop + vp.clientHeight > vp.scrollHeight - 250) {{
      requestQuery(allItems.length);
    }}
  }});

  const modal = document.getElementById('confirm-modal');
  document.getElementById('clear-history-btn').addEventListener('click', () => modal.classList.add('open'));
  document.getElementById('confirm-cancel').addEventListener('click', () => modal.classList.remove('open'));
  document.getElementById('confirm-clear').addEventListener('click', () => {{
    modal.classList.remove('open');
    post('history:clear_all');
  }});

  document.getElementById('ctx-remove').addEventListener('click', () => {{
    document.getElementById('ctx-menu').classList.remove('open');
    if (ctxTargetId !== null) {{
      post('history:delete:' + ctxTargetId);
      ctxTargetId = null;
    }}
  }});
  document.addEventListener('click', () => document.getElementById('ctx-menu').classList.remove('open'));

  function applyThemeCss(isDark) {{
    const root = document.documentElement;
    if (isDark) {{
      root.style.colorScheme = 'dark';
      root.style.setProperty('--card-bg', 'rgba(255, 255, 255, 0.07)');
      root.style.setProperty('--card-hover', 'rgba(255, 255, 255, 0.13)');
      root.style.setProperty('--border', '#5C3A6E');
      root.style.setProperty('--input-bg', '#2A1B3D');
      root.style.setProperty('--text', '#F5E6FF');
      root.style.setProperty('--muted', '#C9B3E0');
      document.body.style.background = 'linear-gradient(135deg, #1B1230 0%, #2A1B3D 52%, #3A1F3A 100%)';
    }} else {{
      root.style.colorScheme = 'light';
      root.style.setProperty('--card-bg', 'rgba(255, 255, 255, 0.78)');
      root.style.setProperty('--card-hover', 'rgba(255, 255, 255, 0.96)');
      root.style.setProperty('--border', '#FFB3D1');
      root.style.setProperty('--input-bg', '#FFFFFF');
      root.style.setProperty('--text', '#2A1B3D');
      root.style.setProperty('--muted', '#6B4C7A');
      document.body.style.background = 'linear-gradient(135deg, #F8E8FF 0%, #FFD6E8 52%, #FFE9D6 100%)';
    }}
  }}

  if (window.chrome && window.chrome.webview) {{
    window.chrome.webview.addEventListener('message', event => {{
      const msg = typeof event.data === 'string' ? event.data : '';
      if (msg === 'theme_changed:dark') {{ applyThemeCss(true); return; }}
      if (msg === 'theme_changed:light') {{ applyThemeCss(false); return; }}
      if (msg.startsWith('history_data:')) {{
        try {{
          const data = JSON.parse(msg.slice('history_data:'.length));
          totalCount = data.total || 0;
          if (data.offset === 0) {{
            allItems = data.rows || [];
          }} else {{
            allItems = allItems.concat(data.rows || []);
          }}
          rebuildFlatRows();
        }} catch (_e) {{}}
      }}
    }});
  }}

  requestQuery(0);
</script>
</body>
</html>
"##,
        color_scheme = if is_dark { "dark" } else { "light" },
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
        initial_q_json = initial_q_json,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_history_html_with_search_clear_and_virtual_viewport() {
        let html = render_history_page(EffectiveTheme::Dark, "rust");
        assert!(html.contains("Clear all history?"));
        assert!(html.contains("history:query:"));
        assert!(html.contains("history:clear_all"));
        assert!(html.contains("history:delete:"));
        assert!(html.contains("renderVisibleWindow"));
        assert!(html.contains("\"rust\""));
    }
}
