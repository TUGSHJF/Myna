# Changelog

## 0.9.11 — Milestone I.8.2 + Milestone F.2 Verification
- **Immediate History Auto-Delete Prune on Save (`src/app.rs`):** Triggered `prune_old_history` immediately inside `settings:save:` when `history.auto_delete` is updated (in addition to startup and 24-hour checks) so `myna://settings -> History` immediately reflects pruned entry counts.
- **Top Match Built-in Root Domains (`src/omnibox.rs`):** Added 15 built-in well-known domains (`google.com`, `youtube.com`, `facebook.com`, `x.com`, `instagram.com`, `tiktok.com`, `github.com`, `reddit.com`, `wikipedia.org`, `amazon.com`, `netflix.com`, `linkedin.com`, `whatsapp.com`, `telegram.org`, `meta.com`) as Tier 0–1 Top Match fallback candidates so typing `"facebook"` or `"meta"` always prefers `facebook.com`/`meta.com` ahead of deep subdomain history URLs such as `adsmanager.facebook.com/...`.
- **Chrome-Style Inline Completion in Address Bar (`src/ui/toolbar.rs`, `src/omnibox.rs`, `src/app.rs`):** Added `inline_completion_suffix` and `inline_completion_subclass_proc` so typing a prefix of Top Match (e.g. `"facebook"` → `"facebook.com"`) populates and selects the remaining suffix (`".com"`) in the `EDIT` control while keeping typing replacement, `Right`/`End` acceptance, `Backspace` char removal + recompute, `Delete`/`Escape` cancellation, `Ctrl+L` select-all, and I.7 unfocused-click select-all working cleanly.

## 0.9.10 — Milestone I.8.1
- **Top Match Exact-Host Priority (`src/omnibox.rs`):** Enforced strict Top Match tier precedence (`Tier 0` exact root host > `Tier 1` root host prefix > `Tier 2` subdomain/segment/deep-host match > `Tier 3` title prefix `>= 2` chars > `Tier 4` URL substring `>= 2` chars) and ordered within-tier tie-breaking by shortest display URL length before `visit_count` and recency, so root domains like `facebook.com`, `youtube.com`, and `meta.com` always beat frequently visited deep URLs.

## 0.9.9 — Milestone I.8
- **Top Match Omnibox Row (`src/omnibox.rs`, `src/ui/autocomplete.rs`, `src/ui/theme_palette.rs`):** Added Firefox-style **Top Match** (`OmniboxSection::TopMatch`) at index `0` above `"What you typed"` whenever History (`visit_count`/recency), Bookmarks, or quick links contain a strong match (host prefix, whole domain label, or title prefix for queries `>= 2` characters). Highlighted with `palette.top_match_bg` and a right-aligned `"Top Match"` hint label so pressing `Enter` navigates immediately to the matched site while `Down` moves to `"What you typed"`.

## 0.9.7 — Milestone I.5 + Milestone F.2
- **Smart Omnibox (`src/omnibox.rs`, `src/ui/autocomplete.rs`, `src/ui/draw.rs`, `src/config.rs`, `src/app.rs`):** Upgraded the address bar dropdown into a Chrome-style multi-source omnibox ranking `What you typed` (default highlighted), `Tabs` (up to 3), `Bookmarks` (up to 3), `History` (up to 3 with inline `×` removal), DuckDuckGo `/ac/?q=` WinHTTP search suggestions (200ms debounced, 60s TTL cache, up to 5), and quick-links fallback. Added `40px` rich rows with `Clock`/`Tab`/`Star`/`Globe`/`Search` glyphs and bold matched-substring highlighting, `28px` section headers, persistent `28px` footer filter chips (`History`, `Favorites`, `Tabs`, `Tab`/`Shift+Tab` + `Space` cycling) + Search Settings gear button, and `Address bar suggestions` toggles under `myna://settings -> Search`.
- **Download Settings & Downloads List (`src/config.rs`, `src/downloads.rs`, `src/settings_page.rs`, `src/app.rs`):** Added configurable `config.download` (`dir`, `ask_where_to_save`, `show_bar`, `auto_hide_bar`) with `%VAR%` environment expansion and fallback to `%USERPROFILE%\Downloads`, `myna://settings -> Downloads` with `[Change…]` (`IFileOpenDialog` + `FOS_PICKFOLDERS`), optional Save As dialog (`IFileSaveDialog`), bar visibility/auto-hide toggles, and a scrollable `Downloads list` (`[Show in folder]`, `[×]` remove from list, `Clear downloads list`, total count & size).
- **History Settings & Auto-Delete (`src/config.rs`, `src/history.rs`, `src/settings_page.rs`, `src/app.rs`):** Added `config.history` (`record`, `auto_delete` supporting `"never" | "30d" | "90d" | "1y"`), `myna://settings -> History` with recording toggle, total entry count + `Manage history ->` link, auto-delete policy pruning on startup and every 24h, and confirmation-gated `Clear all history`.
- **Settings Sidebar Order (`src/settings_page.rs`):** Set `myna://settings` navigation order to `Appearance`, `Search`, `Downloads`, `History`, `Privacy`, `Performance`, `Updates`, `About`.

