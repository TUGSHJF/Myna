use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::{app_data_dir, webview_user_data_dir};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub has_popup: bool,
    #[serde(default)]
    pub has_options: bool,
    #[serde(default)]
    pub popup_path: Option<String>,
    #[serde(default)]
    pub options_path: Option<String>,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtensionLaunchTarget {
    Url(String),
    Folder(PathBuf),
}

/// Returns `%APPDATA%\MyBrowser\extensions.json`.
pub fn extensions_manifest_path() -> Result<PathBuf> {
    Ok(app_data_dir()?.join("extensions.json"))
}

/// Returns `%LOCALAPPDATA%\MyBrowser\WebView2\Extensions`.
pub fn extensions_storage_dir() -> Result<PathBuf> {
    Ok(webview_user_data_dir()?.join("Extensions"))
}

/// Resolves an extension entry's stored path to an absolute directory on disk.
pub fn resolve_extension_dir(entry: &ExtensionEntry) -> Result<PathBuf> {
    let p = Path::new(&entry.path);
    if p.is_absolute() {
        Ok(p.to_path_buf())
    } else {
        Ok(webview_user_data_dir()?.join(p))
    }
}

/// Deduplicates extension entries by WebView2 `id`, canonicalized `path`, and `(name, version)`,
/// preferring `pinned = true` (then later/enabled entries) and returning `(deduped, removed)`.
pub fn deduplicate_extensions(
    entries: &[ExtensionEntry],
) -> (Vec<ExtensionEntry>, Vec<ExtensionEntry>) {
    deduplicate_extensions_with_root(entries, extensions_storage_dir().ok().as_deref())
}

