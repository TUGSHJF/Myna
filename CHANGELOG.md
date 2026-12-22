# Changelog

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