## 0.9.6 — Milestone J.2
- **Restored Full-Width Address Bar & Toolbar Memory Pill (`src/ui/toolbar.rs`, `src/app.rs`):** Restored the full-stretch D.3 address bar between Nav and Actions islands (removing the J.1 60% cap and top inner shadow) and returned the `28px` Memory pill (`Myna · XXX MB`) to the toolbar right actions island (left of `[Extensions] [Pinned…] [☰]`), while preserving J.1's `1px` toolbar glass highlight/bottom border, `6px` actions island padding, `18×18` icons, `30×30` Star button, and `10.5pt` address font.
- **Tab Strip Polish (`src/ui/tab_bar.rs`, `src/ui/theme_palette.rs`):** Upgraded tab pills to `32px` height (`16px` radius) with `tab_active_highlight` top glass glint + soft bottom accent glow on active tabs, semibold `10pt` titles on the active tab (`FW_SEMIBOLD`) and regular `10pt` on inactive tabs, transparent inactive tabs with hover glow rings, `18×18` close buttons with `#FF4DA6` hover fill, and a `32×32` accent-gradient `+` button.

## 0.9.5 — Milestone I.6
- **Error Page Stability & `0x80070057` Fix (`src/error_page.rs`, `src/webview.rs`, `src/app.rs`, `src/main.rs`):** Ignored benign/canceled `NavigationCompleted` statuses (`COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED` and `COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN`/`0`), added `validate_error_html` (`<= 512 KB`, non-empty, no `\0` bytes) + `MINIMAL_ERROR_HTML` fallback and URL sanitization/truncation, deferred `NavigateToString` out of COM/window-message callbacks via `WM_APP_SHOW_ERROR_PAGE` with active-tab/live-controller/non-minimized/non-discarded guards, and removed modal `MessageBoxW` popups from error-page rendering failures.

## 0.9.4 — Milestone J.1
- **Centered Address Bar & Inner Depth (`src/ui/toolbar.rs`, `src/ui/mod.rs`, `src/ui/theme_palette.rs`):** Capped the address pill width at ~60% of client width (clamped `380px–720px` at 96 DPI) and centered it between the Nav and Actions islands, added a `1px` top inner shadow (`rgba(0,0,0,0.12)`) inside the pill, enlarged the bookmark Star button to `30×30` (`16×16` glyph), bumped address bar font sizing to `10.5pt`, and added a glass `1px` top highlight + `1px` bottom border on the toolbar.
- **Tab Strip & Memory Pill Relocation (`src/ui/tab_bar.rs`, `src/app.rs`, `src/ui/theme_palette.rs`):** Moved the compact `28px` Memory pill (`Myna · XXX MB`, showing the Activity glyph on hover or active limit) into the top-right of `MynaTabBar` immediately left of the Shield button—leaving `[Extensions] [Pinned…] [☰]` in the toolbar actions island with tighter `6px` padding and `18×18` icons—and refined tabs to `30px` height (`15px` radius), `10pt` titles, `30×30` `+` button, higher active/inactive contrast, and a `1px` bottom strip border (`rgba(0,0,0,0.06)` Light / 40% `pill_border` Dark).