fn normalized_entry_path_key(entry: &ExtensionEntry, storage_root: Option<&Path>) -> String {
    let resolved = if Path::new(&entry.path).is_absolute() {
        Some(PathBuf::from(&entry.path))
    } else {
        storage_root
            .and_then(|root| root.parent())
            .map(|parent| parent.join(&entry.path))
            .or_else(|| resolve_extension_dir(entry).ok())
    };
    if let Some(p) = resolved {
        if let Ok(canon) = fs::canonicalize(&p) {
            return canon.to_string_lossy().to_ascii_lowercase();
        }
        return p
            .to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_ascii_lowercase();
    }
    entry
        .path
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn normalized_name_version_key(name: &str, version: &str) -> (String, String) {
    (
        name.trim().to_ascii_lowercase(),
        version.trim().to_ascii_lowercase(),
    )
}

fn entry_is_valid_on_disk(entry: &ExtensionEntry, storage_root: Option<&Path>) -> bool {
    let dir = if Path::new(&entry.path).is_absolute() {
        PathBuf::from(&entry.path)
    } else if let Some(parent) = storage_root.and_then(|r| r.parent()) {
        parent.join(&entry.path)
    } else if let Ok(d) = resolve_extension_dir(entry) {
        d
    } else {
        return false;
    };
    dir.join("manifest.json").is_file()
}

fn should_replace_existing_entry(
    existing: &ExtensionEntry,
    candidate: &ExtensionEntry,
    storage_root: Option<&Path>,
) -> bool {
    if candidate.pinned != existing.pinned {
        return candidate.pinned;
    }
    let cand_valid = entry_is_valid_on_disk(candidate, storage_root);
    let exist_valid = entry_is_valid_on_disk(existing, storage_root);
    if cand_valid != exist_valid {
        return cand_valid;
    }
    if candidate.enabled != existing.enabled {
        return candidate.enabled;
    }
    // Prefer the newer entry when both have equal priority flags.
    true
}

fn merge_kept_entry_flags(kept: &mut ExtensionEntry, dropped: &ExtensionEntry) {
    kept.pinned |= dropped.pinned;
    kept.enabled |= dropped.enabled;
    if kept.id.is_empty() && !dropped.id.is_empty() {
        kept.id = dropped.id.clone();
    }
    if !kept.has_popup && dropped.has_popup {
        kept.has_popup = dropped.has_popup;
        kept.popup_path = dropped.popup_path.clone();
    }
    if !kept.has_options && dropped.has_options {
        kept.has_options = dropped.has_options;
        kept.options_path = dropped.options_path.clone();
    }
}

fn deduplicate_extensions_with_root(
    entries: &[ExtensionEntry],
    storage_root: Option<&Path>,
) -> (Vec<ExtensionEntry>, Vec<ExtensionEntry>) {
    let mut kept: Vec<ExtensionEntry> = Vec::with_capacity(entries.len());
    let mut removed: Vec<ExtensionEntry> = Vec::new();

    for cand in entries {
        let cand_id = cand.id.trim().to_ascii_lowercase();
        let cand_path = normalized_entry_path_key(cand, storage_root);
        let cand_nv = normalized_name_version_key(&cand.name, &cand.version);

        let dup_idx = kept.iter().position(|cur| {
            let cur_id = cur.id.trim().to_ascii_lowercase();
            let same_id = !cand_id.is_empty() && !cur_id.is_empty() && cur_id == cand_id;
            let same_path =
                !cand_path.is_empty() && cand_path == normalized_entry_path_key(cur, storage_root);
            let same_nv = !cand_nv.0.is_empty()
                && cand_nv == normalized_name_version_key(&cur.name, &cur.version);
            same_id || same_path || same_nv
        });

        if let Some(idx) = dup_idx {
            let replace = should_replace_existing_entry(&kept[idx], cand, storage_root);
            if replace {
                let mut new_kept = cand.clone();
                let old = std::mem::replace(&mut kept[idx], cand.clone());
                merge_kept_entry_flags(&mut new_kept, &old);
                kept[idx] = new_kept;
                removed.push(old);
            } else {
                merge_kept_entry_flags(&mut kept[idx], cand);
                removed.push(cand.clone());
            }
        } else {
            kept.push(cand.clone());
        }
    }

    (kept, removed)
}

/// Removes any unpacked extension directories under `storage_root` that belong to a removed
/// duplicate or are unreferenced leftovers matching an already-installed `(name, version)`.
fn cleanup_duplicate_extension_dirs(
    kept: &[ExtensionEntry],
    removed: &[ExtensionEntry],
    storage_root: &Path,
) -> usize {
    let mut removed_count = 0usize;
    let kept_paths: HashSet<String> = kept
        .iter()
        .map(|e| normalized_entry_path_key(e, Some(storage_root)))
        .collect();
    let kept_nvs: HashSet<(String, String)> = kept
        .iter()
        .map(|e| normalized_name_version_key(&e.name, &e.version))
        .collect();

    for dup in removed {
        let dup_path_key = normalized_entry_path_key(dup, Some(storage_root));
        if kept_paths.contains(&dup_path_key) {
            continue;
        }
        let dir = if Path::new(&dup.path).is_absolute() {
            PathBuf::from(&dup.path)
        } else if let Some(parent) = storage_root.parent() {
            parent.join(&dup.path)
        } else {
            continue;
        };
        if dir.exists() && remove_extension_dir_safe(&dir, storage_root).is_ok() {
            removed_count += 1;
            #[cfg(debug_assertions)]
            eprintln!(
                "[myna::ext] removed duplicate extension folder {}",
                dir.display()
            );
        }
    }

    if let Ok(read_dir) = fs::read_dir(storage_root) {
        for item in read_dir.flatten() {
            let path = item.path();
            if !path.is_dir() {
                continue;
            }
            let key = fs::canonicalize(&path)
                .unwrap_or_else(|_| path.clone())
                .to_string_lossy()
                .to_ascii_lowercase();
            if kept_paths.contains(&key) {
                continue;
            }
            if let Ok(meta) = read_chrome_manifest_meta(&path) {
                let nv = normalized_name_version_key(&meta.name, &meta.version);
                if kept_nvs.contains(&nv) && remove_extension_dir_safe(&path, storage_root).is_ok()
                {
                    removed_count += 1;
                    #[cfg(debug_assertions)]
                    eprintln!(
                        "[myna::ext] removed orphaned duplicate folder {} ({} v{})",
                        path.display(),
                        meta.name,
                        meta.version
                    );
                }
            }
        }
    }

    removed_count
}

/// One-time startup deduplication and cleanup for `%APPDATA%\MyBrowser\extensions.json`
/// and `%LOCALAPPDATA%\MyBrowser\WebView2\Extensions\`.
pub fn deduplicate_and_cleanup_extensions() -> Result<Vec<ExtensionEntry>> {
    let manifest_path = extensions_manifest_path()?;
    let storage_root = extensions_storage_dir()?;
    deduplicate_and_cleanup_extensions_in(&manifest_path, &storage_root)
}

fn deduplicate_and_cleanup_extensions_in(
    manifest_path: &Path,
    storage_root: &Path,
) -> Result<Vec<ExtensionEntry>> {
    let mut raw_entries = load_extensions_from(manifest_path)?;
    for entry in &mut raw_entries {
        enrich_entry_metadata_if_missing_in(entry, storage_root);
    }
    let (deduped, removed) = deduplicate_extensions_with_root(&raw_entries, Some(storage_root));
    if !removed.is_empty() {
        #[cfg(debug_assertions)]
        eprintln!(
            "[myna::ext] deduplicated extensions.json: removed {} duplicate entry/entries",
            removed.len()
        );
        save_extensions_to(manifest_path, &deduped)?;
    }
    let cleaned_dirs = cleanup_duplicate_extension_dirs(&deduped, &removed, storage_root);
    if cleaned_dirs > 0 {
        #[cfg(debug_assertions)]
        eprintln!("[myna::ext] cleaned up {cleaned_dirs} duplicate unpacked extension folder(s)");
    }
    Ok(deduped)
}

/// Loads `%APPDATA%\MyBrowser\extensions.json` and automatically deduplicates & rewrites if needed.
pub fn load_extensions() -> Result<Vec<ExtensionEntry>> {
    let path = extensions_manifest_path()?;
    let storage_root = extensions_storage_dir().ok();
    let mut entries = load_extensions_from(&path)?;
    for entry in &mut entries {
        if let Some(root) = storage_root.as_deref() {
            enrich_entry_metadata_if_missing_in(entry, root);
        } else {
            enrich_entry_metadata_if_missing(entry);
        }
    }
    let (deduped, removed) = deduplicate_extensions_with_root(&entries, storage_root.as_deref());
    if !removed.is_empty() {
        #[cfg(debug_assertions)]
        eprintln!(
            "[myna::ext] load_extensions removed {} duplicate entry/entries and rewrote {}",
            removed.len(),
            path.display()
        );
        let _ = save_extensions_to(&path, &deduped);
    }
    Ok(deduped)
}

fn enrich_entry_metadata_if_missing(entry: &mut ExtensionEntry) {
    if let Ok(root) = extensions_storage_dir() {
        enrich_entry_metadata_if_missing_in(entry, &root);
    }
}

fn enrich_entry_metadata_if_missing_in(entry: &mut ExtensionEntry, storage_root: &Path) {
    if entry.has_popup
        || entry.has_options
        || entry.popup_path.is_some()
        || entry.options_path.is_some()
    {
        return;
    }
    let dir = if Path::new(&entry.path).is_absolute() {
        PathBuf::from(&entry.path)
    } else if let Some(parent) = storage_root.parent() {
        parent.join(&entry.path)
    } else {
        return;
    };
    if let Ok(meta) = read_chrome_manifest_meta(&dir) {
        entry.has_popup = meta.has_popup;
        entry.has_options = meta.has_options;
        entry.popup_path = meta.popup_path;
        entry.options_path = meta.options_path;
    }
}

fn load_extensions_from(path: &Path) -> Result<Vec<ExtensionEntry>> {
    match fs::read_to_string(path) {
        Ok(contents) => {
            let clean = contents.trim_start_matches('\u{FEFF}');
            serde_json::from_str(clean).with_context(|| {
                format!("Failed to parse extensions manifest at {}", path.display())
            })
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => {
            Err(err).with_context(|| format!("Failed to read extensions at {}", path.display()))
        }
    }
}

/// Persists deduplicated extensions metadata to `%APPDATA%\MyBrowser\extensions.json`.
pub fn save_extensions(entries: &[ExtensionEntry]) -> Result<()> {
    let path = extensions_manifest_path()?;
    let (deduped, _) = deduplicate_extensions(entries);
    save_extensions_to(&path, &deduped)
}

fn save_extensions_to(path: &Path, entries: &[ExtensionEntry]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!("Failed to create extensions directory {}", parent.display())
        })?;
    }
    let json =
        serde_json::to_string_pretty(entries).context("Failed to serialize extensions manifest")?;
    fs::write(path, format!("{json}\n"))
        .with_context(|| format!("Failed to write extensions manifest at {}", path.display()))?;
    Ok(())
}

