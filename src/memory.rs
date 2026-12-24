use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_VM_READ,
};

use crate::config::{MemoryLimitConfig, MemorySaverConfig};

pub const MEMORY_SAMPLE_INTERVAL: Duration = Duration::from_millis(2500);
pub const MEMORY_SAVER_CHECK_INTERVAL: Duration = Duration::from_secs(60);
pub const MAX_DISCARDS_PER_CYCLE: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabDiscardCandidate {
    pub id: u64,
    pub idle_secs: u64,
    pub is_active: bool,
    pub is_playing_audio: bool,
    pub is_discarded: bool,
}

/// Selects inactive tabs eligible for Memory Saver discarding, ordered longest-idle first
/// and capped at `max_per_cycle`. Respects aggressive audio mode and `hidden_grace_secs`.
pub fn select_tabs_to_discard(
    candidates: &[TabDiscardCandidate],
    saver: &MemorySaverConfig,
    is_private_window: bool,
    max_per_cycle: usize,
) -> Vec<u64> {
    if !saver.enabled || is_private_window || max_per_cycle == 0 {
        return Vec::new();
    }
    let threshold_secs = match (saver.timeout_minutes, saver.hidden_grace_secs) {
        (0, 0) => return Vec::new(),
        (0, grace) => u64::from(grace),
        (mins, 0) => u64::from(mins) * 60,
        (mins, grace) => (u64::from(mins) * 60).min(u64::from(grace)),
    };
    let mut eligible: Vec<&TabDiscardCandidate> = candidates
        .iter()
        .filter(|c| {
            !c.is_active
                && (saver.aggressive || !c.is_playing_audio)
                && !c.is_discarded
                && c.idle_secs > threshold_secs
        })
        .collect();
    eligible.sort_by_key(|c| std::cmp::Reverse(c.idle_secs));
    eligible
        .into_iter()
        .take(max_per_cycle)
        .map(|c| c.id)
        .collect()
}

/// Selects all non-active, non-discarded tabs eligible for immediate discard (either manual
/// button or Memory Limit auto-discard). Never discards tabs in InPrivate windows.
pub fn select_tabs_for_limit_discard(
    candidates: &[TabDiscardCandidate],
    total_mb: u64,
    limit: &MemoryLimitConfig,
    aggressive_audio: bool,
    is_private_window: bool,
    max_per_cycle: usize,
) -> (bool, Vec<u64>) {
    let over_limit = evaluate_memory_limit(total_mb, limit);
    if !over_limit || !limit.auto_discard || is_private_window || max_per_cycle == 0 {
        return (over_limit, Vec::new());
    }
    let mut eligible: Vec<&TabDiscardCandidate> = candidates
        .iter()
        .filter(|c| !c.is_active && (aggressive_audio || !c.is_playing_audio) && !c.is_discarded)
        .collect();
    eligible.sort_by_key(|c| std::cmp::Reverse(c.idle_secs));
    let ids = eligible
        .into_iter()
        .take(max_per_cycle)
        .map(|c| c.id)
        .collect();
    (true, ids)
}

/// Evaluates whether total working-set memory currently exceeds the configured memory cap.
pub fn evaluate_memory_limit(total_mb: u64, limit: &MemoryLimitConfig) -> bool {
    limit.enabled && total_mb > u64::from(limit.effective_limit_mb())
}

