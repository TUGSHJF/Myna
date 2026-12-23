# Myna

Myna is a lightweight, fast, native Windows 10/11 web browser written in Rust. It pairs a custom GDI+ "Candy / Sleek" toolbar UI (gradient toolbar, pill address bar with lock icon and focus glow, rounded vector buttons, and light/dark palettes) via the `windows` crate with the OS-provided Microsoft Edge WebView2 runtime via `webview2-com`, producing a single standalone executable with no bundled Chromium, Node.js, or external image/DLL assets.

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

- **Settings:** `%APPDATA%\MyBrowser\config.json`
- **Extensions manifest:** `%APPDATA%\MyBrowser\extensions.json`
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
| `F12` | Open WebView2 DevTools (debug builds only) |

## Version & License

- Current version: `0.6.4`
- License: MIT
