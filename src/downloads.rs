use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, IShellItem,
    SHCreateItemFromParsingName, ShellExecuteW, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
    FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::config::{app_data_dir, expand_env_vars, DownloadConfig};
use crate::util::{to_wide, unix_timestamp_now};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadState {
    Pending,
    InProgress,
    Completed,
    Interrupted(String),
    Canceled,
}

#[derive(Clone)]
pub struct DownloadItem {
    pub id: u64,
    pub url: String,
    pub file_name: String,
    pub target_path: PathBuf,
    pub bytes_received: i64,
    pub total_bytes: i64,
    pub state: DownloadState,
    pub completed_at: Option<Instant>,
    pub is_private: bool,
    pub operation: Option<ICoreWebView2DownloadOperation>,
}

impl DownloadItem {
    pub fn is_active(&self) -> bool {
        matches!(
            self.state,
            DownloadState::Pending | DownloadState::InProgress
        )
    }

    pub fn progress_fraction(&self) -> Option<f32> {
        if self.total_bytes > 0 {
            Some((self.bytes_received.max(0) as f32 / self.total_bytes as f32).clamp(0.0, 1.0))
        } else {
            None
        }
    }

    pub fn progress_text(&self) -> String {
        match &self.state {
            DownloadState::Pending => "Starting...".to_string(),
            DownloadState::InProgress => {
                if self.total_bytes > 0 {
                    format!(
                        "{} / {}",
                        format_bytes(self.bytes_received),
                        format_bytes(self.total_bytes)
                    )
                } else {
                    format!("{} downloaded", format_bytes(self.bytes_received))
                }
            }
            DownloadState::Completed => "\u{2713} Downloaded".to_string(),
            DownloadState::Interrupted(reason) => {
                if reason.is_empty() {
                    "Interrupted".to_string()
                } else {
                    format!("Interrupted: {reason}")
                }
            }
            DownloadState::Canceled => "Canceled".to_string(),
        }
    }

    pub fn cancel(&mut self) {
        if let Some(op) = self.operation.as_ref() {
            let _ = unsafe { op.Cancel() };
        }
        self.state = DownloadState::Canceled;
        self.operation = None;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PersistedDownload {
    url: String,
    file_name: String,
    target_path: String,
    bytes_received: i64,
    total_bytes: i64,
    state: String,
    #[serde(default)]
    completed_unix: i64,
}

/// Resolves the active download folder from `DownloadConfig`, expanding `%VAR%` placeholders
/// and falling back to `%USERPROFILE%\Downloads` if the configured path is empty, invalid, or
/// cannot be created.
pub fn download_dir(cfg: &DownloadConfig) -> Result<PathBuf> {
    let raw = cfg.dir.trim();
    if !raw.is_empty() {
        let expanded = expand_env_vars(raw);
        let trimmed = expanded.trim();
        if !trimmed.is_empty() && !trimmed.contains('%') {
            let candidate = PathBuf::from(trimmed);
            if candidate.is_absolute() && fs::create_dir_all(&candidate).is_ok() {
                return Ok(candidate);
            }
        }
    }
    user_downloads_dir()
}

/// Returns `%USERPROFILE%\Downloads` (falling back to `%APPDATA%\MyBrowser\Downloads`).
pub fn user_downloads_dir() -> Result<PathBuf> {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let dir = PathBuf::from(profile).join("Downloads");
        fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create Downloads directory {}", dir.display()))?;
        return Ok(dir);
    }
    let fallback = app_data_dir()?.join("Downloads");
    fs::create_dir_all(&fallback).with_context(|| {
        format!(
            "Failed to create Downloads directory {}",
            fallback.display()
        )
    })?;
    Ok(fallback)
}

/// Returns `%APPDATA%\MyBrowser\downloads.json`.
pub fn downloads_history_path() -> Result<PathBuf> {
    Ok(app_data_dir()?.join("downloads.json"))
}

/// Loads persisted non-InPrivate downloads along with their recorded completion timestamps.
pub fn load_persisted_downloads_with_times() -> Result<(Vec<DownloadItem>, HashMap<u64, i64>)> {
    let path = downloads_history_path()?;
    match fs::read_to_string(&path) {
        Ok(raw) => {
            let clean = raw.trim_start_matches('\u{FEFF}');
            let list: Vec<PersistedDownload> = serde_json::from_str(clean).unwrap_or_default();
            let mut times = HashMap::with_capacity(list.len());
            let items = list
                .into_iter()
                .enumerate()
                .map(|(i, p)| {
                    let id = (i as u64) + 1;
                    let ts = if p.completed_unix > 0 {
                        p.completed_unix
                    } else {
                        file_modified_unix(Path::new(&p.target_path)).unwrap_or(0)
                    };
                    if ts > 0 {
                        times.insert(id, ts);
                    }
                    DownloadItem {
                        id,
                        url: p.url,
                        file_name: p.file_name,
                        target_path: PathBuf::from(p.target_path),
                        bytes_received: p.bytes_received,
                        total_bytes: p.total_bytes,
                        state: match p.state.as_str() {
                            "completed" => DownloadState::Completed,
                            "canceled" => DownloadState::Canceled,
                            other => DownloadState::Interrupted(other.to_string()),
                        },
                        completed_at: None,
                        is_private: false,
                        operation: None,
                    }
                })
                .collect();
            Ok((items, times))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Vec::new(), HashMap::new())),
        Err(e) => Err(e).with_context(|| format!("Failed to read {}", path.display())),
    }
}