fn find_duplicate_install_target(
    existing: &[ExtensionEntry],
    meta: &ManifestMeta,
    source_dir: Option<&Path>,
    storage_root: &Path,
) -> Option<ExtensionEntry> {
    let target_nv = normalized_name_version_key(&meta.name, &meta.version);
    let source_canon = source_dir
        .and_then(|d| fs::canonicalize(d).ok())
        .map(|p| p.to_string_lossy().to_ascii_lowercase());
    existing
        .iter()
        .find(|e| {
            let same_nv = normalized_name_version_key(&e.name, &e.version) == target_nv;
            let same_path = source_canon
                .as_deref()
                .is_some_and(|src| src == normalized_entry_path_key(e, Some(storage_root)));
            same_nv || same_path
        })
        .cloned()
}

/// Copies an unpacked Chrome extension folder into `%LOCALAPPDATA%\MyBrowser\WebView2\Extensions\`,
/// rejecting duplicates already registered in `%APPDATA%\MyBrowser\extensions.json`.
pub fn install_from_folder(source_dir: &Path) -> Result<ExtensionEntry> {
    let storage_root = extensions_storage_dir()?;
    let existing = load_extensions().unwrap_or_default();
    install_from_folder_into_checked(source_dir, &storage_root, &existing)
}

#[allow(dead_code)]
fn install_from_folder_into(source_dir: &Path, storage_root: &Path) -> Result<ExtensionEntry> {
    install_from_folder_into_checked(source_dir, storage_root, &[])
}

fn install_from_folder_into_checked(
    source_dir: &Path,
    storage_root: &Path,
    existing: &[ExtensionEntry],
) -> Result<ExtensionEntry> {
    if !source_dir.is_dir() {
        bail!("Selected path is not a folder: {}", source_dir.display());
    }
    let meta = read_chrome_manifest_meta(source_dir)?;
    if let Some(dup) =
        find_duplicate_install_target(existing, &meta, Some(source_dir), storage_root)
    {
        #[cfg(debug_assertions)]
        eprintln!(
            "[myna::ext] skipping duplicate folder install for {} v{} (existing id={})",
            dup.name, dup.version, dup.id
        );
        bail!("'{}' (v{}) is already installed.", dup.name, dup.version);
    }
    fs::create_dir_all(storage_root).with_context(|| {
        format!(
            "Failed to create extension storage {}",
            storage_root.display()
        )
    })?;

    let (slug, dest_dir) = allocate_unique_dir(storage_root, &meta.name)?;
    if let Err(err) = copy_dir_recursive(source_dir, &dest_dir) {
        let _ = fs::remove_dir_all(&dest_dir);
        return Err(err);
    }

    Ok(ExtensionEntry {
        id: slug.clone(),
        name: meta.name,
        version: meta.version,
        enabled: true,
        pinned: false,
        has_popup: meta.has_popup,
        has_options: meta.has_options,
        popup_path: meta.popup_path,
        options_path: meta.options_path,
        path: format!("Extensions/{slug}/"),
    })
}

/// Unpacks a `.crx` (CRX3 or CRX2) file into `%LOCALAPPDATA%\MyBrowser\WebView2\Extensions\`,
/// rejecting duplicates already registered in `%APPDATA%\MyBrowser\extensions.json`.
pub fn install_from_crx(crx_path: &Path) -> Result<ExtensionEntry> {
    let storage_root = extensions_storage_dir()?;
    let existing = load_extensions().unwrap_or_default();
    install_from_crx_into_checked(crx_path, &storage_root, &existing)
}

#[allow(dead_code)]
fn install_from_crx_into(crx_path: &Path, storage_root: &Path) -> Result<ExtensionEntry> {
    install_from_crx_into_checked(crx_path, storage_root, &[])
}

fn install_from_crx_into_checked(
    crx_path: &Path,
    storage_root: &Path,
    existing: &[ExtensionEntry],
) -> Result<ExtensionEntry> {
    let bytes =
        fs::read(crx_path).with_context(|| format!("Failed to read {}", crx_path.display()))?;
    let zip_payload = extract_crx_zip_payload(&bytes)?;

    fs::create_dir_all(storage_root).with_context(|| {
        format!(
            "Failed to create extension storage {}",
            storage_root.display()
        )
    })?;

    let staging_name = format!(".staging-{}", std::process::id());
    let staging_dir = storage_root.join(&staging_name);
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(&staging_dir)?;

    if let Err(err) = extract_zip(zip_payload, &staging_dir) {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err);
    }

    let meta = match read_chrome_manifest_meta(&staging_dir) {
        Ok(meta) => meta,
        Err(err) => {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err);
        }
    };

    if let Some(dup) = find_duplicate_install_target(existing, &meta, None, storage_root) {
        let _ = fs::remove_dir_all(&staging_dir);
        #[cfg(debug_assertions)]
        eprintln!(
            "[myna::ext] skipping duplicate CRX install for {} v{} (existing id={})",
            dup.name, dup.version, dup.id
        );
        bail!("'{}' (v{}) is already installed.", dup.name, dup.version);
    }

    let (slug, final_dir) = allocate_unique_dir(storage_root, &meta.name)?;
    if let Err(err) = fs::rename(&staging_dir, &final_dir) {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err).context("Failed to finalize unpacked extension directory");
    }

    Ok(ExtensionEntry {
        id: slug.clone(),
        name: meta.name,
        version: meta.version,
        enabled: true,
        pinned: false,
        has_popup: meta.has_popup,
        has_options: meta.has_options,
        popup_path: meta.popup_path,
        options_path: meta.options_path,
        path: format!("Extensions/{slug}/"),
    })
}

