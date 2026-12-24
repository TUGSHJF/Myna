# Myna

Myna is a lightweight, fast, native Windows 10/11 web browser written in Rust. It pairs a custom GDI+ "Candy / Sleek" chrome (`v0.9.11` borderless `32px` pill tab strip with `32×32` accent `+` button, full-stretch pill address bar with focus glow, inline autocomplete, and smart omnibox with exact-host Top Match, compact toolbar memory pill, rounded `18×18` vector buttons, and light/dark palettes) via the `windows` crate with the OS-provided Microsoft Edge WebView2 runtime via `webview2-com`, producing a single standalone executable with no bundled Chromium, Node.js, or external image/DLL assets.

## Requirements

- Windows 10 or Windows 11 (`x86_64`)
- Microsoft Edge WebView2 Runtime (preinstalled on Windows 11 and most Windows 10 machines)
- Rust stable toolchain (`x86_64-pc-windows-msvc`, edition 2021) + Visual Studio C++ Build Tools (to build from source)

## Build

```powershell
cargo build --release
```

The standalone binary is written to `target\release\myna.exe`.

## Run

```powershell
target\release\myna.exe
```

Or run a debug build from Cargo:

```powershell
cargo run
```

## Data & Configuration Paths

- **Data & Configuration Paths:** `%APPDATA%\MyBrowser\config.json`, `bookmarks.json`, `history.db`, `downloads.json`, `extensions.json`, and `%LOCALAPPDATA%\MyBrowser\WebView2\`
- **Smart Omnibox & Top Match (`v0.9.7`–`v0.9.9`):** Address bar autocomplete ranks **Top Match** (host/title strong matches by visit count & recency), `What you typed`, open tabs, bookmarks, recent history (with inline `×` removal), and debounced 60s-cached DuckDuckGo search suggestions alongside persistent `History` / `Favorites` / `Tabs` footer filter chips (`Tab`/`Shift+Tab`).
- **Downloads, Bookmarks & History (`v0.9.0`–`v0.9.2`):** Configurable download location (`%USERPROFILE%\Downloads` by default), optional Save As prompt (`ask_where_to_save`), downloads bar toggles & Settings list, bookmarks via address-bar Star (`Ctrl+D`) / `Bookmarks` popup & manager (`Ctrl+B`), and local SQLite browsing history (`myna://history`, `Ctrl+H`) with recording toggle and auto-delete policy in `myna://settings`.
- **Extensions manifest (`v0.9.3` deduplicated on load/install):** `%APPDATA%\MyBrowser\extensions.json`
- **Unpacked extensions:** `%LOCALAPPDATA%\MyBrowser\WebView2\Extensions\`
- **WebView2 user data:** `%LOCALAPPDATA%\MyBrowser\WebView2\`

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+L` | Focus address bar and select all |
| `Ctrl+T` | Open a new tab (homepage) |
| `Ctrl+W` | Close active tab (closes window on last tab) |
| `Ctrl+Tab` | Switch to next tab |
| `Ctrl+Shift+Tab` | Switch to previous tab |
| `Ctrl+1` .. `Ctrl+8` | Switch to tab 1..8 |
| `Ctrl+9` | Switch to last tab |
| `Middle-click` (tab) | Close clicked tab |
| `Ctrl+R` / `F5` | Reload current page |
| `Alt+Left` | Go back |
| `Alt+Right` | Go forward |
| `Ctrl+Shift+N` | Open a new InPrivate window |
| `Ctrl+Shift+E` | Open Extensions manager |
| `Ctrl+D` | Toggle bookmark for current page |
| `Ctrl+B` | Open Bookmarks manager |
| `Ctrl+H` | Open History (`myna://history`) |
| `Ctrl+J` | Open Downloads popup |
| `Ctrl+,` | Open Settings (`myna://settings`) |
| `F12` | Open WebView2 DevTools (debug builds only) |

## Version & License

- Current version: `0.9.0`
- License: MIT