## 0.9.3 — Milestone G.5
- **Extension Deduplication & Cleanup (`src/extensions.rs`, `src/app.rs`):** Added `deduplicate_extensions` (matching by WebView2 `id`, canonicalized case-insensitive `path`, and `(name, version)` while preferring `pinned = true`), automatic deduplication + rewrite in `load_extensions()` and `save_extensions()`, duplicate blocking in `install_from_folder` and `install_from_crx` before creating redundant directories, and a startup `deduplicate_and_cleanup_extensions()` pass that removes duplicate entries and orphaned unpacked extension folders under `%LOCALAPPDATA%\MyBrowser\WebView2\Extensions\`.
- **Toolbar & Dropdown Defense (`src/ui/toolbar.rs`, `src/ui/extensions_popup.rs`):** Hardened `ToolbarState::set_pinned_extensions` to clear and rebuild `pinned_slots` strictly from deduplicated entries (verified by repeat-call unit test), and deduplicated `ExtensionsPopup` rows with a header warning notice if duplicate entries were encountered.

## 0.9.2 — Milestone F.2
- **Download Settings & Downloads List (`src/config.rs`, `src/downloads.rs`, `src/settings_page.rs`, `src/app.rs`, `src/webview.rs`):** Added `config.download` (`dir`, `ask_where_to_save`, `show_bar`, `auto_hide_bar`) with `%VAR%` environment expansion and fallback to `%USERPROFILE%\Downloads`, `myna://settings -> Downloads` with `[Change…]` (`IFileOpenDialog` + `FOS_PICKFOLDERS`), optional Save As dialog (`IFileSaveDialog`), bar visibility/auto-hide toggles, and an inline scrollable `Downloads list` (`[Show in folder]`, `[×]` remove from list, `Clear downloads list`, total count & size).
- **History Settings & Auto-Delete (`src/config.rs`, `src/history.rs`, `src/settings_page.rs`, `src/app.rs`):** Added `config.history` (`record`, `auto_delete` supporting `"never" | "30d" | "90d" | "1y"`), `myna://settings -> History` with recording toggle, total entry count + `Manage history ->` link, auto-delete policy pruning on startup and every 24h, and confirmation-gated `Clear history`.
- **Settings Sidebar Ordering (`src/settings_page.rs`):** Reordered `myna://settings` navigation to `Appearance`, `Search`, `Downloads`, `History`, `Privacy`, `Performance`, `Updates`, `About`.

## 0.9.0 — Milestone F
- **Downloads (`src/downloads.rs`, `src/ui/downloads_bar.rs`, `src/webview.rs`):** Hooked `ICoreWebView2_4::add_DownloadStarting` to silently auto-save into `%USERPROFILE%\Downloads` with collision renaming (`file (1).ext`), live progress/state listeners (`BytesReceivedChanged`, `StateChanged`), a `44px` Candy bottom `DownloadsBar` that reduces WebView2 height while visible and auto-hides `5s` after completion (`[Open Folder]`, `[Show in folder]`, `[Cancel]`, `[Clear ×]`), and `☰ -> Downloads` (`Ctrl+J`) layered popup (InPrivate saves files without persisting `downloads.json`).
- **Bookmarks (`src/bookmarks.rs`, `src/ui/bookmarks_popup.rs`, `src/ui/toolbar.rs`):** Added `%APPDATA%\MyBrowser\bookmarks.json` persistence with case-insensitive URL deduplication, a `28×28` address-pill Star toggle button (`Ctrl+D`), `☰ -> Bookmarks` (`Ctrl+D` toggle, click to open in new tab, right-click/`×` to remove), and `Manage bookmarks...` (`Ctrl+B`) modal dialog.
- **History (`src/history.rs`, `src/history_page.rs`, `src/app.rs`):** Added bundled `rusqlite` SQLite storage (`%APPDATA%\MyBrowser\history.db`, WAL mode + 30-minute deduplication window, skipping InPrivate windows and `myna://*` pages) and virtualized Candy `myna://history` (`Ctrl+H`) page with search, date groups (`Today` / `Yesterday` / `This week` / `Older`), single-click/Ctrl+click/context-remove, and confirmation clear.
- **Menu & Privacy (`src/ui/popup_menu.rs`, `src/settings_page.rs`):** Reordered the `☰` menu to include `Bookmarks ▶`, `History`, and `Downloads`, and added `Clear browsing data` (`history.db`, `downloads`, `bookmarks.json`) under `myna://settings -> Privacy`.