/// Removes an installed extension's unpacked folder inside `%LOCALAPPDATA%\MyBrowser\WebView2\Extensions\`.
pub fn remove_extension_files(entry: &ExtensionEntry) -> Result<()> {
    let storage_root = extensions_storage_dir()?;
    let target = resolve_extension_dir(entry)?;
    remove_extension_dir_safe(&target, &storage_root)
}

fn remove_extension_dir_safe(target: &Path, storage_root: &Path) -> Result<()> {
    if !target.exists() {
        return Ok(());
    }
    let canon_root = fs::canonicalize(storage_root).unwrap_or_else(|_| storage_root.to_path_buf());
    let canon_target = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    if canon_target.starts_with(&canon_root) && canon_target != canon_root {
        fs::remove_dir_all(&canon_target).with_context(|| {
            format!(
                "Failed to remove extension folder {}",
                canon_target.display()
            )
        })?;
    }
    Ok(())
}

struct ManifestMeta {
    name: String,
    version: String,
    has_popup: bool,
    popup_path: Option<String>,
    has_options: bool,
    options_path: Option<String>,
}

fn read_chrome_manifest_meta(ext_dir: &Path) -> Result<ManifestMeta> {
    let manifest_path = ext_dir.join("manifest.json");
    let raw = fs::read_to_string(&manifest_path)
        .with_context(|| format!("Extension is missing {}", manifest_path.display()))?;
    let val: serde_json::Value = serde_json::from_str(&raw)
        .with_context(|| format!("Invalid JSON in {}", manifest_path.display()))?;

    let raw_name = val
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Extension");

    let name = resolve_localized_name(ext_dir, raw_name);
    let version = val
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("1.0.0")
        .to_string();

    let popup_path = val
        .get("action")
        .and_then(|v| v.get("default_popup"))
        .or_else(|| {
            val.get("browser_action")
                .and_then(|v| v.get("default_popup"))
        })
        .or_else(|| val.get("page_action").and_then(|v| v.get("default_popup")))
        .and_then(|v| v.as_str())
        .and_then(normalize_manifest_rel_path);

    let options_path = val
        .get("options_page")
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("options_ui")
                .and_then(|v| v.get("page"))
                .and_then(|v| v.as_str())
        })
        .and_then(normalize_manifest_rel_path);

    Ok(ManifestMeta {
        name,
        version,
        has_popup: popup_path.is_some(),
        popup_path,
        has_options: options_path.is_some(),
        options_path,
    })
}

fn normalize_manifest_rel_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches(['/', '\\']);
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.replace('\\', "/"))
    }
}

/// Resolves the best PNG icon (`<= 48px` largest first) declared in `manifest.json`.
pub fn resolve_extension_icon_path(entry: &ExtensionEntry) -> Option<PathBuf> {
    let ext_dir = resolve_extension_dir(entry).ok()?;
    resolve_icon_in_dir(&ext_dir)
}

