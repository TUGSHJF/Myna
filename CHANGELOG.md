# Changelog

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