## 0.8.3 — Milestone K.4
- **Theme switch crash fix (`src/ui/theme.rs`, `src/app.rs`, `src/settings_page.rs`):** Removed synchronous `InvalidateRect(..., true)` + `SetWindowPos(..., SWP_FRAMECHANGED)` from `apply_title_bar_dark_mode` (which previously fired `WM_ERASEBKGND` -> `App::erase_background` -> `self.ui.borrow()` while `App::apply_theme` still held `self.ui.borrow_mut()`, panicking out of `wnd_proc`), decoupled WebView iteration from `self.tabs` borrows, and updated `myna://settings` live via `postMessage("theme_changed:dark"/"light")` without recreating controllers.
- **Additional WebView2 memory tuning (`src/webview.rs`, `src/config.rs`, `src/memory.rs`, `src/settings_page.rs`):** Expanded safe `AdditionalBrowserArguments` (`msEdgeCollections`, `msEdgeReadAloud`, `msEdgeTranslate`, `msEdgePasswordManager`, `msEdgeAutofill`, `msEdgeSidebar`, `msEdgeVideoCapture`, `--enable-features=MemorySaver`, `--disable-sync`, `--disable-breakpad`, `--no-pings`, `--disable-domain-reliability`, `--disable-client-side-phishing-detection`, etc.), added configurable `memory_limit.renderer_process_limit` (`0` = Unlimited, `2`/`3`/`4`), lowered default Memory Saver timeout to `15` minutes, added `memory_saver.aggressive` and `memory_saver.hidden_grace_secs` options, and added a live `Memory` summary card in `Settings -> Performance`.

## 0.8.2 — Milestone K.3
- **Configurable Memory Limit (`config.memory_limit`, `src/memory.rs`, `src/app.rs`):** Added `memory_limit` (`enabled: false`, `limit_mb: 1024` clamped to `256..=32768`, `auto_discard: true`) in `%APPDATA%\MyBrowser\config.json` and under `myna://settings` -> `Performance`.
- **Threshold Enforcement & Warning Chrome (`src/ui/theme_palette.rs`, `src/ui/toolbar.rs`, `src/ui/memory_popup.rs`):** Evaluated total working set on every 2.5s sampler tick (`evaluate_memory_limit` / `select_tabs_for_limit_discard`), automatically discarding up to `3` eligible inactive tabs when over limit and `auto_discard` is enabled (never discarding active, audio-playing, or InPrivate tabs). Added a Candy `warn_gradient` (`"Myna · XXX MB ⚠"` + limit shield icon) to the toolbar memory pill and `"Over memory limit"` banner + limit line to `MynaMemoryPopup`.

## 0.8.1 — Milestone K.2
- **Memory Saver (`config.memory_saver`, `src/memory.rs`, `src/app.rs`, `src/ui/tab_bar.rs`):** Added configurable inactive tab discarding (`enabled: true`, `timeout_minutes: 30` with `5`/`15`/`30`/`60`/`Never` options in `myna://settings` -> `Performance`) checked every `60s` (`WM_APP_MEMORY_SAVER_TICK`), capping automatic discards at `3` per cycle while protecting the active tab, InPrivate windows, and audio-playing tabs (`ICoreWebView2_8::IsDocumentPlayingAudio`). Discarded tabs close their WebView2 controller (`ctrl.Close()`), show a `Glyph::Moon` sleeping indicator + `"Discarded to save memory — click to reload"` tooltip, and reload their saved URL on click.
- **Video-friendly WebView2 tuning (`src/webview.rs`):** Kept hardware GPU acceleration enabled by default and added `--disable-features=...msEdgeMediaFoundation`, `--autoplay-policy=user-gesture-required`, `--disable-background-video-track`, and `--limit-fps=60`.
- **Memory Popup & Performance settings (`src/ui/memory_popup.rs`, `src/settings_page.rs`):** Expanded `MynaMemoryPopup` with `"Memory Saver: ON · N tabs sleeping"`, `"Chromium base (browser + GPU)"`, `"Per tab (estimated)"`, and `[Discard inactive tabs now]`, plus the new `Performance` section in `myna://settings`.