pub fn select_tabs_to_discard_now(
    candidates: &[TabDiscardCandidate],
    is_private_window: bool,
    aggressive_audio: bool,
) -> Vec<u64> {
    if is_private_window {
        return Vec::new();
    }
    candidates
        .iter()
        .filter(|c| !c.is_active && (aggressive_audio || !c.is_playing_audio) && !c.is_discarded)
        .map(|c| c.id)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildProcessMemory {
    pub pid: u32,
    pub parent_pid: u32,
    pub exe_name: String,
    pub working_set_bytes: u64,
    pub is_browser_host: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemorySnapshot {
    pub main_bytes: u64,
    pub webview_host_bytes: u64,
    pub webview_other_bytes: u64,
    pub child_processes: Vec<ChildProcessMemory>,
    pub total_bytes: u64,
}

impl MemorySnapshot {
    pub fn total_mb(&self) -> u64 {
        bytes_to_mb(self.total_bytes)
    }

    pub fn main_mb(&self) -> u64 {
        bytes_to_mb(self.main_bytes)
    }

    pub fn host_mb(&self) -> u64 {
        bytes_to_mb(self.webview_host_bytes)
    }

    pub fn renderer_mb(&self) -> u64 {
        bytes_to_mb(self.webview_other_bytes)
    }

    pub fn child_count(&self) -> usize {
        self.child_processes
            .iter()
            .filter(|p| !p.is_browser_host)
            .count()
    }

    pub fn format_pill_label(&self, over_limit: bool) -> String {
        if over_limit {
            format!("Myna · {} MB \u{26A0}", self.total_mb())
        } else {
            format!("Myna · {} MB", self.total_mb())
        }
    }
}

pub fn bytes_to_mb(bytes: u64) -> u64 {
    (bytes + 524_288) / 1_048_576
}

/// Samples working-set memory usage for the main `myna.exe` process and all active
/// WebView2 host/renderer/GPU descendant processes via Win32 PSAPI + ToolHelp.
pub fn collect_memory_snapshot(browser_pids: &[u32]) -> MemorySnapshot {
    let self_pid = unsafe { GetCurrentProcessId() };
    let main_bytes = query_working_set_self().unwrap_or(0);

    let entries = snapshot_process_entries();
    let descendant_pids = collect_webview_process_pids(self_pid, browser_pids, &entries);
    let host_set: HashSet<u32> = browser_pids.iter().copied().filter(|&p| p != 0).collect();

    let mut webview_host_bytes = 0u64;
    let mut webview_other_bytes = 0u64;
    let mut child_processes = Vec::new();

    for (pid, ppid, exe_name) in entries {
        if !descendant_pids.contains(&pid) {
            continue;
        }
        let ws = query_working_set_pid(pid).unwrap_or(0);
        let is_browser_host = host_set.contains(&pid);
        if is_browser_host {
            webview_host_bytes = webview_host_bytes.saturating_add(ws);
        } else {
            webview_other_bytes = webview_other_bytes.saturating_add(ws);
        }
        child_processes.push(ChildProcessMemory {
            pid,
            parent_pid: ppid,
            exe_name,
            working_set_bytes: ws,
            is_browser_host,
        });
    }

    child_processes.sort_by_key(|a| std::cmp::Reverse(a.working_set_bytes));
    let total_bytes = main_bytes
        .saturating_add(webview_host_bytes)
        .saturating_add(webview_other_bytes);

    MemorySnapshot {
        main_bytes,
        webview_host_bytes,
        webview_other_bytes,
        child_processes,
        total_bytes,
    }
}

fn collect_webview_process_pids(
    self_pid: u32,
    browser_pids: &[u32],
    entries: &[(u32, u32, String)],
) -> HashSet<u32> {
    let mut children_by_parent: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut queue = VecDeque::new();
    let mut seen = HashSet::new();

    for &(pid, ppid, ref name) in entries {
        children_by_parent.entry(ppid).or_default().push(pid);
        if ppid == self_pid && name.eq_ignore_ascii_case("msedgewebview2.exe") && seen.insert(pid) {
            queue.push_back(pid);
        }
    }

    for &bpid in browser_pids {
        if bpid != 0 && bpid != self_pid && seen.insert(bpid) {
            queue.push_back(bpid);
        }
    }

    while let Some(pid) = queue.pop_front() {
        if let Some(children) = children_by_parent.get(&pid) {
            for &child in children {
                if child != self_pid && seen.insert(child) {
                    queue.push_back(child);
                }
            }
        }
    }

    seen
}

fn snapshot_process_entries() -> Vec<(u32, u32, String)> {
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let _guard = HandleCloser(snap);

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if unsafe { Process32FirstW(snap, &mut entry) }.is_err() {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(256);
    loop {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
        out.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
        if unsafe { Process32NextW(snap, &mut entry) }.is_err() {
            break;
        }
    }
    out
}

fn query_working_set_self() -> Option<u64> {
    let handle = unsafe { GetCurrentProcess() };
    query_working_set_handle(handle)
}

fn query_working_set_pid(pid: u32) -> Option<u64> {
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
            false,
            pid,
        )
    }
    .or_else(|_| unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    .ok()?;
    let _guard = HandleCloser(handle);
    query_working_set_handle(handle)
}

fn query_working_set_handle(handle: HANDLE) -> Option<u64> {
    let mut pmc = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    unsafe { GetProcessMemoryInfo(handle, &mut pmc, pmc.cb) }.ok()?;
    Some(pmc.WorkingSetSize as u64)
}

struct HandleCloser(HANDLE);

impl Drop for HandleCloser {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_megabytes_and_pill_label_cleanly() {
        assert_eq!(bytes_to_mb(0), 0);
        assert_eq!(bytes_to_mb(1_048_576), 1);
        assert_eq!(bytes_to_mb(245 * 1_048_576 + 100), 245);
        let snap = MemorySnapshot {
            total_bytes: 245 * 1_048_576,
            ..Default::default()
        };
        assert_eq!(snap.format_pill_label(false), "Myna · 245 MB");
        assert_eq!(snap.format_pill_label(true), "Myna · 245 MB ⚠");
    }

    #[test]
    fn collects_webview_descendant_tree_without_unrelated_processes() {
        let entries = vec![
            (100, 1, "myna.exe".to_string()),
            (200, 50, "msedgewebview2.exe".to_string()),
            (201, 200, "msedgewebview2.exe".to_string()),
            (202, 201, "msedgewebview2.exe".to_string()),
            (300, 1, "explorer.exe".to_string()),
            (301, 100, "cmd.exe".to_string()),
        ];
        let set = collect_webview_process_pids(100, &[200], &entries);
        assert!(set.contains(&200));
        assert!(set.contains(&201));
        assert!(set.contains(&202));
        assert!(!set.contains(&100));
        assert!(!set.contains(&300));
        assert!(!set.contains(&301));
    }

    #[test]
    fn live_self_process_snapshot_reads_nonzero_working_set() {
        let snap = collect_memory_snapshot(&[]);
        assert!(snap.main_bytes > 0);
        assert!(snap.total_bytes >= snap.main_bytes);
    }

    #[test]
    fn memory_saver_selects_idle_tabs_and_respects_all_guards() {
        let candidates = vec![
            TabDiscardCandidate {
                id: 1,
                idle_secs: 5000,
                is_active: true,
                is_playing_audio: false,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 2,
                idle_secs: 5000,
                is_active: false,
                is_playing_audio: true,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 3,
                idle_secs: 5000,
                is_active: false,
                is_playing_audio: false,
                is_discarded: true,
            },
            TabDiscardCandidate {
                id: 4,
                idle_secs: 1800, // exact 30m, not > 30m
                is_active: false,
                is_playing_audio: false,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 5,
                idle_secs: 2000,
                is_active: false,
                is_playing_audio: false,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 6,
                idle_secs: 4000,
                is_active: false,
                is_playing_audio: false,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 7,
                idle_secs: 3000,
                is_active: false,
                is_playing_audio: false,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 8,
                idle_secs: 2500,
                is_active: false,
                is_playing_audio: false,
                is_discarded: false,
            },
        ];

        let off = MemorySaverConfig {
            enabled: false,
            timeout_minutes: 30,
            aggressive: false,
            hidden_grace_secs: 0,
        };
        assert!(select_tabs_to_discard(&candidates, &off, false, 3).is_empty());

        let never = MemorySaverConfig {
            enabled: true,
            timeout_minutes: 0,
            aggressive: false,
            hidden_grace_secs: 0,
        };
        assert!(select_tabs_to_discard(&candidates, &never, false, 3).is_empty());

        let normal = MemorySaverConfig {
            enabled: true,
            timeout_minutes: 30,
            aggressive: false,
            hidden_grace_secs: 0,
        };
        assert!(select_tabs_to_discard(&candidates, &normal, true, 3).is_empty());

        let picked = select_tabs_to_discard(&candidates, &normal, false, MAX_DISCARDS_PER_CYCLE);
        assert_eq!(picked, vec![6, 7, 8]);

        // Aggressive mode also includes audio-playing inactive tab 2 (idle 5000s).
        let aggressive = MemorySaverConfig {
            aggressive: true,
            ..normal.clone()
        };
        assert_eq!(
            select_tabs_to_discard(&candidates, &aggressive, false, MAX_DISCARDS_PER_CYCLE),
            vec![2, 6, 7]
        );

        // Hidden grace period overrides longer timeout_minutes.
        let grace = MemorySaverConfig {
            enabled: true,
            timeout_minutes: 0,
            aggressive: false,
            hidden_grace_secs: 2400,
        };
        assert_eq!(
            select_tabs_to_discard(&candidates, &grace, false, MAX_DISCARDS_PER_CYCLE),
            vec![6, 7, 8]
        );

        let now = select_tabs_to_discard_now(&candidates, false, false);
        assert_eq!(now, vec![4, 5, 6, 7, 8]);
        assert!(select_tabs_to_discard_now(&candidates, true, true).is_empty());
        assert_eq!(
            select_tabs_to_discard_now(&candidates, false, true),
            vec![2, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn memory_limit_enforces_threshold_auto_discard_and_guards() {
        let candidates = vec![
            TabDiscardCandidate {
                id: 1,
                idle_secs: 900,
                is_active: true,
                is_playing_audio: false,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 2,
                idle_secs: 900,
                is_active: false,
                is_playing_audio: true,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 3,
                idle_secs: 900,
                is_active: false,
                is_playing_audio: false,
                is_discarded: true,
            },
            TabDiscardCandidate {
                id: 4,
                idle_secs: 10,
                is_active: false,
                is_playing_audio: false,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 5,
                idle_secs: 40,
                is_active: false,
                is_playing_audio: false,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 6,
                idle_secs: 25,
                is_active: false,
                is_playing_audio: false,
                is_discarded: false,
            },
            TabDiscardCandidate {
                id: 7,
                idle_secs: 60,
                is_active: false,
                is_playing_audio: false,
                is_discarded: false,
            },
        ];

        let mut limit = MemoryLimitConfig {
            enabled: false,
            limit_mb: 512,
            auto_discard: true,
            renderer_process_limit: 0,
        };
        assert_eq!(
            select_tabs_for_limit_discard(
                &candidates,
                900,
                &limit,
                false,
                false,
                MAX_DISCARDS_PER_CYCLE
            ),
            (false, Vec::new())
        );

        limit.enabled = true;
        assert_eq!(
            select_tabs_for_limit_discard(
                &candidates,
                512,
                &limit,
                false,
                false,
                MAX_DISCARDS_PER_CYCLE
            ),
            (false, Vec::new())
        );

        // Over limit with auto_discard ON: picks top 3 longest-idle non-active/non-audio/non-discarded.
        assert_eq!(
            select_tabs_for_limit_discard(
                &candidates,
                640,
                &limit,
                false,
                false,
                MAX_DISCARDS_PER_CYCLE
            ),
            (true, vec![7, 5, 6])
        );

        // InPrivate still flags over_limit warning but never auto-discards.
        assert_eq!(
            select_tabs_for_limit_discard(
                &candidates,
                640,
                &limit,
                true,
                true,
                MAX_DISCARDS_PER_CYCLE
            ),
            (true, Vec::new())
        );

        // auto_discard OFF shows warning only.
        limit.auto_discard = false;
        assert_eq!(
            select_tabs_for_limit_discard(
                &candidates,
                640,
                &limit,
                false,
                false,
                MAX_DISCARDS_PER_CYCLE
            ),
            (true, Vec::new())
        );

        // Warning pill label formatting.
        let snap = MemorySnapshot {
            total_bytes: 1061 * 1_048_576,
            ..Default::default()
        };
        assert_eq!(snap.format_pill_label(false), "Myna · 1061 MB");
        assert_eq!(snap.format_pill_label(true), "Myna · 1061 MB ⚠");
    }
}