fn resolve_icon_in_dir(ext_dir: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(ext_dir.join("manifest.json")).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let icons = val.get("icons")?.as_object()?;

    let mut candidates: Vec<(u32, String)> = icons
        .iter()
        .filter_map(|(k, v)| {
            let size = k.trim().parse::<u32>().ok()?;
            let rel = normalize_manifest_rel_path(v.as_str()?)?;
            if !rel.to_ascii_lowercase().ends_with(".png") {
                return None;
            }
            Some((size, rel))
        })
        .collect();

    // Pick the largest icon <= 48px first.
    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (size, rel) in &candidates {
        if *size <= 48 {
            if let Some(path) = join_safe_relative(ext_dir, rel) {
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn join_safe_relative(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

/// Builds the `chrome-extension://` launch URL (or folder fallback) when clicking a pinned extension.
pub fn resolve_launch_target(entry: &ExtensionEntry) -> Option<ExtensionLaunchTarget> {
    if entry.has_popup {
        if let Some(popup) = entry
            .popup_path
            .as_deref()
            .and_then(normalize_manifest_rel_path)
        {
            return Some(ExtensionLaunchTarget::Url(format!(
                "chrome-extension://{}/{}",
                entry.id, popup
            )));
        }
    }
    if entry.has_options {
        if let Some(opts) = entry
            .options_path
            .as_deref()
            .and_then(normalize_manifest_rel_path)
        {
            return Some(ExtensionLaunchTarget::Url(format!(
                "chrome-extension://{}/{}",
                entry.id, opts
            )));
        }
    }
    resolve_extension_dir(entry)
        .ok()
        .map(ExtensionLaunchTarget::Folder)
}

pub fn resolve_popup_url(entry: &ExtensionEntry) -> Option<String> {
    if !entry.has_popup {
        return None;
    }
    let popup = entry
        .popup_path
        .as_deref()
        .and_then(normalize_manifest_rel_path)?;
    Some(format!("chrome-extension://{}/{}", entry.id, popup))
}

pub fn resolve_options_url(entry: &ExtensionEntry) -> Option<String> {
    if !entry.has_options {
        return None;
    }
    let opts = entry
        .options_path
        .as_deref()
        .and_then(normalize_manifest_rel_path)?;
    Some(format!("chrome-extension://{}/{}", entry.id, opts))
}

fn resolve_localized_name(ext_dir: &Path, raw_name: &str) -> String {
    if let Some(key) = raw_name
        .strip_prefix("__MSG_")
        .and_then(|s| s.strip_suffix("__"))
    {
        for locale in ["en", "en_US", "en_GB"] {
            let msg_path = ext_dir.join("_locales").join(locale).join("messages.json");
            if let Ok(content) = fs::read_to_string(msg_path) {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&content) {
                    if let Some(obj) = json.as_object() {
                        if let Some(found) = obj.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
                            if let Some(msg) = found.1.get("message").and_then(|m| m.as_str()) {
                                let trimmed = msg.trim();
                                if !trimmed.is_empty() {
                                    return trimmed.to_string();
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    raw_name.to_string()
}

fn allocate_unique_dir(storage_root: &Path, name: &str) -> Result<(String, PathBuf)> {
    let base = slugify(name);
    let candidate = storage_root.join(&base);
    if !candidate.exists() {
        return Ok((base, candidate));
    }
    for i in 1..1000u32 {
        let slug = format!("{base}-{i}");
        let path = storage_root.join(&slug);
        if !path.exists() {
            return Ok((slug, path));
        }
    }
    bail!("Could not allocate a unique folder name for extension '{name}'");
}

fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "extension".to_string()
    } else {
        trimmed
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).with_context(|| format!("Failed to create {}", dst.display()))?;
    for entry in fs::read_dir(src).with_context(|| format!("Failed to read {}", src.display()))? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target)
                .with_context(|| format!("Failed to copy to {}", target.display()))?;
        }
    }
    Ok(())
}

/// Extracts the ZIP payload from CRX3 (`Cr24` v3) or CRX2 (`Cr24` v2) bytes.
pub fn extract_crx_zip_payload(data: &[u8]) -> Result<&[u8]> {
    if data.len() < 12 || &data[0..4] != b"Cr24" {
        bail!("Invalid CRX file: missing Cr24 header");
    }
    let version = read_u32_le(data, 4)?;
    match version {
        3 => {
            let header_len = read_u32_le(data, 8)? as usize;
            let zip_start = 12usize
                .checked_add(header_len)
                .ok_or_else(|| anyhow!("CRX3 header length overflow"))?;
            if zip_start >= data.len() {
                bail!("Truncated CRX3 archive");
            }
            Ok(&data[zip_start..])
        }
        2 => {
            if data.len() < 16 {
                bail!("Truncated CRX2 header");
            }
            let pubkey_len = read_u32_le(data, 8)? as usize;
            let sig_len = read_u32_le(data, 12)? as usize;
            let zip_start = 16usize
                .checked_add(pubkey_len)
                .and_then(|v| v.checked_add(sig_len))
                .ok_or_else(|| anyhow!("CRX2 header length overflow"))?;
            if zip_start >= data.len() {
                bail!("Truncated CRX2 archive");
            }
            Ok(&data[zip_start..])
        }
        other => bail!("Unsupported CRX format version {other}"),
    }
}

/// Extracts a ZIP archive (supports Stored method 0 and Deflate method 8) into `dest_dir`.
pub fn extract_zip(zip: &[u8], dest_dir: &Path) -> Result<()> {
    let eocd_pos = find_eocd(zip)?;
    let cd_count = read_u16_le(zip, eocd_pos + 10)? as usize;
    let cd_offset = read_u32_le(zip, eocd_pos + 16)? as usize;

    let mut pos = cd_offset;
    for _ in 0..cd_count {
        if pos + 46 > zip.len() || &zip[pos..pos + 4] != b"PK\x01\x02" {
            bail!("Invalid ZIP central directory entry");
        }
        let method = read_u16_le(zip, pos + 10)?;
        let comp_size = read_u32_le(zip, pos + 20)? as usize;
        let uncomp_size = read_u32_le(zip, pos + 24)? as usize;
        let name_len = read_u16_le(zip, pos + 28)? as usize;
        let extra_len = read_u16_le(zip, pos + 30)? as usize;
        let comment_len = read_u16_le(zip, pos + 32)? as usize;
        let local_offset = read_u32_le(zip, pos + 42)? as usize;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        if name_end + extra_len + comment_len > zip.len() {
            bail!("Truncated ZIP central directory filename");
        }
        let raw_name = std::str::from_utf8(&zip[name_start..name_end])
            .context("Non-UTF8 path inside extension archive")?;
        pos = name_end + extra_len + comment_len;

        let rel_path = sanitize_zip_rel_path(raw_name)?;
        if raw_name.ends_with('/') || raw_name.ends_with('\\') {
            if let Some(p) = rel_path {
                fs::create_dir_all(dest_dir.join(p))?;
            }
            continue;
        }
        let Some(rel_path) = rel_path else {
            continue;
        };

        if local_offset + 30 > zip.len() || &zip[local_offset..local_offset + 4] != b"PK\x03\x04" {
            bail!("Invalid ZIP local file header");
        }
        let l_name_len = read_u16_le(zip, local_offset + 26)? as usize;
        let l_extra_len = read_u16_le(zip, local_offset + 28)? as usize;
        let data_start = local_offset + 30 + l_name_len + l_extra_len;
        let data_end = data_start
            .checked_add(comp_size)
            .ok_or_else(|| anyhow!("ZIP entry size overflow"))?;
        if data_end > zip.len() {
            bail!("Truncated ZIP entry data for {raw_name}");
        }
        let compressed = &zip[data_start..data_end];

        let out_bytes: Vec<u8> = match method {
            0 => compressed.to_vec(),
            8 => inflate_raw(compressed, uncomp_size)?,
            other => bail!("Unsupported ZIP compression method {other} for {raw_name}"),
        };

        let out_path = dest_dir.join(rel_path);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut f = fs::File::create(&out_path)?;
        f.write_all(&out_bytes)?;
    }
    Ok(())
}

fn find_eocd(zip: &[u8]) -> Result<usize> {
    if zip.len() < 22 {
        bail!("ZIP archive too small");
    }
    let min_pos = zip.len().saturating_sub(22 + 65_535);
    for pos in (min_pos..=zip.len() - 22).rev() {
        if &zip[pos..pos + 4] == b"PK\x05\x06" {
            let comment_len = read_u16_le(zip, pos + 20)? as usize;
            if pos + 22 + comment_len == zip.len() {
                return Ok(pos);
            }
        }
    }
    bail!("ZIP End of Central Directory record not found")
}

fn sanitize_zip_rel_path(raw: &str) -> Result<Option<PathBuf>> {
    let mut clean = PathBuf::new();
    for seg in raw.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." || seg.contains(':') {
            bail!("Unsafe path '{raw}' inside extension archive");
        }
        let p = Path::new(seg);
        if matches!(p.components().next(), Some(Component::Normal(_))) {
            clean.push(seg);
        } else {
            bail!("Invalid path component '{seg}' inside extension archive");
        }
    }
    if clean.as_os_str().is_empty() {
        Ok(None)
    } else {
        Ok(Some(clean))
    }
}

fn read_u16_le(buf: &[u8], off: usize) -> Result<u16> {
    let slice = buf
        .get(off..off + 2)
        .ok_or_else(|| anyhow!("Unexpected EOF reading u16"))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Result<u32> {
    let slice = buf
        .get(off..off + 4)
        .ok_or_else(|| anyhow!("Unexpected EOF reading u32"))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

// --- Pure-Rust RFC 1951 Deflate (Inflate) Decoder ---

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_cnt: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_cnt: 0,
        }
    }

    fn ensure(&mut self, n: u8) -> Result<()> {
        while self.bit_cnt < n {
            if self.byte_pos >= self.data.len() {
                bail!("Unexpected end of deflate stream");
            }
            self.bit_buf |= u64::from(self.data[self.byte_pos]) << self.bit_cnt;
            self.byte_pos += 1;
            self.bit_cnt += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u8) -> Result<u32> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure(n)?;
        let mask = (1u64 << n) - 1;
        let val = (self.bit_buf & mask) as u32;
        self.bit_buf >>= n;
        self.bit_cnt -= n;
        Ok(val)
    }

    fn align_to_byte(&mut self) {
        let rem = self.bit_cnt % 8;
        if rem > 0 {
            self.bit_buf >>= rem;
            self.bit_cnt -= rem;
        }
    }

    fn read_u16_aligned(&mut self) -> Result<u16> {
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }

    fn read_exact_aligned(&mut self, len: usize, out: &mut Vec<u8>) -> Result<()> {
        self.align_to_byte();
        let buffered_bytes = (self.bit_cnt / 8) as usize;
        let mut remaining = len;
        for _ in 0..buffered_bytes.min(remaining) {
            out.push((self.bit_buf & 0xFF) as u8);
            self.bit_buf >>= 8;
            self.bit_cnt -= 8;
            remaining -= 1;
        }
        if remaining > 0 {
            let end = self
                .byte_pos
                .checked_add(remaining)
                .ok_or_else(|| anyhow!("Deflate stored block overflow"))?;
            if end > self.data.len() {
                bail!("Truncated deflate stored block");
            }
            out.extend_from_slice(&self.data[self.byte_pos..end]);
            self.byte_pos = end;
        }
        Ok(())
    }
}

struct HuffTable {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTable {
    fn from_lengths(lengths: &[u8]) -> Result<Self> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len as usize >= 16 {
                bail!("Invalid Huffman code length {len}");
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }
        let mut offsets = [0u16; 16];
        let mut sum = 0u16;
        for bits in 1..=15 {
            offsets[bits] = sum;
            sum = sum
                .checked_add(counts[bits])
                .ok_or_else(|| anyhow!("Huffman offset overflow"))?;
        }
        let mut symbols = vec![0u16; sum as usize];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[len as usize] as usize;
                offsets[len as usize] += 1;
                symbols[idx] = sym as u16;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for len in 1..=15 {
            code |= reader.read_bits(1)? as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                return self
                    .symbols
                    .get((index + (code - first)) as usize)
                    .copied()
                    .ok_or_else(|| anyhow!("Invalid Huffman symbol index"));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        bail!("Invalid Huffman code in deflate stream")
    }
}

fn inflate_raw(input: &[u8], expected_size: usize) -> Result<Vec<u8>> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    let mut out = Vec::with_capacity(expected_size);
    let mut reader = BitReader::new(input);

    loop {
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                reader.align_to_byte();
                let len = reader.read_u16_aligned()?;
                let nlen = reader.read_u16_aligned()?;
                if len != !nlen {
                    bail!("Corrupt stored deflate block length");
                }
                reader.read_exact_aligned(len as usize, &mut out)?;
            }
            1 | 2 => {
                let (lit_table, dist_table) = if btype == 1 {
                    let mut lit_lens = vec![0u8; 288];
                    lit_lens[0..=143].fill(8);
                    lit_lens[144..=255].fill(9);
                    lit_lens[256..=279].fill(7);
                    lit_lens[280..=287].fill(8);
                    let dist_lens = vec![5u8; 32];
                    (
                        HuffTable::from_lengths(&lit_lens)?,
                        HuffTable::from_lengths(&dist_lens)?,
                    )
                } else {
                    let hlit = reader.read_bits(5)? as usize + 257;
                    let hdist = reader.read_bits(5)? as usize + 1;
                    let hclen = reader.read_bits(4)? as usize + 4;
                    let mut cl_lens = [0u8; 19];
                    for i in 0..hclen {
                        cl_lens[CL_ORDER[i]] = reader.read_bits(3)? as u8;
                    }
                    let cl_table = HuffTable::from_lengths(&cl_lens)?;
                    let total = hlit + hdist;
                    let mut lens = Vec::with_capacity(total);
                    while lens.len() < total {
                        let sym = cl_table.decode(&mut reader)?;
                        match sym {
                            0..=15 => lens.push(sym as u8),
                            16 => {
                                let prev = *lens
                                    .last()
                                    .ok_or_else(|| anyhow!("Invalid deflate repeat code 16"))?;
                                let rep = reader.read_bits(2)? as usize + 3;
                                lens.resize(lens.len() + rep, prev);
                            }
                            17 => {
                                let rep = reader.read_bits(3)? as usize + 3;
                                lens.resize(lens.len() + rep, 0);
                            }
                            18 => {
                                let rep = reader.read_bits(7)? as usize + 11;
                                lens.resize(lens.len() + rep, 0);
                            }
                            _ => bail!("Invalid code-length symbol {sym}"),
                        }
                    }
                    if lens.len() != total {
                        bail!("Deflate Huffman length table overrun");
                    }
                    (
                        HuffTable::from_lengths(&lens[..hlit])?,
                        HuffTable::from_lengths(&lens[hlit..])?,
                    )
                };

                loop {
                    let sym = lit_table.decode(&mut reader)?;
                    if sym < 256 {
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let len_idx = (sym as usize).saturating_sub(257);
                        if len_idx >= LEN_BASE.len() {
                            bail!("Invalid deflate length symbol {sym}");
                        }
                        let length = usize::from(LEN_BASE[len_idx])
                            + reader.read_bits(LEN_EXTRA[len_idx])? as usize;
                        let dist_sym = dist_table.decode(&mut reader)? as usize;
                        if dist_sym >= DIST_BASE.len() {
                            bail!("Invalid deflate distance symbol {dist_sym}");
                        }
                        let dist = usize::from(DIST_BASE[dist_sym])
                            + reader.read_bits(DIST_EXTRA[dist_sym])? as usize;
                        if dist == 0 || dist > out.len() {
                            bail!("Invalid deflate back-reference distance {dist}");
                        }
                        for _ in 0..length {
                            let b = out[out.len() - dist];
                            out.push(b);
                        }
                    }
                }
            }
            _ => bail!("Reserved deflate block type 3"),
        }
        if bfinal != 0 {
            break;
        }
    }

    Ok(out)
}

/// Helper to merge refreshed WebView2 IDs into `entries` while keeping existing metadata.
pub fn apply_synced_id(entries: &mut [ExtensionEntry], index: usize, wv2_id: &str, wv2_name: &str) {
    if let Some(entry) = entries.get_mut(index) {
        if !wv2_id.is_empty() && entry.id != wv2_id {
            #[cfg(debug_assertions)]
            if entry.id.len() == 32 && entry.id.chars().all(|c| c.is_ascii_lowercase()) {
                eprintln!(
                    "[myna::ext] warning: WebView2 ID changed for '{}' ({} -> {})",
                    entry.name, entry.id, wv2_id
                );
            }
            entry.id = wv2_id.to_string();
        }
        if !wv2_name.is_empty() && entry.name.starts_with("__MSG_") {
            entry.name = wv2_name.to_string();
        }
    }
}

/// Builds a map from normalized folder/ID keys to manifest entries for lookups.
#[allow(dead_code)]
pub fn index_by_id(entries: &[ExtensionEntry]) -> HashMap<String, usize> {
    entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn build_test_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for &(name, data) in files {
            let local_off = out.len() as u32;
            let c = crc32(data);
            let name_bytes = name.as_bytes();
            let nlen = name_bytes.len() as u16;
            let sz = data.len() as u32;

            // Local file header (method 0 stored)
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&c.to_le_bytes());
            out.extend_from_slice(&sz.to_le_bytes());
            out.extend_from_slice(&sz.to_le_bytes());
            out.extend_from_slice(&nlen.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            // Central directory entry
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&c.to_le_bytes());
            cd.extend_from_slice(&sz.to_le_bytes());
            cd.extend_from_slice(&sz.to_le_bytes());
            cd.extend_from_slice(&nlen.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }

        let cd_off = out.len() as u32;
        let cd_sz = cd.len() as u32;
        let count = files.len() as u16;
        out.extend_from_slice(&cd);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_sz.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn crx3_payload_extracts_and_rejects_bad_magic() {
        let zip = build_test_zip(&[("manifest.json", br#"{"name":"TestExt","version":"1.2.3"}"#)]);
        let mut crx = Vec::new();
        crx.extend_from_slice(b"Cr24");
        crx.extend_from_slice(&3u32.to_le_bytes());
        crx.extend_from_slice(&4u32.to_le_bytes());
        crx.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);
        crx.extend_from_slice(&zip);

        let payload = extract_crx_zip_payload(&crx).expect("valid crx3");
        assert_eq!(payload, zip.as_slice());
        assert!(extract_crx_zip_payload(b"BAD!12345678").is_err());
    }

    #[test]
    fn inflate_decodes_stored_and_fixed_huffman_streams() {
        // BTYPE=0 stored block for "Hi!"
        let stored = [0x01, 0x03, 0x00, 0xFC, 0xFF, b'H', b'i', b'!'];
        assert_eq!(inflate_raw(&stored, 3).expect("stored"), b"Hi!");

        // BTYPE=1 fixed Huffman compressed "Hello" (verbatim RFC 1951 encoding)
        // Literal bytes with 8-bit fixed codes reversed MSB->LSB:
        // 'H'=72 (+48=120 -> 01111000 rev=00011110), 'e'=101 (+48=149 -> 10010101 rev=10101001),
        // 'l'=108 (+48=156 -> 10011100 rev=00111001), 'o'=111 (+48=159 -> 10011111 rev=11111001),
        // EOB=256 (7-bit 0000000)
        // Bitstream (LSB first): 1 (bfinal) | 01 (btype=1) | 8-bit 'H' | 'e' | 'l' | 'l' | 'o' | 7-bit EOB
        let mut bits: Vec<u8> = vec![1, 1, 0]; // 1, 01 LSB-first = 1, 1, 0
        for &b in b"Hello" {
            let code = u16::from(b) + 48;
            for shift in (0..8).rev() {
                bits.push(((code >> shift) & 1) as u8);
            }
        }
        bits.extend_from_slice(&[0; 7]);
        let mut bytes = vec![0u8; bits.len().div_ceil(8)];
        for (i, bit) in bits.into_iter().enumerate() {
            if bit != 0 {
                bytes[i / 8] |= 1 << (i % 8);
            }
        }
        assert_eq!(inflate_raw(&bytes, 5).expect("fixed"), b"Hello");
    }

    #[test]
    fn install_crx_and_folder_unpacks_and_rejects_zip_slip() {
        let base = std::env::temp_dir().join(format!("myna_ext_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let storage = base.join("Extensions");
        fs::create_dir_all(&storage).expect("mkdir");

        // Reject Zip-Slip
        let evil_zip = build_test_zip(&[("../evil.txt", b"bad")]);
        assert!(extract_zip(&evil_zip, &storage).is_err());

        // Install valid CRX3
        let good_zip = build_test_zip(&[(
            "manifest.json",
            br#"{"manifest_version":3,"name":"My Candy Ext","version":"2.1.0"}"#,
        )]);
        let mut crx = Vec::new();
        crx.extend_from_slice(b"Cr24");
        crx.extend_from_slice(&3u32.to_le_bytes());
        crx.extend_from_slice(&0u32.to_le_bytes());
        crx.extend_from_slice(&good_zip);
        let crx_file = base.join("candy.crx");
        fs::write(&crx_file, crx).expect("write crx");

        let entry = install_from_crx_into(&crx_file, &storage).expect("install crx");
        assert_eq!(entry.name, "My Candy Ext");
        assert_eq!(entry.version, "2.1.0");
        assert_eq!(entry.path, "Extensions/my-candy-ext/");
        assert!(storage.join("my-candy-ext").join("manifest.json").is_file());

        // Save/load roundtrip
        let manifest_json = base.join("extensions.json");
        save_extensions_to(&manifest_json, std::slice::from_ref(&entry)).expect("save");
        let loaded = load_extensions_from(&manifest_json).expect("load");
        assert_eq!(loaded, vec![entry.clone()]);

        // Remove unpacked dir safely
        remove_extension_dir_safe(&storage.join("my-candy-ext"), &storage).expect("remove");
        assert!(!storage.join("my-candy-ext").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn manifest_g3_fields_icon_selection_and_launch_target() {
        let base = std::env::temp_dir().join(format!("myna_ext_g3_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let storage = base.join("Extensions");
        let ext_src = base.join("src_ext");
        fs::create_dir_all(ext_src.join("icons")).expect("mkdir icons");
        fs::write(ext_src.join("icons").join("16.png"), b"png16").expect("16");
        fs::write(ext_src.join("icons").join("48.png"), b"png48").expect("48");
        fs::write(ext_src.join("icons").join("128.png"), b"png128").expect("128");
        fs::write(
            ext_src.join("manifest.json"),
            br#"{
                "manifest_version": 3,
                "name": "Pin Demo",
                "version": "1.5.0",
                "action": { "default_popup": "/popup.html" },
                "options_ui": { "page": "options.html" },
                "icons": { "16": "icons/16.png", "48": "icons/48.png", "128": "icons/128.png" }
            }"#,
        )
        .expect("manifest");

        let entry = install_from_folder_into(&ext_src, &storage).expect("install");
        assert!(!entry.pinned);
        assert!(entry.has_popup);
        assert!(entry.has_options);
        assert_eq!(entry.popup_path.as_deref(), Some("popup.html"));
        assert_eq!(entry.options_path.as_deref(), Some("options.html"));

        let installed_dir = storage.join("pin-demo");
        let chosen_icon = resolve_icon_in_dir(&installed_dir).expect("icon");
        assert_eq!(
            chosen_icon.file_name().and_then(|n| n.to_str()),
            Some("48.png")
        );

        assert_eq!(
            resolve_launch_target(&entry),
            Some(ExtensionLaunchTarget::Url(
                "chrome-extension://pin-demo/popup.html".to_string()
            ))
        );

        // Backwards compatibility with pre-G.3 extensions.json lacking pinned/has_popup fields.
        let legacy_json = r#"[{"id":"abcdef","name":"Legacy","version":"0.1","enabled":true,"path":"Extensions/legacy/"}]"#;
        let legacy: Vec<ExtensionEntry> = serde_json::from_str(legacy_json).expect("legacy");
        assert!(!legacy[0].pinned);
        assert!(!legacy[0].has_popup);
        assert!(!legacy[0].has_options);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn deduplicates_entries_cleans_duplicate_folders_and_blocks_reinstall() {
        let base = std::env::temp_dir().join(format!("myna_ext_g5_dedup_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let storage = base.join("Extensions");
        let ext_a = storage.join("meta-business");
        let ext_b = storage.join("meta-business-1");
        fs::create_dir_all(&ext_a).expect("mkdir a");
        fs::create_dir_all(&ext_b).expect("mkdir b");
        let manifest_json_body =
            br#"{"manifest_version":3,"name":"Meta Business Suite","version":"1.0.0"}"#;
        fs::write(ext_a.join("manifest.json"), manifest_json_body).expect("write a");
        fs::write(ext_b.join("manifest.json"), manifest_json_body).expect("write b");

        let dup_entries = vec![
            ExtensionEntry {
                id: "wv2id_old".to_string(),
                name: "Meta Business Suite".to_string(),
                version: "1.0.0".to_string(),
                enabled: true,
                pinned: false,
                has_popup: false,
                has_options: false,
                popup_path: None,
                options_path: None,
                path: "Extensions/meta-business/".to_string(),
            },
            ExtensionEntry {
                id: "wv2id_pinned".to_string(),
                name: "Meta Business Suite".to_string(),
                version: "1.0.0".to_string(),
                enabled: true,
                pinned: true,
                has_popup: true,
                has_options: false,
                popup_path: Some("popup.html".to_string()),
                options_path: None,
                path: "Extensions/meta-business-1/".to_string(),
            },
        ];

        let manifest_file = base.join("extensions.json");
        save_extensions_to(&manifest_file, &dup_entries).expect("save dups");

        let cleaned =
            deduplicate_and_cleanup_extensions_in(&manifest_file, &storage).expect("dedup run");
        assert_eq!(cleaned.len(), 1);
        assert_eq!(cleaned[0].id, "wv2id_pinned");
        assert!(cleaned[0].pinned);
        assert!(!ext_a.exists());
        assert!(ext_b.exists());

        let persisted = load_extensions_from(&manifest_file).expect("reload");
        assert_eq!(persisted.len(), 1);

        // Blocking re-install of same extension folder & CRX
        let src_copy = base.join("reinstall_src");
        fs::create_dir_all(&src_copy).expect("mkdir src_copy");
        fs::write(src_copy.join("manifest.json"), manifest_json_body).expect("write src");
        assert!(install_from_folder_into_checked(&src_copy, &storage, &cleaned).is_err());

        let crx_zip = build_test_zip(&[("manifest.json", manifest_json_body)]);
        let mut crx = Vec::new();
        crx.extend_from_slice(b"Cr24");
        crx.extend_from_slice(&3u32.to_le_bytes());
        crx.extend_from_slice(&0u32.to_le_bytes());
        crx.extend_from_slice(&crx_zip);
        let crx_file = base.join("meta.crx");
        fs::write(&crx_file, crx).expect("write crx");
        assert!(install_from_crx_into_checked(&crx_file, &storage, &cleaned).is_err());

        let _ = fs::remove_dir_all(&base);
    }
}