## 0.8.0 — Milestone K
- **Dependency & WebView2 footprint tuning:** Disabled default `shipup` `async`/`archive` features (`default-features = false, features = ["blocking", "default-tls"]`), added memory-saving `AdditionalBrowserArguments` (`--disable-features=msEdgeOnRamp,msEdgeShopping,msEdgeIdentity,msEdgeSync --disable-background-networking --disable-component-update --disable-default-apps`), disabled unused `ICoreWebView2Settings` features (status bar, password autosave, general autofill, swipe navigation), cleared internal tab HTML/URI caches on `BrowserWebView::close()`, and freed `CACHED_WINDOW_ICONS` on process exit.
- **Chrome Memory Indicator & Breakdown Popup (`src/memory.rs`, `src/ui/memory_popup.rs`):** Added PSAPI (`GetProcessMemoryInfo`) + ToolHelp (`CreateToolhelp32Snapshot`) sampling of `myna.exe` and active WebView2 descendant processes every 2.5s (`WM_APP_MEMORY_UPDATE`), a `28px` Candy pill (`Myna · XXX MB`) in the toolbar actions island, a click-to-open `MynaMemoryPopup` breakdown with `[Open Task Manager]`, and a `show_memory_indicator` toggle (`default: true`) under `myna://settings` -> Privacy.

## 0.7.4 — Milestone I.4
- **Maximized drag-to-restore:** While maximized (`IsZoomed`), empty tab strip clicks stay `HTCLIENT` on `MynaTabBar` (`CS_DBLCLKS`) so dragging past `4px` restores (`SW_RESTORE`), repositions the restored window proportionally beneath the cursor on the cursor's monitor, and moves continuously via a `SetCapture` loop (`SetWindowPos` with `SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE`) until mouse release or `Escape`, while single clicks stay maximized and `WM_LBUTTONDBLCLK` restores.

## 0.7.2 — Milestone I.2
- **Window & EXE icon support (`myna.ico` + `logo.png` fallback):** Added `build.rs` with `winres` (`0.1`) to embed `myna.ico` (`RT_GROUP_ICON`) and PE version metadata (`ProductName`, `FileDescription`, `CompanyName`, `LegalCopyright`) when `myna.ico` exists at build time (skipping silently if absent). Added cached runtime icon loading in `src/main.rs` (`myna.ico` next to `myna.exe` via `LoadImageW`, fallback to `logo.png` scaled via GDI+ `GdipCreateHICONFromBitmap`, then embedded resource fallback) and applied `ICON_SMALL` / `ICON_BIG` across normal, InPrivate, Update dialog, Extension popup, and Extensions dialog windows.

## 0.7.1 — Milestone I.1
- Auto-focus address bar (with empty selection / caret at end) whenever opening a new `myna://newtab` tab (`Ctrl+T`, `+` button, startup, InPrivate startup, `☰ → New Tab`) or navigating an existing tab to `myna://newtab`, with a `50ms` `SetTimer` guard against WebView2 focus steal and `WM_SETFOCUS` coordination, while preserving user focus when switching to an existing New Tab or when the window is minimized/inactive.