/// Persists non-InPrivate completed/finished download entries with completion timestamps.
pub fn save_persisted_downloads_with_times(
    items: &[DownloadItem],
    times: &HashMap<u64, i64>,
) -> Result<()> {
    let path = downloads_history_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let now = unix_timestamp_now();
    let persisted: Vec<PersistedDownload> = items
        .iter()
        .filter(|d| !d.is_private && !d.is_active())
        .take(50)
        .map(|d| {
            let completed_unix = times
                .get(&d.id)
                .copied()
                .filter(|&t| t > 0)
                .or_else(|| file_modified_unix(&d.target_path))
                .unwrap_or(now);
            PersistedDownload {
                url: d.url.clone(),
                file_name: d.file_name.clone(),
                target_path: d.target_path.to_string_lossy().into_owned(),
                bytes_received: d.bytes_received,
                total_bytes: d.total_bytes,
                state: match &d.state {
                    DownloadState::Completed => "completed".to_string(),
                    DownloadState::Canceled => "canceled".to_string(),
                    DownloadState::Interrupted(r) => r.clone(),
                    DownloadState::Pending | DownloadState::InProgress => "completed".to_string(),
                },
                completed_unix,
            }
        })
        .collect();
    let json = serde_json::to_string_pretty(&persisted)?;
    fs::write(&path, format!("{json}\n"))?;
    Ok(())
}

/// Clears persisted download history metadata without deleting any downloaded files on disk.
pub fn clear_persisted_downloads() -> Result<()> {
    save_persisted_downloads_with_times(&[], &HashMap::new())
}

fn file_modified_unix(path: &Path) -> Option<i64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let secs = modified.duration_since(UNIX_EPOCH).ok()?.as_secs();
    i64::try_from(secs).ok()
}

fn format_download_time(unix_secs: i64) -> String {
    if unix_secs <= 0 {
        return "—".to_string();
    }
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let hh = secs_of_day / 3600;
    let mm = (secs_of_day % 3600) / 60;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02} {hh:02}:{mm:02} UTC")
}

/// Builds JSON payload representing recent downloads for `myna://settings -> Downloads`.
pub fn build_settings_downloads_payload(
    items: &[DownloadItem],
    times: &HashMap<u64, i64>,
) -> serde_json::Value {
    let mut total_bytes: i64 = 0;
    let rows: Vec<serde_json::Value> = items
        .iter()
        .map(|d| {
            let size_val = if d.bytes_received > 0 {
                d.bytes_received
            } else if d.total_bytes > 0 {
                d.total_bytes
            } else {
                0
            };
            total_bytes = total_bytes.saturating_add(size_val);
            let ts = times
                .get(&d.id)
                .copied()
                .filter(|&t| t > 0)
                .or_else(|| file_modified_unix(&d.target_path))
                .unwrap_or(0);
            serde_json::json!({
                "id": d.id,
                "file_name": d.file_name,
                "target_path": d.target_path.to_string_lossy(),
                "size_text": format_bytes(size_val),
                "status_text": d.progress_text(),
                "time_text": format_download_time(ts),
                "is_active": d.is_active(),
            })
        })
        .collect();
    serde_json::json!({
        "items": rows,
        "total_count": items.len(),
        "total_bytes_text": format_bytes(total_bytes),
    })
}

/// Opens a native Win32 folder picker (`IFileOpenDialog` + `FOS_PICKFOLDERS`) initialized at `current_dir`.
pub fn pick_download_folder(owner: HWND, current_dir: &Path) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
        let _ = dialog.SetTitle(w!("Choose Download Location"));
        if current_dir.exists() {
            let wide_dir = to_wide(&current_dir.to_string_lossy());
            if let Ok(folder_item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide_dir.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&folder_item);
            }
        }
        if dialog.Show(Some(owner)).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
        path_str.map(PathBuf::from)
    }
}

/// Shows a native Save As dialog (`IFileSaveDialog`) pre-filled with `suggested_name` and `default_dir`.
pub fn prompt_save_download_as(
    owner: HWND,
    default_dir: &Path,
    suggested_name: &str,
) -> Option<PathBuf> {
    let clean_name = sanitize_filename(suggested_name);
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetOptions(FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
        let _ = dialog.SetTitle(w!("Save Download As"));
        if default_dir.exists() {
            let wide_dir = to_wide(&default_dir.to_string_lossy());
            if let Ok(folder_item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide_dir.as_ptr()), None)
            {
                let _ = dialog.SetFolder(&folder_item);
            }
        }
        let wide_name = to_wide(&clean_name);
        let _ = dialog.SetFileName(PCWSTR(wide_name.as_ptr()));
        if dialog.Show(Some(owner)).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
        path_str.map(PathBuf::from)
    }
}