## 0.7.0 — Milestone I
- **Address bar editing shortcuts:** Added `Ctrl+A` select-all (with `WM_CHAR(0x01)` beep suppression) and triple-click full-line selection inside `address_edit_subclass_proc` (`src/ui/toolbar.rs`) while keeping `Ctrl+C`/`V`/`X` and double-click intact.
- **Address bar autocomplete (`src/ui/autocomplete.rs`):** Added a non-focus-stealing Candy layered popup (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`) anchored beneath the address pill showing up to 8 filtered `config.newtab_links` matches plus `"<query> — Search with <engine>"` with `Up`/`Down`/`Enter`/`Escape`, mouse hover/click, and suppression for empty inputs, explicit schemes, and >200-char pastes.
- **Full-page Settings (`myna://settings`, `src/settings_page.rs`):** Replaced the modal Settings dialog from `☰ → Settings...` and `Ctrl+,` with a built-in Candy HTML page (`Appearance`, `Search`, `Privacy`, `Updates`, `About`) saving immediately to `config.json` via `postMessage`, reloading live on theme changes, and supporting inline `[Check Now]` update status (`You're up to date` / `Could not check for updates (offline)` / Candy `Update Available` dialog).

## 0.6.5 — Milestone H
- Automatic update checks via `shipup` (`0.5.1`, blocking mode): added `src/updater.rs` (10s timeout against `https://github.com/TUGSHJF/Myna/releases/latest/download/latest.json`, silent on network errors/up-to-date), background single-run startup check after window + WebView2 initialize (`WM_APP_UPDATE_AVAILABLE`), Candy modal `Update Available` dialog (`src/ui/update_dialog.rs`) with release notes, download/install progress bar, inline retry on error, and `restart_with` cleanup, plus `"Check for updates on startup"` (`check_updates`) checkbox in Settings.

## 0.6.4 — Milestone G.5
- Empty address bar display on New Tab (`myna://newtab`): `App::format_address_display` maps `myna://newtab` / `about:newtab` to `""` in the toolbar `EDIT` control while keeping the `"Search or type URL..."` `EM_SETCUEBANNER` placeholder visible and preserving `Tab.url` as `"myna://newtab"` internally across startup, `Ctrl+T`, `Ctrl+L`, tab switching, InPrivate windows, and Back navigation.

## 0.6.3 — Milestone G.4
- Custom built-in Candy New Tab Page (`myna://newtab` / `about:newtab`, `src/newtab.rs`): loads `logo.png` from next to `myna.exe` (or renders gradient `"Myna"` text fallback), pill search box routed through configured search engine, and `config.json` `newtab_links` quick tiles (startup + `Ctrl+T` + `+` default to `myna://newtab`).
- Native extension popup overlay (`src/ui/extension_popup_window.rs`): clicking a pinned toolbar extension with `action.default_popup` now opens a borderless, `WS_EX_NOACTIVATE | WS_EX_TOPMOST` `320×400` WebView2 overlay anchored beneath the pinned icon sharing the main `ICoreWebView2Environment` (with toggle, Escape, tab-switch, click-outside dismissal, and new-tab fallback on init failure), while InPrivate windows gray out and disable pinned toolbar icons.

## 0.6.2 — Milestone G.3
- Added toolbar extension pinning (`v0.6.2`): extended `%APPDATA%\MyBrowser\extensions.json` with `pinned`, `has_popup`, `has_options`, `popup_path`, and `options_path` populated from `manifest.json`; added `Glyph::Pin` + pin toggles in both the Candy Extensions dropdown and Extensions modal dialog; rendered up to 6 pinned circular buttons between `[🧩]` and `[☰]` (overflow `…` when >6) with native GDI+ PNG icon loading (`<= 48px`), per-extension tooltips, 40% dimmed disabled styling, left-click launch/focus (`chrome-extension://<id>/<popup|options>` or Explorer fallback), and D.1 Candy right-click context menu (`Open popup`, `Open options`, `Unpin from toolbar`, `Remove extension`).

## 0.6.1 — Milestone G.2
- Added a `34×34` circular Extensions (`Glyph::Puzzle`) toolbar button to the left of `☰` with an `"Extensions (Ctrl+Shift+E)"` tooltip and a layered Candy dropdown (`src/ui/extensions_popup.rs`, `280px` width, up to `360px` height with vertical scroll, `"Extensions"` + `[Manage...]` header, extension rows with puzzle badge, toggle pill, and `×` remove button, empty state, and `"Open full Extensions..."` footer).

## 0.6.0 — Milestone G
- Extensions support via WebView2 CRX3 / unpacked extensions: enabled `CoreWebView2EnvironmentOptions::set_are_browser_extensions_enabled(true)`, wired `ICoreWebView2Profile7` (`AddBrowserExtension`, `GetBrowserExtensions`) and `ICoreWebView2BrowserExtension` (`Id`, `Name`, `IsEnabled`, `Enable`, `Remove`), added `src/extensions.rs` (`%APPDATA%\MyBrowser\extensions.json` + `%LOCALAPPDATA%\MyBrowser\WebView2\Extensions\` + zero-crate CRX3/CRX2/ZIP/Deflate unpacker), startup sync before first navigation, `src/ui/extensions_dialog.rs` Candy modal dialog (install `.crx` / unpacked folder, toggle, remove, scrollable list), `"Extensions"` menu item with puzzle icon, and `Ctrl+Shift+E` shortcut.

## 0.5.9 — Milestone D.12
- Eliminated the `1px` white/light border across restored and maximized windows on primary and secondary monitors: `WM_NCPAINT` returns `LRESULT(0)` unconditionally without calling `DefWindowProcW`, `apply_window_dwm_frame` disables DWM border coloring (`DWMWA_BORDER_COLOR = DWMWA_COLOR_NONE`) and switches corners (`DWMWCP_ROUND` restored / `DWMWCP_DONOTROUND` maximized) across `WM_SIZE` and `WM_DPICHANGED`, and `toggle_thick_frame` clears `WS_THICKFRAME` only when maximized while keeping it intact when restored.

## 0.5.8 — Milestone D.11
- Fixed multi-monitor white/top gap when moving windows across monitors with different work areas or DPIs: `WM_NCCALCSIZE` now resolves the destination monitor via `MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST)` instead of `MonitorFromWindow` on the pre-move `hwnd`, and `WM_DPICHANGED` applies the suggested rect only when restored while re-maximizing and refreshing layout/WebView2 when zoomed.

## 0.5.7 — Milestone D.10
- Fixed restore-from-minimize sizing guards: skipped `App::layout()` and `App::refresh_active_webview()` on `SIZE_MINIMIZED` / `0x0` bounds, guarded `WM_NCCALCSIZE` maximized work-area adjustment with `!IsIconic`, guarded `WM_DPICHANGED` resize with `!IsIconic`, checked `!fMinimized && !IsIconic` in `WM_ACTIVATE` while delegating to `DefWindowProcW`, and added minimized/restored guard unit tests.

## 0.5.6 — Milestone D.9
- Edge-to-edge maximize (`0px` inset across `rcWork` while keeping `WM_GETMINMAXINFO` taskbar isolation intact and skipping `WM_NCPAINT` inset painting) and fixed white flash on restore/Alt-Tab activation (`hbrBackground = NULL`, `WM_ERASEBKGND` always returns `1`, and `WM_ACTIVATE` / `WM_SIZE` trigger `App::refresh_active_webview()` to sync bounds, `NotifyParentWindowPositionChanged`, `SetIsVisible`, and chrome-only invalidation).

## 0.5.5 — Milestone D.8
- Fixed maximized taskbar unresponsiveness: constrained `WM_GETMINMAXINFO` (`ptMaxPosition`/`ptMaxSize`) to `mi.rcWork` (leaving a `2px` bottom clearance when Auto-Hide sets `rcWork == rcMonitor`), restored the `6px` bottom candy inset on `rcWork` (replacing D.7's `0px` flush bottom) so the maximized frame never overlaps the taskbar or triggers fullscreen suppression, and painted all four `6px` inset bands in `WM_NCPAINT`.

## 0.5.4 — Milestone D.7
- Flush bottom on maximize: kept `6px` DPI-scaled candy inset on top/left/right when maximized and set bottom inset to `0px` so WebView2 sits flush against the Windows taskbar.

## 0.5.3 — Milestone D.6
- Maximized window polish: added a `6px` DPI-scaled candy-gradient inset around maximized (`IsZoomed`) windows via `WM_NCCALCSIZE` + `WM_NCPAINT`, returned `HTCLIENT` in `WM_NCHITTEST` when maximized, and re-applied `DWMWCP_ROUND` on `SIZE_MAXIMIZED` / `SIZE_RESTORED`.

## 0.5.2 — Milestone D.5
- Candy Settings dialog redesign: replaced classic Win32 dialog chrome with a borderless rounded (`12px`) Candy modal window (`WS_POPUP`, draggable `44px` header with `×`, pill EDITs with focus glow, custom Candy dropdown pickers for Search Engine & Theme, inline validation message, and pill Cancel / accent-gradient Save buttons).

## 0.5.1 — Milestone D.4
- Borderless candy window with custom title bar controls: removed native caption via `WS_POPUP | WS_THICKFRAME` + `WM_NCCALCSIZE`, enabled Windows 11 DWM rounded corners (`DWMWCP_ROUND`), moved `Shield` (New Private Window) pill and added `[—] [□/❐] [×]` controls to top-right of the tab strip with drag-to-move (`HTCAPTION`), edge resizing, Aero Snap, and compact Menu-only actions island.

## 0.5.0 — Milestone E
- Multi-tab support: candy tab strip above toolbar, per-tab WebView2 controllers, `Ctrl+T`/`Ctrl+W`/`Ctrl+Tab`/`Ctrl+Shift+Tab`/`Ctrl+1..9` shortcuts, private windows support tabs, middle-click close, tab title/URL sync.

## 0.4.3 — Milestone D.3
- Visual polish on floating-island chrome: uniform `34×34` buttons (`radius 17px`), `20×20` brighter nav icons (`#E8D8FF` dark / `#3D2A52` light, `#FFFFFF40` disabled in dark), `12px` separation between islands, `1px` bottom inner island shadow, `8px`/`6px` actions padding, vertical centering refinements, and 30% dark hover glow with `1px` ring.

## 0.4.2 — Milestone D.2
- Integrated floating-island chrome, full-window candy background, refined typography, larger icons.

## 0.4.1 — Milestone D.1
- Replaced Win32 `TrackPopupMenu` with a custom layered GDI+ candy popup menu (`12px` rounded corners, subtle vertical light/dark gradients, drop shadow, vector icons, hover glow animation, keyboard navigation, and monitor work-area clamping).
- Softened dark toolbar gradient (`#1B1230` -> `#2A1B3D` -> `#3A1F3A`) and added a subtle `1px` top glassy highlight.

## 0.4.0 — Milestone D
- Candy/Sleek UI overhaul — custom-drawn rounded toolbar, pill address bar, accent gradient buttons, GDI+ rendering, light/dark palettes.

## 0.3.0 — Milestone C
- Added independent InPrivate top-level windows (`CoreWebView2ControllerOptions::SetIsInPrivateModeEnabled(true)`) via `Ctrl+Shift+N`, toolbar `Priv` button, and `☰ -> New Private Window`.
- Added multi-window lifecycle tracking so closing one window leaves other open windows running.
- Added global keyboard shortcuts (`Ctrl+L`, `Ctrl+R`/`F5`, `Alt+Left`, `Alt+Right`, `Ctrl+Shift+N`) with WebView2 key consumption to prevent conflicting default navigation.
- Added debug-only `F12` DevTools support (`ICoreWebView2::OpenDevToolsWindow`) and disabled DevTools in release builds.
- Bumped package version to `0.3.0` (reflected dynamically in About Myna) and added `README.md` and `CHANGELOG.md`.

## 0.2.0 — Milestone B
- Added built-in self-contained UTF-8 HTML error page (`NavigateToString`) with `WebErrorStatus` details and a `Retry` button (`postMessage('retry')`).
- Extended `%APPDATA%\MyBrowser\config.json` schema (`private_window_default`, `phase2.*`) with backward-compatible defaults.
- Added System / Light / Dark theming via `AppsUseLightTheme`, `WM_SETTINGCHANGE`, `DwmSetWindowAttribute`, `SetWindowTheme`, `WM_CTLCOLOR*`, and WebView2 `PreferredColorScheme`.
- Added native Win32 modal Settings dialog, updated `☰` menu, and About Myna dialog.

## 0.1.0 — Milestone A
- Initial native Win32 browser window, DPI-aware toolbar (`Back`, `Forward`, `Reload`, `Home`, `Stop`, subclassed `EDIT` address bar, `☰` menu), and statically linked `webview2-com` host.
- Implemented URL normalization (`https://` auto-prefix), DuckDuckGo search fallback, URL/title sync, and Back/Forward/Stop button state tracking.