/// Strips directory segments and Windows-disallowed filename characters.
pub fn sanitize_filename(raw: &str) -> String {
    let leaf = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(raw)
        .trim();
    let cleaned: String = leaf
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim_matches([' ', '.']).to_string();
    if trimmed.is_empty() {
        "download".to_string()
    } else {
        trimmed
    }
}

/// Computes a non-colliding path in `dir`, appending ` (1)`, ` (2)`, ... before the extension.
pub fn unique_download_path(dir: &Path, raw_name: &str) -> PathBuf {
    let file_name = sanitize_filename(raw_name);
    let candidate = dir.join(&file_name);
    if !candidate.exists() {
        return candidate;
    }

    let path_ref = Path::new(&file_name);
    let stem = path_ref
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("download");
    let ext = path_ref.extension().and_then(|s| s.to_str());

    let mut idx = 1u32;
    loop {
        let next_name = match ext {
            Some(ext) if !ext.is_empty() => format!("{stem} ({idx}).{ext}"),
            _ => format!("{stem} ({idx})"),
        };
        let next = dir.join(next_name);
        if !next.exists() {
            return next;
        }
        idx = idx.saturating_add(1);
    }
}

pub fn format_bytes(bytes: i64) -> String {
    let b = bytes.max(0) as f64;
    if b < 1024.0 {
        format!("{} B", bytes.max(0))
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", b / (1024.0 * 1024.0 * 1024.0))
    }
}

/// Opens the target file or folder in the Windows Shell.
pub fn open_in_shell(hwnd: HWND, path: &Path) {
    let wide = to_wide(&path.to_string_lossy());
    unsafe {
        ShellExecuteW(
            Some(hwnd),
            windows::core::w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Reveals a downloaded file in File Explorer via `/select,<path>`.
pub fn reveal_in_explorer(hwnd: HWND, path: &Path) {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            open_in_shell(hwnd, parent);
        }
        return;
    }
    let arg = format!("/select,\"{}\"", path.to_string_lossy());
    let wide_arg = to_wide(&arg);
    unsafe {
        ShellExecuteW(
            Some(hwnd),
            windows::core::w!("open"),
            windows::core::w!("explorer.exe"),
            PCWSTR(wide_arg.as_ptr()),
            None,
            SW_SHOWNORMAL,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_download_path_renames_collisions_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "myna_dl_test_{}_{}",
            std::process::id(),
            crate::util::unix_timestamp_now()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp downloads dir");

        let p0 = unique_download_path(&dir, "report.pdf");
        assert_eq!(p0.file_name().and_then(|s| s.to_str()), Some("report.pdf"));
        fs::write(&p0, b"a").expect("write p0");

        let p1 = unique_download_path(&dir, "report.pdf");
        assert_eq!(
            p1.file_name().and_then(|s| s.to_str()),
            Some("report (1).pdf")
        );
        fs::write(&p1, b"b").expect("write p1");

        let p2 = unique_download_path(&dir, "report.pdf");
        assert_eq!(
            p2.file_name().and_then(|s| s.to_str()),
            Some("report (2).pdf")
        );

        let no_ext0 = unique_download_path(&dir, "README");
        fs::write(&no_ext0, b"r").expect("write no_ext0");
        let no_ext1 = unique_download_path(&dir, "README");
        assert_eq!(
            no_ext1.file_name().and_then(|s| s.to_str()),
            Some("README (1)")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_and_format_bytes_handle_edge_cases() {
        assert_eq!(sanitize_filename("../../evil:file?.txt"), "evil_file_.txt");
        assert_eq!(sanitize_filename("..."), "download");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(3_355_443), "3.2 MB");
    }

    #[test]
    fn download_dir_expands_or_falls_back() {
        let custom = std::env::temp_dir().join(format!(
            "myna_cfg_dl_dir_{}_{}",
            std::process::id(),
            crate::util::unix_timestamp_now()
        ));
        let _ = fs::remove_dir_all(&custom);

        let cfg = DownloadConfig {
            dir: custom.to_string_lossy().into_owned(),
            ..DownloadConfig::default()
        };
        let resolved = download_dir(&cfg).expect("resolve custom dir");
        assert_eq!(resolved, custom);
        assert!(resolved.is_dir());
        let _ = fs::remove_dir_all(&custom);

        let fallback_cfg = DownloadConfig {
            dir: String::new(),
            ..DownloadConfig::default()
        };
        let fallback = download_dir(&fallback_cfg).expect("fallback to user downloads");
        assert_eq!(fallback, user_downloads_dir().expect("default dir"));
    }
}
