use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Result;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Environment, COREWEBVIEW2_WEB_ERROR_STATUS,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, HDC};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
    WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, GetAncestor, GetForegroundWindow, GetMessageW, IsIconic,
    IsWindow, KillTimer, MessageBoxW, PostMessageW, SetTimer, TranslateMessage, GA_ROOT,
    MB_ICONERROR, MB_OK, MSG, SW_SHOWNORMAL, WM_APP,
};

use crate::bookmarks::{
    is_bookmarked, load_bookmarks, save_bookmarks, toggle_bookmark, BookmarkEntry,
};
use crate::config::{webview_user_data_dir, Config, Theme};
use crate::downloads::{
    build_settings_downloads_payload, clear_persisted_downloads, download_dir,
    load_persisted_downloads_with_times, open_in_shell, pick_download_folder,
    prompt_save_download_as, reveal_in_explorer, save_persisted_downloads_with_times,
    unique_download_path, DownloadItem, DownloadState,
};
use crate::error_page::render_error_page;
use crate::extensions::{
    deduplicate_and_cleanup_extensions, deduplicate_extensions, load_extensions,
    remove_extension_files, resolve_launch_target, resolve_options_url, resolve_popup_url,
    save_extensions, ExtensionEntry, ExtensionLaunchTarget,
};
use crate::history::{
    clear_history, count_history_entries, delete_history_item, open_history_db, prune_old_history,
    query_history, record_visit, should_record_history, update_visit_title,
};
use crate::history_page::render_history_page;
use crate::memory::{
    bytes_to_mb, collect_memory_snapshot, evaluate_memory_limit, select_tabs_for_limit_discard,
    select_tabs_to_discard, select_tabs_to_discard_now, MemorySnapshot, TabDiscardCandidate,
    MAX_DISCARDS_PER_CYCLE, MEMORY_SAMPLE_INTERVAL, MEMORY_SAVER_CHECK_INTERVAL,
};
use crate::newtab::render_newtab_page;
use crate::omnibox::{
    OmniboxFilter, OmniboxQueryContext, OmniboxSection, OmniboxTarget, OpenTabSummary,
};
use crate::settings_page::{apply_settings_json, render_settings_page};
use crate::ui::autocomplete::{AutocompleteAction, AutocompletePopup};
use crate::ui::bookmarks_popup::{
    show_bookmarks_manager_dialog, BookmarksPopup, BookmarksPopupAction,
};
use crate::ui::downloads_bar::{DownloadsPopup, DownloadsPopupAction};
use crate::ui::extension_popup_window::ExtensionPopupWindow;
use crate::ui::extensions_dialog::show_extensions_dialog;
use crate::ui::extensions_popup::ExtensionsPopup;
use crate::ui::memory_popup::{
    MemoryPopup, MemoryPopupAction, MemorySaverPopupStatus, MemoryTabInfo,
};
use crate::ui::popup_menu::{PopupMenu, PopupOption};
use crate::ui::tab_bar::TabBarItem;
use crate::ui::theme::EffectiveTheme;
use crate::ui::toolbar::{
    ID_BTN_BACK, ID_BTN_BOOKMARK, ID_BTN_EXTENSIONS, ID_BTN_FORWARD, ID_BTN_HOME, ID_BTN_MEMORY,
    ID_BTN_MENU, ID_BTN_PINNED_BASE, ID_BTN_PINNED_CTX_BASE, ID_BTN_PINNED_OVERFLOW, ID_BTN_RELOAD,
    ID_BTN_STOP, MAX_PINNED_SLOTS,
};
use crate::ui::update_dialog::{show_update_dialog, UpdateDialogAction};
use crate::ui::{
    Ui, ID_MENU_ABOUT, ID_MENU_BOOKMARKS, ID_MENU_DOWNLOADS, ID_MENU_EXIT, ID_MENU_EXTENSIONS,
    ID_MENU_HISTORY, ID_MENU_NEW_PRIVATE, ID_MENU_NEW_TAB, ID_MENU_SETTINGS,
};
use crate::updater::{check_for_updates, AvailableUpdate, DEFAULT_MANIFEST_URL};
use crate::util::{
    is_history_url, is_newtab_url, is_settings_url, resolve_navigation_target, set_window_text,
    to_wide, unix_timestamp_now, HISTORY_URL, NEWTAB_URL, SETTINGS_URL,
};
use crate::webview::{
    BrowserWebView, EnvironmentExtensions, NavigationState, PreferredColorScheme, Shortcut,
    StartupExtensionSync, WebViewCallbacks,
};

pub const ID_ACCEL_FOCUS_ADDRESS: u16 = 3001;
pub const ID_ACCEL_RELOAD: u16 = 3002;
pub const ID_ACCEL_BACK: u16 = 3003;
pub const ID_ACCEL_FORWARD: u16 = 3004;
pub const ID_ACCEL_NEW_PRIVATE: u16 = 3005;
#[cfg(debug_assertions)]
pub const ID_ACCEL_DEVTOOLS: u16 = 3006;
pub const ID_ACCEL_NEW_TAB: u16 = 3007;
pub const ID_ACCEL_CLOSE_TAB: u16 = 3008;
pub const ID_ACCEL_NEXT_TAB: u16 = 3009;
pub const ID_ACCEL_PREV_TAB: u16 = 3010;
pub const ID_ACCEL_TAB_BASE: u16 = 3011; // 3011..=3019 for Ctrl+1..=Ctrl+9
pub const ID_ACCEL_EXTENSIONS: u16 = 3020;
pub const ID_ACCEL_SETTINGS: u16 = 3021;
pub const ID_ACCEL_BOOKMARK: u16 = 3022;
pub const ID_ACCEL_BOOKMARKS_MANAGE: u16 = 3023;
pub const ID_ACCEL_HISTORY: u16 = 3024;
pub const ID_ACCEL_DOWNLOADS: u16 = 3025;
pub const WM_APP_UPDATE_AVAILABLE: u32 = WM_APP + 20;
pub const WM_APP_SETTINGS_UPDATE_RESULT: u32 = WM_APP + 22;
pub const WM_APP_MEMORY_UPDATE: u32 = WM_APP + 23;
pub const WM_APP_MEMORY_SAVER_TICK: u32 = WM_APP + 24;
pub const WM_APP_SHOW_ERROR_PAGE: u32 = WM_APP + 25;
pub const TIMER_FOCUS_NEWTAB_ADDRESS: usize = 101;
pub const TIMER_DOWNLOADS_AUTOHIDE: usize = 102;

pub struct PendingErrorPage {
    pub tab_id: u64,
    pub failed_url: String,
    pub status: COREWEBVIEW2_WEB_ERROR_STATUS,
}

static STARTUP_UPDATE_CHECK_ONCE: Once = Once::new();

pub enum SettingsUpdateOutcome {
    Available(Box<AvailableUpdate>),
    UpToDate,
    Offline,
}

pub struct SettingsUpdateCheckResult {
    pub tab_id: u64,
    pub outcome: SettingsUpdateOutcome,
}

pub struct Tab {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub webview: Option<BrowserWebView>,
    pub is_loading: bool,
    pub is_ready: bool,
    pub is_discarded: bool,
    pub last_active_at: Instant,
    pub last_failed_url: Option<String>,
}

pub struct App {
    hwnd: HWND,
    is_private: bool,
    config: Rc<RefCell<Config>>,
    ui: RefCell<Ui>,
    tabs: RefCell<Vec<Tab>>,
    shared_env: RefCell<Option<ICoreWebView2Environment>>,
    active_tab_id: Cell<u64>,
    next_tab_id: Cell<u64>,
    pending_newtab_focus_tab: Cell<Option<u64>>,
    extensions: Rc<RefCell<Vec<ExtensionEntry>>>,
    startup_ext_synced: Cell<bool>,
    ext_popup_overlay: RefCell<Option<ExtensionPopupWindow>>,
    autocomplete: Option<AutocompletePopup>,
    settings_section: RefCell<String>,
    bookmarks: RefCell<Vec<BookmarkEntry>>,
    downloads: RefCell<Vec<DownloadItem>>,
    download_times: RefCell<HashMap<u64, i64>>,
    next_download_id: Cell<u64>,
    history_conn: RefCell<Option<rusqlite::Connection>>,
    last_history_prune: Cell<Instant>,
    last_memory_snapshot: RefCell<MemorySnapshot>,
    memory_over_limit: Cell<bool>,
    memory_browser_pids: Arc<Mutex<Vec<u32>>>,
    memory_sampler_stop: Arc<AtomicBool>,
    memory_sampler_thread: RefCell<Option<JoinHandle<()>>>,
    on_new_window: Rc<dyn Fn(bool)>,
}

impl App {
    pub fn create(
        hwnd: HWND,
        config: Rc<RefCell<Config>>,
        is_private: bool,
        on_new_window: Rc<dyn Fn(bool)>,
    ) -> Result<Rc<Self>> {
        let (theme_setting, show_mem, limit_enabled, renderer_limit) = {
            let c = config.borrow();
            (
                c.theme,
                c.show_memory_indicator,
                c.memory_limit.enabled,
                c.memory_limit.effective_renderer_limit(),
            )
        };
        BrowserWebView::set_renderer_process_limit(renderer_limit);
        let ui = Ui::create(hwnd, theme_setting)?;
        ui.toolbar
            .set_memory_indicator(show_mem, None, limit_enabled, false);
        let autocomplete = AutocompletePopup::create(
            hwnd,
            ui.toolbar.address_bar_hwnd(),
            ui.effective_theme(),
            ui.dpi(),
        );
        ui.toolbar.install_inline_completion_subclass();
        let extensions = Rc::new(RefCell::new(
            deduplicate_and_cleanup_extensions().unwrap_or_default(),
        ));
        let bookmarks = load_bookmarks().unwrap_or_default();
        let (persisted_downloads, download_times) = if is_private {
            (Vec::new(), HashMap::new())
        } else {
            load_persisted_downloads_with_times().unwrap_or_default()
        };
        let next_dl = persisted_downloads.iter().map(|d| d.id).max().unwrap_or(0) + 1;
        let history_conn = if is_private {
            None
        } else {
            open_history_db().ok()
        };
        if let Some(conn) = history_conn.as_ref() {
            let policy = config.borrow().history.auto_delete.clone();
            let _ = prune_old_history(conn, &policy, unix_timestamp_now());
        }
        let memory_browser_pids = Arc::new(Mutex::new(Vec::new()));
        let memory_sampler_stop = Arc::new(AtomicBool::new(false));
        let sampler_handle = spawn_memory_sampler(
            hwnd,
            Arc::clone(&memory_browser_pids),
            Arc::clone(&memory_sampler_stop),
        );
        let app = Rc::new(Self {
            hwnd,
            is_private,
            config,
            ui: RefCell::new(ui),
            tabs: RefCell::new(Vec::new()),
            shared_env: RefCell::new(None),
            active_tab_id: Cell::new(0),
            next_tab_id: Cell::new(1),
            pending_newtab_focus_tab: Cell::new(None),
            extensions,
            startup_ext_synced: Cell::new(false),
            ext_popup_overlay: RefCell::new(None),
            autocomplete,
            settings_section: RefCell::new("appearance".to_string()),
            bookmarks: RefCell::new(bookmarks),
            downloads: RefCell::new(persisted_downloads),
            download_times: RefCell::new(download_times),
            next_download_id: Cell::new(next_dl),
            history_conn: RefCell::new(history_conn),
            last_history_prune: Cell::new(Instant::now()),
            last_memory_snapshot: RefCell::new(MemorySnapshot::default()),
            memory_over_limit: Cell::new(false),
            memory_browser_pids,
            memory_sampler_stop,
            memory_sampler_thread: RefCell::new(Some(sampler_handle)),
            on_new_window,
        });

        set_window_text(hwnd, &format_window_title("", is_private));
        app.sync_toolbar_extensions();
        app.layout();
        app.new_tab(NEWTAB_URL)?;
        Ok(app)
    }

    pub fn new_homepage_tab(self: &Rc<Self>) {
        if let Err(err) = self.new_tab(NEWTAB_URL) {
            self.show_error(&format!("Failed to open new tab: {err:#}"));
        }
    }

    pub fn new_tab(self: &Rc<Self>, initial_url: &str) -> Result<()> {
        let tab_id = self.next_tab_id.get();
        self.next_tab_id.set(tab_id + 1);

        let wv = self.create_webview_for_url(tab_id, initial_url)?;
        let now = Instant::now();
        let prev_active = self.active_tab_id.get();
        let prev_wv = if prev_active != 0 {
            let mut tabs = self.tabs.borrow_mut();
            tabs.iter_mut()
                .find(|t| t.id == prev_active)
                .and_then(|prev| {
                    prev.last_active_at = now;
                    prev.webview.clone()
                })
        } else {
            None
        };
        if let Some(prev_wv) = prev_wv {
            prev_wv.set_visible(false);
        }

        let is_newtab = is_newtab_url(initial_url);
        let is_settings = is_settings_url(initial_url);
        let is_history = is_history_url(initial_url);
        self.tabs.borrow_mut().push(Tab {
            id: tab_id,
            title: if is_newtab {
                "New Tab".to_string()
            } else if is_settings {
                "Settings".to_string()
            } else if is_history {
                "History".to_string()
            } else {
                String::new()
            },
            url: if is_newtab {
                NEWTAB_URL.to_string()
            } else if is_settings {
                SETTINGS_URL.to_string()
            } else if is_history {
                HISTORY_URL.to_string()
            } else {
                initial_url.to_string()
            },
            webview: Some(wv),
            is_loading: !(is_newtab || is_settings || is_history),
            is_ready: false,
            is_discarded: false,
            last_active_at: now,
            last_failed_url: None,
        });

        if is_newtab {
            self.pending_newtab_focus_tab.set(Some(tab_id));
        }
        self.switch_to_tab(tab_id);
        if is_newtab {
            self.schedule_newtab_address_focus(tab_id);
        }
        Ok(())
    }

    fn create_webview_for_url(
        self: &Rc<Self>,
        tab_id: u64,
        target_url: &str,
    ) -> Result<BrowserWebView> {
        let user_data_dir = webview_user_data_dir().ok();
        let initial_scheme = to_webview_color_scheme(self.ui.borrow().effective_theme());
        let callbacks = self.build_tab_callbacks(tab_id);
        let shared_env = self.shared_env.borrow().clone().or_else(|| {
            self.tabs
                .borrow()
                .iter()
                .find_map(|t| t.webview.as_ref().and_then(|w| w.environment()))
        });

        let bounds = self.ui.borrow().webview_bounds(self.hwnd);
        let startup_sync: Option<StartupExtensionSync> = if !self.startup_ext_synced.get() {
            self.startup_ext_synced.set(true);
            let entries = self.extensions.borrow().clone();
            if entries.is_empty() {
                None
            } else {
                let exts_ref = Rc::clone(&self.extensions);
                let app_weak = Rc::downgrade(self);
                Some((
                    entries,
                    Rc::new(move |updated| {
                        let (deduped, removed) = deduplicate_extensions(&updated);
                        if !removed.is_empty() {
                            #[cfg(debug_assertions)]
                            eprintln!(
                                "[myna::ext] startup sync deduplicated {} entry/entries",
                                removed.len()
                            );
                        }
                        *exts_ref.borrow_mut() = deduped.clone();
                        if let Err(err) = save_extensions(&deduped) {
                            if let Some(app) = app_weak.upgrade() {
                                app.show_error(&format!(
                                    "Failed to save extensions manifest: {err:#}"
                                ));
                            }
                        } else if let Some(app) = app_weak.upgrade() {
                            app.sync_toolbar_extensions();
                        }
                    }),
                ))
            }
        } else {
            None
        };

        let wv = if is_newtab_url(target_url) {
            let html = {
                let cfg = self.config.borrow();
                render_newtab_page(
                    &cfg.newtab_links,
                    self.ui.borrow().effective_theme(),
                    self.is_private,
                )
            };
            BrowserWebView::create_with_newtab(
                self.hwnd,
                user_data_dir,
                shared_env,
                html,
                initial_scheme,
                self.is_private,
                startup_sync,
                callbacks,
            )?
        } else if is_settings_url(target_url) {
            let html = {
                let cfg = self.config.borrow();
                render_settings_page(
                    &cfg,
                    self.ui.borrow().effective_theme(),
                    &self.settings_section.borrow(),
                    None,
                )
            };
            BrowserWebView::create_with_settings(
                self.hwnd,
                user_data_dir,
                shared_env,
                html,
                initial_scheme,
                self.is_private,
                startup_sync,
                callbacks,
            )?
        } else if is_history_url(target_url) {
            let html = render_history_page(self.ui.borrow().effective_theme(), "");
            BrowserWebView::create_with_history(
                self.hwnd,
                user_data_dir,
                shared_env,
                html,
                initial_scheme,
                self.is_private,
                startup_sync,
                callbacks,
            )?
        } else {
            BrowserWebView::create_with_shared_env(
                self.hwnd,
                user_data_dir,
                shared_env,
                target_url.to_string(),
                initial_scheme,
                self.is_private,
                startup_sync,
                callbacks,
            )?
        };
        wv.set_bounds(bounds.left, bounds.top, bounds.right, bounds.bottom);
        Ok(wv)
    }

    fn build_tab_callbacks(self: &Rc<Self>, tab_id: u64) -> WebViewCallbacks {
        let app_ready = Rc::downgrade(self);
        let app_error = Rc::downgrade(self);
        let app_url = Rc::downgrade(self);
        let app_title = Rc::downgrade(self);
        let app_state = Rc::downgrade(self);
        let app_nav_done = Rc::downgrade(self);
        let app_failed = Rc::downgrade(self);
        let app_msg = Rc::downgrade(self);
        let app_focus = Rc::downgrade(self);
        let app_shortcut = Rc::downgrade(self);
        let app_dl_start = Rc::downgrade(self);
        let app_dl_prog = Rc::downgrade(self);
        let app_dl_state = Rc::downgrade(self);
        let app_got_focus = Rc::downgrade(self);

        WebViewCallbacks {
            on_ready: Rc::new(move || {
                if let Some(app) = app_ready.upgrade() {
                    app.on_tab_ready(tab_id);
                }
            }),
            on_error: Rc::new(move |msg| {
                if let Some(app) = app_error.upgrade() {
                    app.show_error(&msg);
                }
            }),
            on_url_changed: Rc::new(move |url| {
                if let Some(app) = app_url.upgrade() {
                    app.on_tab_url_changed(tab_id, url);
                }
            }),
            on_title_changed: Rc::new(move |title| {
                if let Some(app) = app_title.upgrade() {
                    app.on_tab_title_changed(tab_id, title);
                }
            }),
            on_state_changed: Rc::new(move |state| {
                if let Some(app) = app_state.upgrade() {
                    app.on_tab_state_changed(tab_id, state);
                }
            }),
            on_navigation_completed: Some(Rc::new(move |url, title| {
                if let Some(app) = app_nav_done.upgrade() {
                    app.on_navigation_completed_record(url, title);
                }
            })),
            on_navigation_failed: Rc::new(move |failed_url, status| {
                if let Some(app) = app_failed.upgrade() {
                    app.handle_navigation_failed(tab_id, failed_url, status);
                }
            }),
            on_web_message: Rc::new(move |msg| {
                if let Some(app) = app_msg.upgrade() {
                    app.handle_web_message(tab_id, &msg);
                }
            }),
            on_focus_address_bar: Rc::new(move || {
                if let Some(app) = app_focus.upgrade() {
                    app.focus_address_bar();
                }
            }),
            on_shortcut: Rc::new(move |shortcut| {
                if let Some(app) = app_shortcut.upgrade() {
                    app.handle_shortcut(shortcut);
                }
            }),
            on_download_starting: Some(Rc::new(move |url, suggested, total, op| {
                app_dl_start
                    .upgrade()
                    .and_then(|app| app.on_download_starting(url, suggested, total, op))
            })),
            on_download_progress: Some(Rc::new(move |id, rec, tot| {
                if let Some(app) = app_dl_prog.upgrade() {
                    app.on_download_progress(id, rec, tot);
                }
            })),
            on_download_state: Some(Rc::new(move |id, state, rec, tot| {
                if let Some(app) = app_dl_state.upgrade() {
                    app.on_download_state_changed(id, state, rec, tot);
                }
            })),
            on_got_focus: Some(Rc::new(move || {
                if let Some(app) = app_got_focus.upgrade() {
                    app.dismiss_extension_popup();
                }
            })),
            on_lost_focus: None,
        }
    }

    fn on_tab_ready(&self, tab_id: u64) {
        let env_to_cache = {
            let mut tabs = self.tabs.borrow_mut();
            let mut env = None;
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.is_ready = true;
                env = tab.webview.as_ref().and_then(|w| w.environment());
            }
            env
        };
        if self.shared_env.borrow().is_none() {
            if let Some(env) = env_to_cache {
                *self.shared_env.borrow_mut() = Some(env);
            }
        }
        if self.active_tab_id.get() == tab_id {
            self.layout();
            if self.pending_newtab_focus_tab.get() == Some(tab_id) && self.is_tab_newtab(tab_id) {
                self.schedule_newtab_address_focus(tab_id);
            }
        } else {
            let tabs = self.tabs.borrow();
            if let Some(tab) = tabs.iter().find(|t| t.id == tab_id) {
                if let Some(wv) = tab.webview.as_ref() {
                    wv.set_visible(false);
                }
            }
        }
        self.sync_memory_browser_pids();
        self.trigger_startup_update_check();
    }

    fn trigger_startup_update_check(&self) {
        if !self.config.borrow().check_updates {
            return;
        }
        let raw_hwnd = self.hwnd.0 as usize;
        STARTUP_UPDATE_CHECK_ONCE.call_once(move || {
            std::thread::spawn(move || {
                if let Some(available) = check_for_updates() {
                    let target = HWND(raw_hwnd as *mut core::ffi::c_void);
                    let ptr = Box::into_raw(Box::new(available)) as isize;
                    if unsafe {
                        PostMessageW(
                            Some(target),
                            WM_APP_UPDATE_AVAILABLE,
                            WPARAM(0),
                            LPARAM(ptr),
                        )
                    }
                    .is_err()
                    {
                        drop(unsafe { Box::from_raw(ptr as *mut AvailableUpdate) });
                    }
                }
            });
        });
    }

    pub fn on_update_available(&self, update: AvailableUpdate) {
        let effective = self.ui.borrow().effective_theme();
        if show_update_dialog(self.hwnd, &update, effective) == UpdateDialogAction::Restart {
            let _ = update.restart(|ctx| {
                ctx.before_exit(|| {
                    self.close();
                    let _ = unsafe { DestroyWindow(self.hwnd) };
                });
            });
        }
    }

    pub fn on_settings_update_result(&self, res: SettingsUpdateCheckResult) {
        let status_msg = match &res.outcome {
            SettingsUpdateOutcome::Available(u) => {
                format!("update_status:available:{}", u.info.version)
            }
            SettingsUpdateOutcome::UpToDate => "update_status:up_to_date".to_string(),
            SettingsUpdateOutcome::Offline => "update_status:offline".to_string(),
        };
        {
            let tabs = self.tabs.borrow();
            for tab in tabs.iter() {
                if tab.id == res.tab_id || is_settings_url(&tab.url) {
                    if let Some(wv) = tab.webview.as_ref() {
                        let _ = wv.post_web_message(&status_msg);
                    }
                }
            }
        }
        if let SettingsUpdateOutcome::Available(update) = res.outcome {
            self.on_update_available(*update);
        }
    }

    fn on_tab_url_changed(&self, tab_id: u64, url: String) {
        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.url = url.clone();
                tab.last_active_at = Instant::now();
            }
        }
        if self.active_tab_id.get() == tab_id {
            self.ui
                .borrow()
                .toolbar
                .set_address_text(format_address_display(&url), false);
            self.sync_star_button(&url);
        }
    }

    fn on_tab_title_changed(&self, tab_id: u64, title: String) {
        let tab_url = {
            let mut tabs = self.tabs.borrow_mut();
            let mut url = None;
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.title = title.clone();
                url = Some(tab.url.clone());
            }
            url
        };
        let history_record_enabled = self.config.borrow().history.record;
        if let Some(url) = tab_url {
            if history_record_enabled && should_record_history(&url, self.is_private) {
                if let Some(conn) = self.history_conn.borrow().as_ref() {
                    let _ = update_visit_title(conn, &url, &title, unix_timestamp_now());
                }
            }
        }
        self.sync_tab_bar();
        if self.active_tab_id.get() == tab_id {
            set_window_text(self.hwnd, &format_window_title(&title, self.is_private));
        }
    }

    fn on_navigation_completed_record(&self, url: String, title: String) {
        if !self.config.borrow().history.record || !should_record_history(&url, self.is_private) {
            return;
        }
        if let Some(conn) = self.history_conn.borrow().as_ref() {
            let _ = record_visit(conn, &url, &title, unix_timestamp_now());
        }
    }

    fn sync_star_button(&self, url: &str) {
        let starred = is_bookmarked(&self.bookmarks.borrow(), url);
        self.ui.borrow().toolbar.set_bookmarked(starred);
    }

    fn on_tab_state_changed(&self, tab_id: u64, state: NavigationState) {
        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.is_loading = state.is_loading;
            }
        }
        if self.active_tab_id.get() == tab_id {
            self.ui.borrow().toolbar.update_navigation_state(state);
        }
    }

    pub fn switch_to_tab(self: &Rc<Self>, tab_id: u64) {
        self.dismiss_extension_popup();
        self.hide_autocomplete();
        if self
            .pending_newtab_focus_tab
            .get()
            .is_some_and(|pending| pending != tab_id)
        {
            self.clear_pending_newtab_focus();
        }
        let old_id = self.active_tab_id.get();
        let bounds = self.ui.borrow().webview_bounds(self.hwnd);
        let now = Instant::now();

        let (old_wv, target_wv, url, title, is_loading, restore_url) = {
            let mut tabs = self.tabs.borrow_mut();
            let old_wv = if old_id != 0 && old_id != tab_id {
                tabs.iter_mut()
                    .find(|t| t.id == old_id)
                    .and_then(|old_tab| {
                        old_tab.last_active_at = now;
                        old_tab.webview.clone()
                    })
            } else {
                None
            };
            let Some(target) = tabs.iter_mut().find(|t| t.id == tab_id) else {
                return;
            };
            target.last_active_at = now;
            match target.webview.as_ref() {
                Some(wv) if !target.is_discarded => (
                    old_wv,
                    Some(wv.clone()),
                    target.url.clone(),
                    target.title.clone(),
                    target.is_loading,
                    None,
                ),
                _ => {
                    let restore = target.url.clone();
                    target.is_discarded = false;
                    target.is_ready = false;
                    target.is_loading = !(is_newtab_url(&restore)
                        || is_settings_url(&restore)
                        || is_history_url(&restore));
                    (
                        old_wv,
                        None,
                        target.url.clone(),
                        target.title.clone(),
                        target.is_loading,
                        Some(restore),
                    )
                }
            }
        };

        if let Some(old_wv) = old_wv {
            old_wv.set_visible(false);
        }
        let nav_state = if let Some(wv) = target_wv {
            wv.set_bounds(bounds.left, bounds.top, bounds.right, bounds.bottom);
            wv.set_visible(true);
            let mut state = wv.state();
            state.is_loading = is_loading;
            state
        } else {
            NavigationState {
                can_go_back: false,
                can_go_forward: false,
                is_loading,
            }
        };

        self.active_tab_id.set(tab_id);
        self.ui
            .borrow()
            .toolbar
            .set_address_text(format_address_display(&url), true);
        self.ui.borrow().toolbar.update_navigation_state(nav_state);
        set_window_text(self.hwnd, &format_window_title(&title, self.is_private));
        self.sync_star_button(&url);
        self.sync_tab_bar();

        if let Some(restore) = restore_url {
            match self.create_webview_for_url(tab_id, &restore) {
                Ok(wv) => {
                    wv.set_bounds(bounds.left, bounds.top, bounds.right, bounds.bottom);
                    wv.set_visible(true);
                    let mut tabs = self.tabs.borrow_mut();
                    if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                        tab.webview = Some(wv);
                    }
                }
                Err(err) => {
                    self.show_error(&format!("Failed to reload discarded tab: {err:#}"));
                }
            }
        }
    }

    pub fn on_memory_update(&self, snapshot: MemorySnapshot) {
        let (show_mem, limit_cfg, saver_cfg) = {
            let cfg = self.config.borrow();
            (
                cfg.show_memory_indicator,
                cfg.memory_limit.clone(),
                cfg.memory_saver.clone(),
            )
        };
        let candidates = self.build_discard_candidates();
        let (over_limit, mut auto_ids) = select_tabs_for_limit_discard(
            &candidates,
            snapshot.total_mb(),
            &limit_cfg,
            saver_cfg.aggressive,
            self.is_private,
            MAX_DISCARDS_PER_CYCLE,
        );
        if auto_ids.is_empty() && saver_cfg.enabled && saver_cfg.hidden_grace_secs > 0 {
            auto_ids = select_tabs_to_discard(
                &candidates,
                &saver_cfg,
                self.is_private,
                MAX_DISCARDS_PER_CYCLE,
            );
        }
        self.apply_memory_snapshot_ui(&snapshot, show_mem, limit_cfg.enabled, over_limit);
        *self.last_memory_snapshot.borrow_mut() = snapshot;
        self.push_settings_memory_summary();
        if !auto_ids.is_empty() {
            let _ = self.discard_tabs_by_ids(&auto_ids);
        }
    }

    fn push_settings_memory_summary(&self) {
        let snap = self.last_memory_snapshot.borrow().clone();
        let (active_tabs, sleeping_tabs) = {
            let tabs = self.tabs.borrow();
            let sleeping = tabs.iter().filter(|t| t.is_discarded).count();
            let active = tabs.len().saturating_sub(sleeping).max(1);
            (active, sleeping)
        };
        let base_mb = snap.main_mb() + snap.host_mb();
        let renderers_mb = snap.renderer_mb();
        let per_tab_mb = bytes_to_mb(snap.webview_other_bytes / active_tabs as u64);
        let msg = format!(
            "memory_stats:{{\"total_mb\":{},\"base_mb\":{},\"per_tab_mb\":{},\"renderers_mb\":{},\"sleeping_tabs\":{}}}",
            snap.total_mb(),
            base_mb,
            per_tab_mb,
            renderers_mb,
            sleeping_tabs
        );
        let webviews: Vec<BrowserWebView> = self
            .tabs
            .borrow()
            .iter()
            .filter(|t| is_settings_url(&t.url))
            .filter_map(|t| t.webview.clone())
            .collect();
        for wv in webviews {
            let _ = wv.post_web_message(&msg);
        }
    }

    fn apply_memory_snapshot_ui(
        &self,
        snapshot: &MemorySnapshot,
        show_mem: bool,
        limit_enabled: bool,
        over_limit: bool,
    ) {
        self.memory_over_limit.set(over_limit);
        let label = snapshot.format_pill_label(over_limit);
        let layout_changed = self.ui.borrow().toolbar.set_memory_indicator(
            show_mem,
            Some(&label),
            limit_enabled,
            over_limit,
        );
        if layout_changed {
            self.layout();
        }
    }

    fn build_discard_candidates(&self) -> Vec<TabDiscardCandidate> {
        let active_id = self.active_tab_id.get();
        let tabs = self.tabs.borrow();
        tabs.iter()
            .map(|t| TabDiscardCandidate {
                id: t.id,
                idle_secs: t.last_active_at.elapsed().as_secs(),
                is_active: t.id == active_id,
                is_playing_audio: t.webview.as_ref().is_some_and(|w| w.is_playing_audio()),
                is_discarded: t.is_discarded,
            })
            .collect()
    }

    fn discard_tabs_by_ids(&self, ids: &[u64]) -> usize {
        if ids.is_empty() || self.is_private {
            return 0;
        }
        let active_id = self.active_tab_id.get();
        let mut removed_webviews = Vec::new();
        {
            let mut tabs = self.tabs.borrow_mut();
            for tab in tabs.iter_mut() {
                if tab.id == active_id || tab.is_discarded || !ids.contains(&tab.id) {
                    continue;
                }
                if let Some(wv) = tab.webview.take() {
                    tab.is_discarded = true;
                    tab.is_loading = false;
                    tab.is_ready = false;
                    removed_webviews.push(wv);
                }
            }
        }
        let count = removed_webviews.len();
        if count > 0 {
            for wv in removed_webviews {
                wv.close();
            }
            self.sync_memory_browser_pids();
            self.sync_tab_bar();
        }
        count
    }

    fn push_settings_downloads_and_history(&self, cleared_history: bool) {
        let dl_payload = {
            let items = self.downloads.borrow();
            let times = self.download_times.borrow();
            build_settings_downloads_payload(&items, &times)
        };
        let dl_msg = format!("downloads_list:{dl_payload}");
        let history_count = if let Some(conn) = self.history_conn.borrow().as_ref() {
            count_history_entries(conn).unwrap_or(0)
        } else if let Ok(conn) = open_history_db() {
            count_history_entries(&conn).unwrap_or(0)
        } else {
            0
        };
        let hist_payload = serde_json::json!({
            "count": history_count,
            "cleared": cleared_history,
        });
        let hist_msg = format!("history_stats:{hist_payload}");
        let webviews: Vec<BrowserWebView> = self
            .tabs
            .borrow()
            .iter()
            .filter(|t| is_settings_url(&t.url))
            .filter_map(|t| t.webview.clone())
            .collect();
        for wv in webviews {
            let _ = wv.post_web_message(&dl_msg);
            let _ = wv.post_web_message(&hist_msg);
        }
    }

    pub fn on_memory_saver_tick(&self) {
        if !self.is_private
            && self.last_history_prune.get().elapsed() >= Duration::from_secs(86_400)
        {
            self.last_history_prune.set(Instant::now());
            let policy = self.config.borrow().history.auto_delete.clone();
            if let Some(conn) = self.history_conn.borrow().as_ref() {
                let _ = prune_old_history(conn, &policy, unix_timestamp_now());
            }
        }
        let ms = self.config.borrow().memory_saver.clone();
        if !ms.enabled || self.is_private {
            return;
        }
        let candidates = self.build_discard_candidates();
        let ids = select_tabs_to_discard(&candidates, &ms, self.is_private, MAX_DISCARDS_PER_CYCLE);
        let _ = self.discard_tabs_by_ids(&ids);
    }

    pub fn discard_inactive_tabs_now(&self) -> usize {
        if self.is_private {
            return 0;
        }
        let aggressive = self.config.borrow().memory_saver.aggressive;
        let candidates = self.build_discard_candidates();
        let ids = select_tabs_to_discard_now(&candidates, self.is_private, aggressive);
        self.discard_tabs_by_ids(&ids)
    }

    fn sync_memory_browser_pids(&self) {
        let mut pids: Vec<u32> = self
            .tabs
            .borrow()
            .iter()
            .filter_map(|t| t.webview.as_ref().and_then(|w| w.browser_process_id()))
            .collect();
        pids.sort_unstable();
        pids.dedup();
        if let Ok(mut guard) = self.memory_browser_pids.lock() {
            *guard = pids;
        }
    }

    fn open_memory_popup(&self) {
        self.sync_memory_browser_pids();
        let pids = self
            .memory_browser_pids
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let snapshot = collect_memory_snapshot(&pids);
        self.on_memory_update(snapshot.clone());

        let active_id = self.active_tab_id.get();
        let tab_infos: Vec<MemoryTabInfo> = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .map(|t| MemoryTabInfo {
                    title: if t.title.trim().is_empty() {
                        t.url.clone()
                    } else {
                        t.title.clone()
                    },
                    is_active: t.id == active_id,
                    is_discarded: t.is_discarded,
                })
                .collect()
        };
        let (memory_saver_enabled, saver_aggressive, limit_cfg) = {
            let cfg = self.config.borrow();
            (
                cfg.memory_saver.enabled && !self.is_private,
                cfg.memory_saver.aggressive,
                cfg.memory_limit.clone(),
            )
        };
        let over_limit = evaluate_memory_limit(snapshot.total_mb(), &limit_cfg);
        let can_discard_now = !self.is_private
            && !select_tabs_to_discard_now(
                &self.build_discard_candidates(),
                self.is_private,
                saver_aggressive,
            )
            .is_empty();
        let (anchor, effective, dpi) = {
            let ui = self.ui.borrow();
            (
                ui.toolbar.memory_button_screen_rect(),
                ui.effective_theme(),
                ui.dpi(),
            )
        };
        if MemoryPopup::show(
            self.hwnd,
            anchor,
            &snapshot,
            &tab_infos,
            MemorySaverPopupStatus {
                enabled: memory_saver_enabled,
                can_discard_now,
                limit_enabled: limit_cfg.enabled,
                limit_mb: limit_cfg.effective_limit_mb(),
                over_limit,
            },
            effective,
            dpi,
        ) == Some(MemoryPopupAction::DiscardInactiveNow)
        {
            let _ = self.discard_inactive_tabs_now();
        }
    }

    pub fn close_tab(self: &Rc<Self>, tab_id: u64) {
        let (removed, was_active, next_active_id) = {
            let mut tabs = self.tabs.borrow_mut();
            let Some(idx) = tabs.iter().position(|t| t.id == tab_id) else {
                return;
            };
            let was_active = self.active_tab_id.get() == tab_id;
            let removed = tabs.remove(idx);
            let next_active_id = if tabs.is_empty() {
                None
            } else if was_active {
                let next_idx = idx.min(tabs.len() - 1);
                Some(tabs[next_idx].id)
            } else {
                Some(self.active_tab_id.get())
            };
            (removed, was_active, next_active_id)
        };

        if let Some(wv) = removed.webview {
            wv.close();
        }
        self.sync_memory_browser_pids();

        match next_active_id {
            None => {
                self.active_tab_id.set(0);
                let _ = unsafe { DestroyWindow(self.hwnd) };
            }
            Some(next_id) => {
                if was_active {
                    self.switch_to_tab(next_id);
                } else {
                    self.sync_tab_bar();
                }
            }
        }
    }

    fn cycle_tab(self: &Rc<Self>, delta: isize) {
        let next_id = {
            let tabs = self.tabs.borrow();
            let active = self.active_tab_id.get();
            let cur = tabs.iter().position(|t| t.id == active).unwrap_or(0);
            next_tab_index(tabs.len(), cur, delta).map(|idx| tabs[idx].id)
        };
        if let Some(id) = next_id {
            self.switch_to_tab(id);
        }
    }

    fn select_tab_by_digit(self: &Rc<Self>, digit_index: usize) {
        let target_id = {
            let tabs = self.tabs.borrow();
            resolve_digit_tab_index(tabs.len(), digit_index).map(|idx| tabs[idx].id)
        };
        if let Some(id) = target_id {
            self.switch_to_tab(id);
        }
    }

    fn sync_tab_bar(&self) {
        let active_id = self.active_tab_id.get();
        let items: Vec<TabBarItem> = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .map(|t| TabBarItem {
                    id: t.id,
                    title: t.title.clone(),
                    is_active: t.id == active_id,
                    is_discarded: t.is_discarded,
                })
                .collect()
        };
        self.ui.borrow().tab_bar.set_tabs(items);
    }

    pub fn layout(&self) {
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            return;
        }
        let active_id = self.active_tab_id.get();
        let tabs = self.tabs.borrow();
        let active_wv = tabs
            .iter()
            .find(|t| t.id == active_id)
            .and_then(|t| t.webview.as_ref());
        self.ui.borrow().layout(self.hwnd, active_wv);
    }

    pub fn on_dpi_changed(&self, new_dpi: u32) {
        self.hide_autocomplete();
        self.ui.borrow_mut().update_dpi(self.hwnd, new_dpi);
        self.layout();
        if let Some(ac) = &self.autocomplete {
            let ui = self.ui.borrow();
            ac.set_theme(ui.effective_theme(), ui.dpi());
        }
    }

    pub fn on_window_moved(&self) {
        self.dismiss_extension_popup();
        self.hide_autocomplete();
        let active_id = self.active_tab_id.get();
        let tabs = self.tabs.borrow();
        if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
            if let Some(wv) = tab.webview.as_ref() {
                wv.notify_position_changed();
            }
        }
    }

    pub fn on_window_deactivated(&self, activating_hwnd: HWND) {
        self.hide_autocomplete();
        let keep_open = if let Some(overlay) = self.ext_popup_overlay.borrow().as_ref() {
            let popup = overlay.hwnd();
            !activating_hwnd.0.is_null()
                && (activating_hwnd == popup
                    || unsafe { GetAncestor(activating_hwnd, GA_ROOT) } == popup)
        } else {
            return;
        };
        if !keep_open {
            self.dismiss_extension_popup();
        }
    }

    pub fn dismiss_extension_popup(&self) {
        if let Some(overlay) = self.ext_popup_overlay.borrow_mut().take() {
            overlay.close();
        }
    }

    pub fn extension_popup_hwnd(&self) -> Option<HWND> {
        self.ext_popup_overlay.borrow().as_ref().map(|o| o.hwnd())
    }

    pub fn toolbar_hwnd(&self) -> HWND {
        self.ui.borrow().toolbar.hwnd
    }

    pub fn hide_autocomplete(&self) {
        if let Some(ac) = &self.autocomplete {
            ac.hide();
        }
    }

    pub fn on_address_changed(&self) {
        self.refresh_omnibox(true);
    }

    fn refresh_omnibox(&self, schedule_ddg_fetch: bool) {
        let Some(ac) = &self.autocomplete else {
            return;
        };
        let (raw, addr_hwnd, anchor, effective, dpi) = {
            let ui = self.ui.borrow();
            (
                ui.toolbar.typed_address_text(),
                ui.toolbar.address_bar_hwnd(),
                ui.toolbar.address_pill_screen_rect(),
                ui.effective_theme(),
                ui.dpi(),
            )
        };
        if unsafe { GetFocus() } != addr_hwnd {
            ac.hide();
            return;
        }
        let (links, search_engine, show_search, filters) = {
            let cfg = self.config.borrow();
            (
                cfg.newtab_links.clone(),
                cfg.search_engine.clone(),
                cfg.search_suggestions_enabled,
                cfg.omnibox_filters.clone(),
            )
        };
        let open_tabs: Vec<OpenTabSummary> = self
            .tabs
            .borrow()
            .iter()
            .map(|t| OpenTabSummary {
                id: t.id,
                title: t.title.clone(),
                url: t.url.clone(),
            })
            .collect();
        let bookmarks = self.bookmarks.borrow().clone();
        let history = if self.is_private {
            Vec::new()
        } else {
            let q = raw.trim();
            if q.is_empty() {
                Vec::new()
            } else if let Some(conn) = self.history_conn.borrow().as_ref() {
                query_history(conn, q, 25, 0)
                    .map(|(rows, _)| rows)
                    .unwrap_or_default()
            } else if let Ok(conn) = open_history_db() {
                query_history(&conn, q, 25, 0)
                    .map(|(rows, _)| rows)
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        };
        let ddg = ac.cached_ddg_for(&raw);
        let ctx = OmniboxQueryContext {
            raw_input: &raw,
            search_engine: &search_engine,
            tabs: &open_tabs,
            bookmarks: &bookmarks,
            history: &history,
            ddg_suggestions: &ddg,
            quick_links: &links,
            show_search_suggestions: show_search,
            filters: &filters,
        };
        ac.update_omnibox(&ctx, schedule_ddg_fetch, anchor, effective, dpi);
        let top_match_title = ac.suggestion_at(0).and_then(|item| {
            if item.section == OmniboxSection::TopMatch {
                Some(item.title)
            } else {
                None
            }
        });
        self.ui
            .borrow()
            .toolbar
            .sync_inline_completion(top_match_title.as_deref(), schedule_ddg_fetch);
    }

    pub fn on_autocomplete_select(self: &Rc<Self>, idx: usize) {
        let action = self
            .autocomplete
            .as_ref()
            .and_then(|ac| ac.take_pending_action())
            .unwrap_or(AutocompleteAction::ActivateRow(idx));
        match action {
            AutocompleteAction::ActivateRow(row_idx) => {
                let target = self
                    .autocomplete
                    .as_ref()
                    .and_then(|ac| ac.suggestion_at(row_idx))
                    .map(|item| item.target);
                self.hide_autocomplete();
                match target {
                    Some(OmniboxTarget::Navigate(url)) => {
                        let active_id = self.active_tab_id.get();
                        self.navigate_tab(active_id, &url);
                        if !is_newtab_url(&url) {
                            self.focus_webview();
                        }
                    }
                    Some(OmniboxTarget::SwitchTab(tab_id)) => {
                        self.switch_to_tab(tab_id);
                    }
                    None => {}
                }
            }
            AutocompleteAction::DeleteHistory(history_id) => {
                if let Some(conn) = self.history_conn.borrow().as_ref() {
                    let _ = delete_history_item(conn, history_id);
                } else if let Ok(conn) = open_history_db() {
                    let _ = delete_history_item(&conn, history_id);
                }
                self.refresh_omnibox(false);
            }
            AutocompleteAction::ToggleFilter(filter) => {
                {
                    let mut cfg = self.config.borrow_mut();
                    match filter {
                        OmniboxFilter::History => {
                            cfg.omnibox_filters.history = !cfg.omnibox_filters.history;
                        }
                        OmniboxFilter::Bookmarks => {
                            cfg.omnibox_filters.bookmarks = !cfg.omnibox_filters.bookmarks;
                        }
                        OmniboxFilter::Tabs => {
                            cfg.omnibox_filters.tabs = !cfg.omnibox_filters.tabs;
                        }
                    }
                    let _ = cfg.save();
                }
                self.refresh_omnibox(false);
            }
            AutocompleteAction::OpenSearchSettings => {
                self.hide_autocomplete();
                *self.settings_section.borrow_mut() = "search".to_string();
                let _ = self.new_tab(SETTINGS_URL);
            }
            AutocompleteAction::RefreshDdg => {
                self.refresh_omnibox(false);
            }
        }
    }

    pub fn on_system_theme_changed(&self) {
        if self.config.borrow().theme == Theme::System {
            self.apply_theme();
        }
    }

    pub fn erase_background(&self, hdc: HDC) -> LRESULT {
        self.ui.borrow().erase_background(self.hwnd, hdc)
    }

    pub fn refresh_active_webview(&self) {
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            return;
        }
        let active_id = self.active_tab_id.get();
        let (bounds, tab_bar_hwnd, toolbar_hwnd) = {
            let ui = self.ui.borrow();
            (
                ui.webview_bounds(self.hwnd),
                ui.tab_bar.hwnd,
                ui.toolbar.hwnd,
            )
        };
        if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
            return;
        }
        {
            let tabs = self.tabs.borrow();
            for tab in tabs.iter() {
                if tab.id == active_id {
                    if let Some(wv) = tab.webview.as_ref() {
                        wv.set_bounds(bounds.left, bounds.top, bounds.right, bounds.bottom);
                        wv.notify_position_changed();
                        wv.set_visible(true);
                    }
                } else if let Some(wv) = tab.webview.as_ref() {
                    wv.set_visible(false);
                }
            }
        }
        let _ = unsafe { InvalidateRect(Some(tab_bar_hwnd), None, false) };
        let _ = unsafe { InvalidateRect(Some(toolbar_hwnd), None, false) };
    }

    pub fn handle_ctlcolor_edit(&self, hdc: HDC) -> LRESULT {
        self.ui.borrow().handle_ctlcolor_edit(hdc)
    }

    pub fn handle_ctlcolor_static(&self, hdc: HDC) -> LRESULT {
        self.ui.borrow().handle_ctlcolor_static(hdc)
    }

    pub fn focus_webview(&self) {
        let active_id = self.active_tab_id.get();
        let tabs = self.tabs.borrow();
        if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
            if let Some(wv) = tab.webview.as_ref() {
                wv.focus();
            }
        }
    }

    pub fn on_main_focus(&self) {
        let active_id = self.active_tab_id.get();
        if self.pending_newtab_focus_tab.get() == Some(active_id)
            && self.is_tab_newtab(active_id)
            && self.can_focus_address_bar()
        {
            self.ui.borrow().toolbar.focus_address_bar_at_end(true);
        } else {
            self.focus_webview();
        }
    }

    pub fn on_newtab_focus_timer(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FOCUS_NEWTAB_ADDRESS) };
        let active_id = self.active_tab_id.get();
        let (is_nt, is_ready) = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == active_id)
                .map_or((false, false), |t| (is_newtab_url(&t.url), t.is_ready))
        };
        if self.can_focus_pending_newtab(active_id, is_nt) {
            self.ui.borrow().toolbar.focus_address_bar_at_end(true);
        }
        if is_ready || !is_nt || self.pending_newtab_focus_tab.get() != Some(active_id) {
            self.pending_newtab_focus_tab.set(None);
        }
    }

    fn can_focus_address_bar(&self) -> bool {
        !unsafe { IsIconic(self.hwnd) }.as_bool() && unsafe { GetForegroundWindow() } == self.hwnd
    }

    fn can_focus_pending_newtab(&self, tab_id: u64, is_nt: bool) -> bool {
        should_auto_focus_newtab(
            self.pending_newtab_focus_tab.get(),
            tab_id,
            is_nt,
            unsafe { IsIconic(self.hwnd) }.as_bool(),
            unsafe { GetForegroundWindow() } == self.hwnd,
        )
    }

    fn is_tab_newtab(&self, tab_id: u64) -> bool {
        self.tabs
            .borrow()
            .iter()
            .find(|t| t.id == tab_id)
            .is_some_and(|t| is_newtab_url(&t.url))
    }

    fn clear_pending_newtab_focus(&self) {
        self.pending_newtab_focus_tab.set(None);
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_FOCUS_NEWTAB_ADDRESS) };
    }

    fn schedule_newtab_address_focus(&self, tab_id: u64) {
        if self.can_focus_pending_newtab(tab_id, true) {
            self.ui.borrow().toolbar.focus_address_bar_at_end(false);
        }
        unsafe { SetTimer(Some(self.hwnd), TIMER_FOCUS_NEWTAB_ADDRESS, 50, None) };
    }

    pub fn focus_address_bar(&self) {
        self.ui.borrow().toolbar.focus_address_bar();
    }

    pub fn navigate_from_address_bar(&self) {
        self.hide_autocomplete();
        let raw = self.ui.borrow().toolbar.address_text();
        let search_engine = self.config.borrow().search_engine.clone();
        let Some(target) = resolve_navigation_target(&raw, &search_engine) else {
            return;
        };

        let active_id = self.active_tab_id.get();
        self.navigate_tab(active_id, &target);
        if !is_newtab_url(&target) {
            self.focus_webview();
        }
    }

    fn navigate_tab(&self, tab_id: u64, url: &str) {
        if is_settings_url(url) {
            if self.pending_newtab_focus_tab.get() == Some(tab_id) {
                self.clear_pending_newtab_focus();
            }
            let html = {
                let cfg = self.config.borrow();
                render_settings_page(
                    &cfg,
                    self.ui.borrow().effective_theme(),
                    &self.settings_section.borrow(),
                    None,
                )
            };
            {
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.last_failed_url = None;
                    tab.url = SETTINGS_URL.to_string();
                    tab.title = "Settings".to_string();
                    tab.is_loading = false;
                    tab.last_active_at = Instant::now();
                }
            }
            if self.active_tab_id.get() == tab_id {
                self.ui
                    .borrow()
                    .toolbar
                    .set_address_text(SETTINGS_URL, true);
                set_window_text(self.hwnd, &format_window_title("Settings", self.is_private));
            }
            self.sync_tab_bar();
            let err_msg = {
                let tabs = self.tabs.borrow();
                tabs.iter()
                    .find(|t| t.id == tab_id)
                    .and_then(|tab| tab.webview.as_ref())
                    .and_then(|wv| wv.navigate_to_settings(&html).err())
                    .map(|e| e.to_string())
            };
            if let Some(msg) = err_msg {
                self.show_error(&msg);
            }
            return;
        }
        if is_history_url(url) {
            if self.pending_newtab_focus_tab.get() == Some(tab_id) {
                self.clear_pending_newtab_focus();
            }
            let html = render_history_page(self.ui.borrow().effective_theme(), "");
            {
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.last_failed_url = None;
                    tab.url = HISTORY_URL.to_string();
                    tab.title = "History".to_string();
                    tab.is_loading = false;
                    tab.last_active_at = Instant::now();
                }
            }
            if self.active_tab_id.get() == tab_id {
                self.ui.borrow().toolbar.set_address_text(HISTORY_URL, true);
                self.sync_star_button(HISTORY_URL);
                set_window_text(self.hwnd, &format_window_title("History", self.is_private));
            }
            self.sync_tab_bar();
            let err_msg = {
                let tabs = self.tabs.borrow();
                tabs.iter()
                    .find(|t| t.id == tab_id)
                    .and_then(|tab| tab.webview.as_ref())
                    .and_then(|wv| wv.navigate_to_history(&html).err())
                    .map(|e| e.to_string())
            };
            if let Some(msg) = err_msg {
                self.show_error(&msg);
            }
            return;
        }
        if is_newtab_url(url) {
            let html = {
                let cfg = self.config.borrow();
                render_newtab_page(
                    &cfg.newtab_links,
                    self.ui.borrow().effective_theme(),
                    self.is_private,
                )
            };
            {
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.last_failed_url = None;
                    tab.url = NEWTAB_URL.to_string();
                    tab.title = "New Tab".to_string();
                    tab.is_loading = false;
                    tab.last_active_at = Instant::now();
                }
            }
            if self.active_tab_id.get() == tab_id {
                self.ui.borrow().toolbar.set_address_text("", true);
                set_window_text(self.hwnd, &format_window_title("New Tab", self.is_private));
                self.pending_newtab_focus_tab.set(Some(tab_id));
                self.schedule_newtab_address_focus(tab_id);
            }
            self.sync_tab_bar();
            let err_msg = {
                let tabs = self.tabs.borrow();
                tabs.iter()
                    .find(|t| t.id == tab_id)
                    .and_then(|tab| tab.webview.as_ref())
                    .and_then(|wv| wv.navigate_to_newtab(&html).err())
                    .map(|e| e.to_string())
            };
            if let Some(msg) = err_msg {
                self.show_error(&msg);
            }
            return;
        }

        if self.pending_newtab_focus_tab.get() == Some(tab_id) {
            self.clear_pending_newtab_focus();
        }

        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.last_failed_url = None;
                tab.url = url.to_string();
                tab.last_active_at = Instant::now();
            }
        }
        if self.active_tab_id.get() == tab_id {
            self.ui.borrow().toolbar.set_address_text(url, true);
        }
        let err_msg = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == tab_id)
                .and_then(|tab| tab.webview.as_ref())
                .and_then(|wv| wv.navigate(url).err())
                .map(|e| e.to_string())
        };
        if let Some(msg) = err_msg {
            self.show_error(&msg);
        }
    }

    fn handle_navigation_failed(
        &self,
        tab_id: u64,
        failed_url: String,
        status: COREWEBVIEW2_WEB_ERROR_STATUS,
    ) {
        if failed_url.trim().is_empty() || !unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            return;
        }
        let still_exists = {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id && !t.is_discarded) {
                tab.last_failed_url = Some(failed_url.clone());
                tab.url = failed_url.clone();
                tab.title = "Can't reach this page".to_string();
                tab.is_loading = false;
                tab.webview
                    .as_ref()
                    .is_some_and(|wv| wv.has_live_controller())
            } else {
                false
            }
        };
        if !still_exists {
            return;
        }

        if self.active_tab_id.get() == tab_id {
            self.ui.borrow().toolbar.set_address_text(&failed_url, true);
            set_window_text(
                self.hwnd,
                &format_window_title("Can't reach this page", self.is_private),
            );
        }
        self.sync_tab_bar();

        let pending = Box::new(PendingErrorPage {
            tab_id,
            failed_url,
            status,
        });
        let ptr = Box::into_raw(pending) as isize;
        if unsafe {
            PostMessageW(
                Some(self.hwnd),
                WM_APP_SHOW_ERROR_PAGE,
                WPARAM(0),
                LPARAM(ptr),
            )
        }
        .is_err()
        {
            drop(unsafe { Box::from_raw(ptr as *mut PendingErrorPage) });
        }
    }

    pub fn show_deferred_error_page(&self, pending: PendingErrorPage) {
        if !unsafe { IsWindow(Some(self.hwnd)) }.as_bool()
            || unsafe { IsIconic(self.hwnd) }.as_bool()
        {
            return;
        }
        if self.active_tab_id.get() != pending.tab_id {
            return;
        }

        let target_wv = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == pending.tab_id)
                .filter(|t| {
                    !t.is_discarded
                        && t.last_failed_url.as_deref() == Some(pending.failed_url.as_str())
                })
                .and_then(|t| t.webview.clone())
                .filter(|wv| wv.has_live_controller())
        };
        let Some(wv) = target_wv else {
            return;
        };

        let html = render_error_page(&pending.failed_url, pending.status);
        if let Err(_err) = wv.show_error_page(&pending.failed_url, &html) {
            #[cfg(debug_assertions)]
            eprintln!("[myna::error_page] deferred error page suppressed: {_err}");
        }
    }

    fn handle_web_message(self: &Rc<Self>, tab_id: u64, msg: &str) {
        if msg == "retry" {
            let retry_url = {
                let tabs = self.tabs.borrow();
                tabs.iter()
                    .find(|t| t.id == tab_id)
                    .and_then(|t| t.last_failed_url.clone())
            };
            if let Some(url) = retry_url {
                self.navigate_tab(tab_id, &url);
            }
        } else if let Some(query) = msg.strip_prefix("search:") {
            let search_engine = self.config.borrow().search_engine.clone();
            if let Some(target) = resolve_navigation_target(query, &search_engine) {
                self.navigate_tab(tab_id, &target);
                self.focus_webview();
            }
        } else if let Some(raw_url) = msg.strip_prefix("navigate:") {
            let search_engine = self.config.borrow().search_engine.clone();
            if let Some(target) = resolve_navigation_target(raw_url, &search_engine) {
                self.navigate_tab(tab_id, &target);
                if !is_newtab_url(&target) {
                    self.focus_webview();
                }
            }
        } else if msg == "set_homepage" {
            {
                let mut cfg = self.config.borrow_mut();
                cfg.homepage = NEWTAB_URL.to_string();
                if let Err(err) = cfg.save() {
                    self.show_error(&format!("Failed to save homepage: {err:#}"));
                }
            }
        } else if msg == "settings:close" {
            self.close_tab(tab_id);
        } else if let Some(section) = msg.strip_prefix("settings:section:") {
            *self.settings_section.borrow_mut() = section.to_string();
        } else if let Some(json_str) = msg.strip_prefix("settings:save:") {
            let apply_result = {
                let mut cfg = self.config.borrow_mut();
                match apply_settings_json(&mut cfg, json_str) {
                    Ok(theme_changed) => cfg
                        .save()
                        .map(|()| theme_changed)
                        .map_err(|e| format!("{e:#}")),
                    Err(err) => Err(err),
                }
            };
            match apply_result {
                Ok(theme_changed) => {
                    let (show_mem, limit_cfg, saver_aggressive) = {
                        let cfg = self.config.borrow();
                        (
                            cfg.show_memory_indicator,
                            cfg.memory_limit.clone(),
                            cfg.memory_saver.aggressive,
                        )
                    };
                    BrowserWebView::set_renderer_process_limit(
                        limit_cfg.effective_renderer_limit(),
                    );
                    let snapshot = self.last_memory_snapshot.borrow().clone();
                    let candidates = self.build_discard_candidates();
                    let (over_limit, auto_ids) = select_tabs_for_limit_discard(
                        &candidates,
                        snapshot.total_mb(),
                        &limit_cfg,
                        saver_aggressive,
                        self.is_private,
                        MAX_DISCARDS_PER_CYCLE,
                    );
                    let label = snapshot.format_pill_label(over_limit);
                    self.memory_over_limit.set(over_limit);
                    let layout_changed = self.ui.borrow().toolbar.set_memory_indicator(
                        show_mem,
                        Some(&label),
                        limit_cfg.enabled,
                        over_limit,
                    );
                    if theme_changed {
                        self.apply_theme();
                    } else if layout_changed {
                        self.layout();
                    }
                    let (auto_hide, hist_policy) = {
                        let cfg = self.config.borrow();
                        (cfg.download.auto_hide_bar, cfg.history.auto_delete.clone())
                    };
                    if !auto_hide {
                        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DOWNLOADS_AUTOHIDE) };
                    }
                    if !self.is_private {
                        if let Some(conn) = self.history_conn.borrow().as_ref() {
                            let _ = prune_old_history(conn, &hist_policy, unix_timestamp_now());
                        }
                    }
                    self.sync_downloads_bar(false);
                    self.push_settings_memory_summary();
                    self.push_settings_downloads_and_history(false);
                    if !auto_ids.is_empty() {
                        let _ = self.discard_tabs_by_ids(&auto_ids);
                    }
                }
                Err(err) => self.show_error(&format!("Failed to save settings: {err}")),
            }
        } else if msg == "settings:request_memory_stats" {
            self.push_settings_memory_summary();
        } else if msg == "settings:request_downloads_and_history" {
            self.push_settings_downloads_and_history(false);
        } else if msg == "settings:change_download_dir" {
            let cur_dir = {
                let cfg = self.config.borrow();
                download_dir(&cfg.download).unwrap_or_default()
            };
            if let Some(picked) = pick_download_folder(self.hwnd, &cur_dir) {
                let picked_str = picked.to_string_lossy().into_owned();
                let resolved_str = {
                    let mut cfg = self.config.borrow_mut();
                    cfg.download.dir = picked_str.clone();
                    let _ = cfg.save();
                    download_dir(&cfg.download)
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| picked_str.clone())
                };
                let payload = serde_json::json!({
                    "dir": picked_str,
                    "resolved": resolved_str,
                });
                let reply = format!("download_dir_picked:{payload}");
                if let Some(wv) = self
                    .tabs
                    .borrow()
                    .iter()
                    .find(|t| t.id == tab_id)
                    .and_then(|t| t.webview.clone())
                {
                    let _ = wv.post_web_message(&reply);
                }
            }
        } else if msg == "settings:open_history_tab" {
            self.open_history();
        } else if let Some(id_str) = msg.strip_prefix("settings:reveal_download:") {
            if let Ok(dl_id) = id_str.trim().parse::<u64>() {
                self.reveal_download_item(dl_id);
            }
        } else if let Some(id_str) = msg.strip_prefix("settings:remove_download:") {
            if let Ok(dl_id) = id_str.trim().parse::<u64>() {
                self.remove_download_from_list(dl_id);
            }
        } else if msg == "settings:clear_downloads" {
            self.clear_completed_downloads();
        } else if msg == "settings:clear_history_confirm" {
            if let Some(conn) = self.history_conn.borrow().as_ref() {
                let _ = clear_history(conn);
            } else if let Ok(conn) = open_history_db() {
                let _ = clear_history(&conn);
            }
            self.push_settings_downloads_and_history(true);
        } else if msg == "settings:check_update" {
            self.check_updates_from_settings(tab_id);
        } else if msg == "settings:discard_now" {
            let count = self.discard_inactive_tabs_now();
            let status = format!("discard_status:{count}");
            let tabs = self.tabs.borrow();
            if let Some(tab) = tabs.iter().find(|t| t.id == tab_id) {
                if let Some(wv) = tab.webview.as_ref() {
                    let _ = wv.post_web_message(&status);
                }
            }
        } else if let Some(json_str) = msg.strip_prefix("settings:clear_data:") {
            #[derive(serde::Deserialize)]
            struct ClearPayload {
                history: bool,
                downloads: bool,
                bookmarks: bool,
            }
            if let Ok(req) = serde_json::from_str::<ClearPayload>(json_str) {
                let mut cleared = Vec::new();
                if req.history {
                    if let Some(conn) = self.history_conn.borrow().as_ref() {
                        let _ = clear_history(conn);
                    } else if let Ok(conn) = open_history_db() {
                        let _ = clear_history(&conn);
                    }
                    cleared.push("history");
                }
                if req.downloads {
                    self.clear_completed_downloads();
                    let _ = clear_persisted_downloads();
                    self.downloads.borrow_mut().retain(|d| d.is_active());
                    self.push_settings_downloads_and_history(false);
                    cleared.push("downloads");
                }
                if req.bookmarks {
                    self.bookmarks.borrow_mut().clear();
                    let _ = save_bookmarks(&[]);
                    let active_url = self.active_tab_url();
                    self.sync_star_button(&active_url);
                    cleared.push("bookmarks");
                }
                if req.history {
                    self.push_settings_downloads_and_history(false);
                }
                let status = if cleared.is_empty() {
                    "clear_data_status:Nothing selected".to_string()
                } else {
                    format!("clear_data_status:Cleared {}", cleared.join(", "))
                };
                if let Some(wv) = self
                    .tabs
                    .borrow()
                    .iter()
                    .find(|t| t.id == tab_id)
                    .and_then(|t| t.webview.clone())
                {
                    let _ = wv.post_web_message(&status);
                }
            }
        } else if let Some(rest) = msg.strip_prefix("history:query:") {
            let mut parts = rest.splitn(3, ':');
            let offset = parts
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let limit = parts
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(300)
                .clamp(1, 500);
            let query = parts.next().unwrap_or("");
            self.send_history_query_response(tab_id, query, limit, offset);
        } else if let Some(id_str) = msg.strip_prefix("history:delete:") {
            if let Ok(id) = id_str.trim().parse::<i64>() {
                if let Some(conn) = self.history_conn.borrow().as_ref() {
                    let _ = delete_history_item(conn, id);
                } else if let Ok(conn) = open_history_db() {
                    let _ = delete_history_item(&conn, id);
                }
                self.send_history_query_response(tab_id, "", 300, 0);
            }
        } else if msg == "history:clear_all" {
            if let Some(conn) = self.history_conn.borrow().as_ref() {
                let _ = clear_history(conn);
            } else if let Ok(conn) = open_history_db() {
                let _ = clear_history(&conn);
            }
            self.send_history_query_response(tab_id, "", 300, 0);
        } else if let Some(url) = msg.strip_prefix("history:open_new_tab:") {
            if let Some(target) =
                resolve_navigation_target(url, &self.config.borrow().search_engine)
            {
                let _ = self.new_tab(&target);
            }
        }
    }

    fn send_history_query_response(&self, tab_id: u64, query: &str, limit: usize, offset: usize) {
        let (rows, total) = if let Some(conn) = self.history_conn.borrow().as_ref() {
            query_history(conn, query, limit, offset).unwrap_or_default()
        } else if let Ok(conn) = open_history_db() {
            query_history(&conn, query, limit, offset).unwrap_or_default()
        } else {
            (Vec::new(), 0)
        };
        let payload = serde_json::json!({
            "offset": offset,
            "total": total,
            "rows": rows,
        });
        let msg = format!("history_data:{payload}");
        if let Some(wv) = self
            .tabs
            .borrow()
            .iter()
            .find(|t| t.id == tab_id)
            .and_then(|t| t.webview.clone())
        {
            let _ = wv.post_web_message(&msg);
        }
    }

    fn active_tab_url(&self) -> String {
        let active_id = self.active_tab_id.get();
        self.tabs
            .borrow()
            .iter()
            .find(|t| t.id == active_id)
            .map(|t| t.url.clone())
            .unwrap_or_default()
    }

    fn check_updates_from_settings(&self, tab_id: u64) {
        let raw_hwnd = self.hwnd.0 as usize;
        std::thread::spawn(move || {
            let outcome = if let Some(available) = check_for_updates() {
                SettingsUpdateOutcome::Available(Box::new(available))
            } else if probe_manifest_reachable() {
                SettingsUpdateOutcome::UpToDate
            } else {
                SettingsUpdateOutcome::Offline
            };
            let target = HWND(raw_hwnd as *mut core::ffi::c_void);
            let result = Box::new(SettingsUpdateCheckResult { tab_id, outcome });
            let ptr = Box::into_raw(result) as isize;
            if unsafe {
                PostMessageW(
                    Some(target),
                    WM_APP_SETTINGS_UPDATE_RESULT,
                    WPARAM(0),
                    LPARAM(ptr),
                )
            }
            .is_err()
            {
                drop(unsafe { Box::from_raw(ptr as *mut SettingsUpdateCheckResult) });
            }
        });
    }

    fn handle_shortcut(self: &Rc<Self>, shortcut: Shortcut) {
        let active_id = self.active_tab_id.get();
        match shortcut {
            Shortcut::Reload => {
                let target_url = {
                    let tabs = self.tabs.borrow();
                    tabs.iter()
                        .find(|t| t.id == active_id)
                        .map(|t| t.url.clone())
                };
                if let Some(url) = target_url {
                    if is_newtab_url(&url) {
                        self.navigate_tab(active_id, NEWTAB_URL);
                    } else if is_settings_url(&url) {
                        self.navigate_tab(active_id, SETTINGS_URL);
                    } else if is_history_url(&url) {
                        self.navigate_tab(active_id, HISTORY_URL);
                    } else {
                        let tabs = self.tabs.borrow();
                        if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
                            if let Some(wv) = tab.webview.as_ref() {
                                let _ = wv.reload();
                            }
                        }
                    }
                }
            }
            Shortcut::Back => {
                let tabs = self.tabs.borrow();
                if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
                    if let Some(wv) = tab.webview.as_ref() {
                        let _ = wv.go_back();
                    }
                }
            }
            Shortcut::Forward => {
                let tabs = self.tabs.borrow();
                if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
                    if let Some(wv) = tab.webview.as_ref() {
                        let _ = wv.go_forward();
                    }
                }
            }
            Shortcut::NewPrivateWindow => (self.on_new_window)(true),
            Shortcut::NewTab => self.new_homepage_tab(),
            Shortcut::CloseTab => self.close_tab(active_id),
            Shortcut::NextTab => self.cycle_tab(1),
            Shortcut::PrevTab => self.cycle_tab(-1),
            Shortcut::SelectTab(idx) => self.select_tab_by_digit(idx),
            Shortcut::OpenExtensions => self.open_extensions(),
            Shortcut::OpenSettings => self.open_settings(),
            Shortcut::ToggleBookmark => self.toggle_current_bookmark(),
            Shortcut::ManageBookmarks => self.open_bookmarks_manager(),
            Shortcut::OpenHistory => self.open_history(),
            Shortcut::OpenDownloads => self.open_downloads_popup(),
            Shortcut::Escape => {
                self.dismiss_extension_popup();
                self.hide_autocomplete();
            }
            #[cfg(debug_assertions)]
            Shortcut::OpenDevTools => {
                let tabs = self.tabs.borrow();
                if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
                    if let Some(wv) = tab.webview.as_ref() {
                        wv.open_dev_tools();
                    }
                }
            }
        }
    }

    pub fn handle_command(self: &Rc<Self>, id: u16) {
        self.hide_autocomplete();
        let is_pinned_click =
            (ID_BTN_PINNED_BASE..ID_BTN_PINNED_BASE + MAX_PINNED_SLOTS as u16).contains(&id);
        if !is_pinned_click {
            self.dismiss_extension_popup();
        }
        let active_id = self.active_tab_id.get();
        match id {
            ID_BTN_BACK | ID_ACCEL_BACK => self.handle_shortcut(Shortcut::Back),
            ID_BTN_FORWARD | ID_ACCEL_FORWARD => self.handle_shortcut(Shortcut::Forward),
            ID_BTN_RELOAD | ID_ACCEL_RELOAD => self.handle_shortcut(Shortcut::Reload),
            ID_ACCEL_FOCUS_ADDRESS => self.focus_address_bar(),
            ID_ACCEL_NEW_PRIVATE => {
                self.handle_shortcut(Shortcut::NewPrivateWindow);
            }
            ID_ACCEL_NEW_TAB => self.handle_shortcut(Shortcut::NewTab),
            ID_ACCEL_CLOSE_TAB => self.handle_shortcut(Shortcut::CloseTab),
            ID_ACCEL_NEXT_TAB => self.handle_shortcut(Shortcut::NextTab),
            ID_ACCEL_PREV_TAB => self.handle_shortcut(Shortcut::PrevTab),
            idx if (ID_ACCEL_TAB_BASE..ID_ACCEL_TAB_BASE + 9).contains(&idx) => {
                self.handle_shortcut(Shortcut::SelectTab(usize::from(idx - ID_ACCEL_TAB_BASE)));
            }
            ID_ACCEL_EXTENSIONS => self.handle_shortcut(Shortcut::OpenExtensions),
            ID_ACCEL_SETTINGS => self.handle_shortcut(Shortcut::OpenSettings),
            ID_BTN_BOOKMARK | ID_ACCEL_BOOKMARK => self.handle_shortcut(Shortcut::ToggleBookmark),
            ID_ACCEL_BOOKMARKS_MANAGE => self.handle_shortcut(Shortcut::ManageBookmarks),
            ID_ACCEL_HISTORY => self.handle_shortcut(Shortcut::OpenHistory),
            ID_ACCEL_DOWNLOADS => self.handle_shortcut(Shortcut::OpenDownloads),
            #[cfg(debug_assertions)]
            ID_ACCEL_DEVTOOLS => self.handle_shortcut(Shortcut::OpenDevTools),
            ID_BTN_HOME => {
                let home = self.config.borrow().homepage.clone();
                self.navigate_tab(active_id, &home);
            }
            ID_BTN_STOP => {
                let updated_state = {
                    let tabs = self.tabs.borrow();
                    tabs.iter()
                        .find(|t| t.id == active_id)
                        .and_then(|tab| tab.webview.as_ref())
                        .map(|wv| {
                            let _ = wv.stop();
                            wv.state()
                        })
                };
                if let Some(state) = updated_state {
                    self.ui.borrow().toolbar.update_navigation_state(state);
                }
            }
            ID_BTN_MENU => {
                let (anchor, effective, dpi) = {
                    let ui = self.ui.borrow();
                    (
                        ui.toolbar.menu_button_screen_rect(),
                        ui.effective_theme(),
                        ui.dpi(),
                    )
                };
                Ui::show_menu_with(self.hwnd, anchor, effective, dpi);
            }
            ID_BTN_EXTENSIONS => self.open_extensions_popup(),
            ID_BTN_MEMORY => self.open_memory_popup(),
            ID_BTN_PINNED_OVERFLOW => self.open_extensions_popup(),
            cmd if (ID_BTN_PINNED_BASE..ID_BTN_PINNED_BASE + MAX_PINNED_SLOTS as u16)
                .contains(&cmd) =>
            {
                self.launch_pinned_extension(usize::from(cmd - ID_BTN_PINNED_BASE));
            }
            cmd if (ID_BTN_PINNED_CTX_BASE..ID_BTN_PINNED_CTX_BASE + MAX_PINNED_SLOTS as u16)
                .contains(&cmd) =>
            {
                self.open_pinned_context_menu(usize::from(cmd - ID_BTN_PINNED_CTX_BASE));
            }
            id if u32::from(id) == ID_MENU_NEW_TAB => self.new_homepage_tab(),
            id if u32::from(id) == ID_MENU_NEW_PRIVATE => (self.on_new_window)(true),
            id if u32::from(id) == ID_MENU_BOOKMARKS => self.open_bookmarks_popup(),
            id if u32::from(id) == ID_MENU_HISTORY => self.open_history(),
            id if u32::from(id) == ID_MENU_DOWNLOADS => self.open_downloads_popup(),
            id if u32::from(id) == ID_MENU_SETTINGS => self.open_settings(),
            id if u32::from(id) == ID_MENU_EXTENSIONS => self.open_extensions(),
            id if u32::from(id) == ID_MENU_ABOUT => Ui::show_about(self.hwnd),
            id if u32::from(id) == ID_MENU_EXIT => {
                let _ = unsafe { DestroyWindow(self.hwnd) };
            }
            _ => {}
        }
    }

    fn toggle_current_bookmark(&self) {
        let active_id = self.active_tab_id.get();
        let (title, url) = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == active_id)
                .map(|t| (t.title.clone(), t.url.clone()))
                .unwrap_or_default()
        };
        if url.trim().is_empty() {
            return;
        }
        let added = {
            let mut bm = self.bookmarks.borrow_mut();
            let res = toggle_bookmark(&mut bm, &title, &url);
            let _ = save_bookmarks(&bm);
            res
        };
        self.ui.borrow().toolbar.set_bookmarked(added);
    }

    fn open_bookmarks_popup(self: &Rc<Self>) {
        let (anchor, effective, dpi) = {
            let ui = self.ui.borrow();
            (
                ui.toolbar.menu_button_screen_rect(),
                ui.effective_theme(),
                ui.dpi(),
            )
        };
        let active_url = self.active_tab_url();
        let mut bm = self.bookmarks.borrow().clone();
        let current_bookmarked = is_bookmarked(&bm, &active_url);
        let action = BookmarksPopup::show(
            self.hwnd,
            anchor,
            &mut bm,
            current_bookmarked,
            effective,
            dpi,
        );
        *self.bookmarks.borrow_mut() = bm;
        self.sync_star_button(&active_url);
        match action {
            Some(BookmarksPopupAction::ToggleCurrent) => self.toggle_current_bookmark(),
            Some(BookmarksPopupAction::ManageAll) => self.open_bookmarks_manager(),
            Some(BookmarksPopupAction::OpenUrl(url)) => {
                let _ = self.new_tab(&url);
            }
            Some(BookmarksPopupAction::ModifiedList) | None => {}
        }
    }

    fn open_bookmarks_manager(self: &Rc<Self>) {
        let (effective, dpi) = {
            let ui = self.ui.borrow();
            (ui.effective_theme(), ui.dpi())
        };
        let mut bm = self.bookmarks.borrow().clone();
        let (_, open_url) = show_bookmarks_manager_dialog(self.hwnd, &mut bm, effective, dpi);
        *self.bookmarks.borrow_mut() = bm;
        let active_url = self.active_tab_url();
        self.sync_star_button(&active_url);
        if let Some(url) = open_url {
            let _ = self.new_tab(&url);
        }
    }

    fn open_history(self: &Rc<Self>) {
        if let Err(err) = self.new_tab(HISTORY_URL) {
            self.show_error(&format!("Failed to open History: {err:#}"));
        }
    }

    fn open_downloads_popup(&self) {
        let (anchor, effective, dpi) = {
            let ui = self.ui.borrow();
            (
                ui.toolbar.menu_button_screen_rect(),
                ui.effective_theme(),
                ui.dpi(),
            )
        };
        let items = self.downloads.borrow().clone();
        match DownloadsPopup::show(self.hwnd, anchor, &items, effective, dpi) {
            Some(DownloadsPopupAction::OpenItem(path)) => open_in_shell(self.hwnd, &path),
            Some(DownloadsPopupAction::RevealItem(path)) => reveal_in_explorer(self.hwnd, &path),
            Some(DownloadsPopupAction::CancelItem(id)) => self.cancel_download_item(id),
            Some(DownloadsPopupAction::OpenFolder) => self.open_downloads_folder(),
            Some(DownloadsPopupAction::ClearCompleted) => self.clear_completed_downloads(),
            None => {}
        }
    }

    fn on_download_starting(
        &self,
        url: String,
        suggested_path: String,
        total_bytes: i64,
        operation: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation,
    ) -> Option<(u64, std::path::PathBuf)> {
        let dl_cfg = self.config.borrow().download.clone();
        let Ok(dir) = download_dir(&dl_cfg) else {
            return None;
        };
        let target_path = if dl_cfg.ask_where_to_save {
            prompt_save_download_as(self.hwnd, &dir, &suggested_path)?
        } else {
            unique_download_path(&dir, &suggested_path)
        };
        let file_name = target_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("download")
            .to_string();
        let id = self.next_download_id.get();
        self.next_download_id.set(id + 1);
        let item = DownloadItem {
            id,
            url,
            file_name,
            target_path: target_path.clone(),
            bytes_received: 0,
            total_bytes,
            state: DownloadState::Pending,
            completed_at: None,
            is_private: self.is_private,
            operation: Some(operation),
        };
        self.downloads.borrow_mut().insert(0, item);
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DOWNLOADS_AUTOHIDE) };
        self.sync_downloads_bar(dl_cfg.show_bar);
        self.push_settings_downloads_and_history(false);
        Some((id, target_path))
    }

    fn on_download_progress(&self, dl_id: u64, bytes_received: i64, total_bytes: i64) {
        {
            let mut list = self.downloads.borrow_mut();
            if let Some(item) = list.iter_mut().find(|d| d.id == dl_id) {
                if item.is_active() {
                    item.state = DownloadState::InProgress;
                }
                item.bytes_received = bytes_received;
                if total_bytes > 0 {
                    item.total_bytes = total_bytes;
                }
            }
        }
        self.sync_downloads_bar(false);
    }

    fn on_download_state_changed(
        &self,
        dl_id: u64,
        state: DownloadState,
        bytes_received: i64,
        total_bytes: i64,
    ) {
        let now_unix = unix_timestamp_now();
        let any_active = {
            let mut list = self.downloads.borrow_mut();
            if let Some(item) = list.iter_mut().find(|d| d.id == dl_id) {
                if item.is_active() {
                    item.state = DownloadState::InProgress;
                }
                item.bytes_received = bytes_received;
                if total_bytes > 0 {
                    item.total_bytes = total_bytes;
                }
                item.state = state;
                if !item.is_active() {
                    item.completed_at = Some(Instant::now());
                    item.operation = None;
                    self.download_times.borrow_mut().insert(dl_id, now_unix);
                }
            }
            if !self.is_private {
                let _ = save_persisted_downloads_with_times(&list, &self.download_times.borrow());
            }
            list.iter().any(|d| d.is_active())
        };
        self.sync_downloads_bar(false);
        self.push_settings_downloads_and_history(false);
        let auto_hide = self.config.borrow().download.auto_hide_bar;
        if any_active || !auto_hide {
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DOWNLOADS_AUTOHIDE) };
        } else {
            unsafe { SetTimer(Some(self.hwnd), TIMER_DOWNLOADS_AUTOHIDE, 5000, None) };
        }
    }

    fn sync_downloads_bar(&self, force_show: bool) {
        let show_bar = self.config.borrow().download.show_bar;
        let items = self.downloads.borrow().clone();
        let has_active = items.iter().any(|d| d.is_active());
        let has_any = !items.is_empty();
        let vis_changed = {
            let ui = self.ui.borrow();
            ui.downloads_bar.set_items(&items);
            if !show_bar {
                ui.downloads_bar.set_visible(false)
            } else if force_show || has_active {
                ui.downloads_bar.set_visible(has_any)
            } else if !has_any {
                ui.downloads_bar.set_visible(false)
            } else {
                false
            }
        };
        if vis_changed {
            self.layout();
        }
    }

    pub fn on_downloads_autohide_timer(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DOWNLOADS_AUTOHIDE) };
        let auto_hide = self.config.borrow().download.auto_hide_bar;
        if !auto_hide {
            return;
        }
        let any_active = self.downloads.borrow().iter().any(|d| d.is_active());
        if !any_active {
            let changed = self.ui.borrow().downloads_bar.set_visible(false);
            if changed {
                self.layout();
            }
        }
    }

    pub fn open_downloads_folder(&self) {
        let dl_cfg = self.config.borrow().download.clone();
        if let Ok(dir) = download_dir(&dl_cfg) {
            open_in_shell(self.hwnd, &dir);
        }
    }

    pub fn remove_download_from_list(&self, dl_id: u64) {
        {
            let mut list = self.downloads.borrow_mut();
            if let Some(pos) = list.iter().position(|d| d.id == dl_id) {
                if list[pos].is_active() {
                    list[pos].cancel();
                }
                list.remove(pos);
            }
            self.download_times.borrow_mut().remove(&dl_id);
            if !self.is_private {
                let _ = save_persisted_downloads_with_times(&list, &self.download_times.borrow());
            }
        }
        self.sync_downloads_bar(false);
        self.push_settings_downloads_and_history(false);
    }

    pub fn clear_completed_downloads(&self) {
        {
            let mut list = self.downloads.borrow_mut();
            list.retain(|d| d.is_active());
            {
                let mut times = self.download_times.borrow_mut();
                times.retain(|id, _| list.iter().any(|d| d.id == *id));
            }
            if !self.is_private {
                let _ = save_persisted_downloads_with_times(&list, &self.download_times.borrow());
            }
        }
        let show_bar = self.config.borrow().download.show_bar;
        let any_active = self.downloads.borrow().iter().any(|d| d.is_active());
        let vis_changed = {
            let ui = self.ui.borrow();
            let list = self.downloads.borrow().clone();
            ui.downloads_bar.set_items(&list);
            ui.downloads_bar.set_visible(show_bar && any_active)
        };
        if vis_changed {
            self.layout();
        }
        self.push_settings_downloads_and_history(false);
    }

    pub fn open_download_item(&self, dl_id: u64) {
        let path = self
            .downloads
            .borrow()
            .iter()
            .find(|d| d.id == dl_id && d.state == DownloadState::Completed)
            .map(|d| d.target_path.clone());
        if let Some(p) = path {
            open_in_shell(self.hwnd, &p);
        }
    }

    pub fn reveal_download_item(&self, dl_id: u64) {
        let path = self
            .downloads
            .borrow()
            .iter()
            .find(|d| d.id == dl_id)
            .map(|d| d.target_path.clone());
        if let Some(p) = path {
            reveal_in_explorer(self.hwnd, &p);
        }
    }

    pub fn cancel_download_item(&self, dl_id: u64) {
        {
            let mut list = self.downloads.borrow_mut();
            if let Some(item) = list.iter_mut().find(|d| d.id == dl_id) {
                item.cancel();
            }
        }
        self.sync_downloads_bar(false);
    }

    fn open_settings(self: &Rc<Self>) {
        if let Err(err) = self.new_tab(SETTINGS_URL) {
            self.show_error(&format!("Failed to open Settings: {err:#}"));
        }
    }

    fn open_extensions(&self) {
        let effective = self.ui.borrow().effective_theme();
        let active_id = self.active_tab_id.get();
        let active_webview = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == active_id)
                .and_then(|t| t.webview.clone())
                .or_else(|| tabs.iter().find_map(|t| t.webview.clone()))
        };
        let mut entries = load_extensions().unwrap_or_else(|_| self.extensions.borrow().clone());
        show_extensions_dialog(self.hwnd, active_webview, &mut entries, effective);
        let (deduped, _) = deduplicate_extensions(&entries);
        let _ = save_extensions(&deduped);
        *self.extensions.borrow_mut() = deduped;
        self.sync_toolbar_extensions();
    }

    fn open_extensions_popup(&self) {
        let (anchor, effective, dpi) = {
            let ui = self.ui.borrow();
            (
                ui.toolbar.extensions_button_screen_rect(),
                ui.effective_theme(),
                ui.dpi(),
            )
        };
        let active_id = self.active_tab_id.get();
        let active_webview = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == active_id)
                .and_then(|t| t.webview.clone())
                .or_else(|| tabs.iter().find_map(|t| t.webview.clone()))
        };
        let mut entries = load_extensions().unwrap_or_else(|_| self.extensions.borrow().clone());
        let open_manage = ExtensionsPopup::show(
            self.hwnd,
            anchor,
            active_webview,
            &mut entries,
            effective,
            dpi,
        );
        let (deduped, _) = deduplicate_extensions(&entries);
        let _ = save_extensions(&deduped);
        *self.extensions.borrow_mut() = deduped;
        self.sync_toolbar_extensions();
        if open_manage {
            self.open_extensions();
        }
    }

    fn sync_toolbar_extensions(&self) {
        let entries = self.extensions.borrow();
        if self.is_private {
            let disabled: Vec<ExtensionEntry> = entries
                .iter()
                .cloned()
                .map(|mut e| {
                    e.enabled = false;
                    e
                })
                .collect();
            self.ui.borrow().toolbar.set_pinned_extensions(&disabled);
        } else {
            self.ui.borrow().toolbar.set_pinned_extensions(&entries);
        }
    }

    fn launch_pinned_extension(self: &Rc<Self>, slot_idx: usize) {
        if self.is_private {
            return;
        }
        let already_same = self
            .ext_popup_overlay
            .borrow()
            .as_ref()
            .is_some_and(|o| o.slot_idx() == slot_idx);
        self.dismiss_extension_popup();
        if already_same {
            return;
        }

        let entries = load_extensions().unwrap_or_else(|_| self.extensions.borrow().clone());
        let Some(entry) = entries.iter().filter(|e| e.pinned).nth(slot_idx).cloned() else {
            return;
        };
        if !entry.enabled {
            return;
        }

        if let Some(popup_url) = resolve_popup_url(&entry) {
            self.open_extension_popup_overlay(slot_idx, &popup_url);
            return;
        }

        match resolve_launch_target(&entry) {
            Some(ExtensionLaunchTarget::Url(url)) => self.open_extension_url(&url),
            Some(ExtensionLaunchTarget::Folder(dir)) => {
                let wide_dir = to_wide(&dir.to_string_lossy());
                unsafe {
                    ShellExecuteW(
                        Some(self.hwnd),
                        w!("open"),
                        PCWSTR(wide_dir.as_ptr()),
                        None,
                        None,
                        SW_SHOWNORMAL,
                    );
                }
            }
            None => {}
        }
    }

    fn open_extension_popup_overlay(self: &Rc<Self>, slot_idx: usize, popup_url: &str) {
        let (anchor, effective, dpi) = {
            let ui = self.ui.borrow();
            let Some(anchor) = ui.toolbar.pinned_button_screen_rect(slot_idx) else {
                self.open_extension_url(popup_url);
                return;
            };
            (anchor, ui.effective_theme(), ui.dpi())
        };

        let active_id = self.active_tab_id.get();
        let shared_env = self.shared_env.borrow().clone().or_else(|| {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == active_id)
                .and_then(|t| t.webview.as_ref().and_then(|w| w.environment()))
                .or_else(|| {
                    tabs.iter()
                        .find_map(|t| t.webview.as_ref().and_then(|w| w.environment()))
                })
        });
        let scheme = to_webview_color_scheme(effective);

        let app_dismiss = Rc::downgrade(self);
        let on_dismiss = Rc::new(move || {
            if let Some(app) = app_dismiss.upgrade() {
                let _ = app.ext_popup_overlay.borrow_mut().take();
            }
        });
        let app_fallback = Rc::downgrade(self);
        let on_fallback = Rc::new(move |url: String| {
            if let Some(app) = app_fallback.upgrade() {
                app.open_extension_url(&url);
            }
        });

        match ExtensionPopupWindow::create(
            self.hwnd,
            slot_idx,
            anchor,
            popup_url.to_string(),
            shared_env,
            scheme,
            effective,
            dpi,
            on_dismiss,
            on_fallback,
        ) {
            Ok(overlay) => {
                *self.ext_popup_overlay.borrow_mut() = Some(overlay);
            }
            Err(_) => {
                self.open_extension_url(popup_url);
            }
        }
    }

    fn open_extension_url(self: &Rc<Self>, target_url: &str) {
        let normalized = target_url.trim_end_matches('/');
        let existing_id = self
            .tabs
            .borrow()
            .iter()
            .find(|t| t.url.trim_end_matches('/').eq_ignore_ascii_case(normalized))
            .map(|t| t.id);

        if let Some(tab_id) = existing_id {
            self.switch_to_tab(tab_id);
        } else if let Err(err) = self.new_tab(target_url) {
            self.show_error(&format!("Failed to open extension page: {err:#}"));
        }
    }

    fn open_pinned_context_menu(self: &Rc<Self>, slot_idx: usize) {
        if self.is_private {
            return;
        }
        let (anchor, effective, dpi) = {
            let ui = self.ui.borrow();
            let Some(anchor) = ui.toolbar.pinned_button_screen_rect(slot_idx) else {
                return;
            };
            (anchor, ui.effective_theme(), ui.dpi())
        };

        let mut entries = load_extensions().unwrap_or_else(|_| self.extensions.borrow().clone());
        let Some((entry_idx, entry)) = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.pinned)
            .nth(slot_idx)
            .map(|(idx, e)| (idx, e.clone()))
        else {
            return;
        };

        let mut options = Vec::new();
        if entry.has_popup && entry.enabled {
            options.push(PopupOption {
                id: 1,
                label: "Open popup",
                selected: false,
            });
        }
        if entry.has_options && entry.enabled {
            options.push(PopupOption {
                id: 2,
                label: "Open options",
                selected: false,
            });
        }
        options.push(PopupOption {
            id: 3,
            label: "Unpin from toolbar",
            selected: false,
        });
        options.push(PopupOption {
            id: 4,
            label: "Remove extension",
            selected: false,
        });

        let card_w = (196 * dpi as i32) / 96;
        let Some(choice) =
            PopupMenu::show_picker(self.hwnd, anchor, card_w, effective, dpi, &options)
        else {
            return;
        };

        match choice {
            1 => {
                if let Some(url) = resolve_popup_url(&entry) {
                    self.open_extension_url(&url);
                }
            }
            2 => {
                if let Some(url) = resolve_options_url(&entry) {
                    self.open_extension_url(&url);
                }
            }
            3 => {
                if let Some(target) = entries.get_mut(entry_idx) {
                    target.pinned = false;
                }
                if let Err(err) = save_extensions(&entries) {
                    self.show_error(&format!("Failed to save extensions manifest: {err:#}"));
                }
                *self.extensions.borrow_mut() = entries;
                self.sync_toolbar_extensions();
            }
            4 => {
                let active_id = self.active_tab_id.get();
                let active_webview = {
                    let tabs = self.tabs.borrow();
                    tabs.iter()
                        .find(|t| t.id == active_id)
                        .and_then(|t| t.webview.clone())
                        .or_else(|| tabs.iter().find_map(|t| t.webview.clone()))
                };
                if let Some(wv) = active_webview {
                    let flag = Rc::new(Cell::new(false));
                    let flag_cb = Rc::clone(&flag);
                    EnvironmentExtensions::remove_extension(&wv, &entry.id, move |_| {
                        flag_cb.set(true);
                    });
                    let mut msg = MSG::default();
                    while !flag.get() && unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
                        let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
                        if res.0 <= 0 {
                            break;
                        }
                        let _ = unsafe { TranslateMessage(&msg) };
                        unsafe { DispatchMessageW(&msg) };
                    }
                }
                let _ = remove_extension_files(&entry);
                if entry_idx < entries.len() {
                    entries.remove(entry_idx);
                }
                if let Err(err) = save_extensions(&entries) {
                    self.show_error(&format!("Failed to save extensions manifest: {err:#}"));
                }
                *self.extensions.borrow_mut() = entries;
                self.sync_toolbar_extensions();
            }
            _ => {}
        }
    }

    fn apply_theme(&self) {
        let theme_setting = self.config.borrow().theme;
        #[cfg(debug_assertions)]
        eprintln!("[myna::theme] apply_theme start: setting={theme_setting:?}");

        let effective = {
            let mut ui = self.ui.borrow_mut();
            ui.apply_theme(self.hwnd, theme_setting)
        };
        #[cfg(debug_assertions)]
        eprintln!("[myna::theme] chrome palette updated: effective={effective:?}");

        let dpi = self.ui.borrow().dpi();
        if let Some(ac) = &self.autocomplete {
            ac.set_theme(effective, dpi);
        }
        let scheme = to_webview_color_scheme(effective);
        if let Some(overlay) = self.ext_popup_overlay.borrow().as_ref() {
            overlay.set_preferred_color_scheme(scheme);
        }
        let newtab_html = {
            let cfg = self.config.borrow();
            render_newtab_page(&cfg.newtab_links, effective, self.is_private)
        };
        let settings_theme_msg = if effective.is_dark() {
            "theme_changed:dark"
        } else {
            "theme_changed:light"
        };
        // Clone WebView handles out before iterating so `self.tabs` is never borrowed across COM calls.
        let active_webviews: Vec<(String, BrowserWebView)> = self
            .tabs
            .borrow()
            .iter()
            .filter_map(|t| t.webview.clone().map(|wv| (t.url.clone(), wv)))
            .collect();
        for (url, wv) in active_webviews {
            wv.set_preferred_color_scheme(scheme);
            if is_newtab_url(&url) {
                let _ = wv.navigate_to_newtab(&newtab_html);
            } else if is_settings_url(&url) || is_history_url(&url) {
                let _ = wv.post_web_message(settings_theme_msg);
            }
        }
        #[cfg(debug_assertions)]
        eprintln!("[myna::theme] apply_theme complete");
    }

    pub fn close(&self) {
        self.memory_sampler_stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.memory_sampler_thread.borrow_mut().take() {
            let _ = handle.join();
        }
        let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_DOWNLOADS_AUTOHIDE) };
        self.clear_pending_newtab_focus();
        self.dismiss_extension_popup();
        if let Some(ac) = &self.autocomplete {
            ac.close();
        }
        let tabs = std::mem::take(&mut *self.tabs.borrow_mut());
        *self.shared_env.borrow_mut() = None;
        self.active_tab_id.set(0);
        for tab in tabs {
            if let Some(wv) = tab.webview {
                wv.close();
            }
        }
        self.sync_memory_browser_pids();
    }

    fn show_error(&self, message: &str) {
        let title = to_wide("Myna - Error");
        let body = to_wide(message);
        unsafe {
            MessageBoxW(
                Some(self.hwnd),
                PCWSTR(body.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

fn format_address_display(url: &str) -> &str {
    if is_newtab_url(url) {
        ""
    } else {
        url
    }
}

fn format_window_title(page_title: &str, is_private: bool) -> String {
    let suffix = if is_private { "Myna (Private)" } else { "Myna" };
    let trimmed = page_title.trim();
    let title = if trimmed.is_empty() {
        "New Tab"
    } else {
        trimmed
    };
    format!("{title} - {suffix}")
}

fn next_tab_index(len: usize, current_idx: usize, delta: isize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(((current_idx as isize + delta).rem_euclid(len as isize)) as usize)
}

fn resolve_digit_tab_index(len: usize, digit_index: usize) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if digit_index == 8 {
        Some(len - 1)
    } else if digit_index < len {
        Some(digit_index)
    } else {
        None
    }
}

fn to_webview_color_scheme(effective: EffectiveTheme) -> PreferredColorScheme {
    match effective {
        EffectiveTheme::Light => PreferredColorScheme::Light,
        EffectiveTheme::Dark => PreferredColorScheme::Dark,
    }
}

fn should_auto_focus_newtab(
    pending_tab_id: Option<u64>,
    target_tab_id: u64,
    is_newtab: bool,
    minimized: bool,
    active_window: bool,
) -> bool {
    pending_tab_id == Some(target_tab_id) && is_newtab && !minimized && active_window
}

fn spawn_memory_sampler(
    hwnd: HWND,
    browser_pids: Arc<Mutex<Vec<u32>>>,
    stop_flag: Arc<AtomicBool>,
) -> JoinHandle<()> {
    let raw_hwnd = hwnd.0 as usize;
    std::thread::spawn(move || {
        let mut last_sample = Instant::now() - MEMORY_SAMPLE_INTERVAL;
        let mut last_saver_check = Instant::now();
        while !stop_flag.load(Ordering::Relaxed) {
            let target = HWND(raw_hwnd as *mut core::ffi::c_void);
            if last_sample.elapsed() >= MEMORY_SAMPLE_INTERVAL {
                last_sample = Instant::now();
                let pids = browser_pids.lock().map(|g| g.clone()).unwrap_or_default();
                let snapshot = collect_memory_snapshot(&pids);
                let ptr = Box::into_raw(Box::new(snapshot)) as isize;
                if unsafe {
                    PostMessageW(Some(target), WM_APP_MEMORY_UPDATE, WPARAM(0), LPARAM(ptr))
                }
                .is_err()
                {
                    drop(unsafe { Box::from_raw(ptr as *mut MemorySnapshot) });
                    break;
                }
            }
            if last_saver_check.elapsed() >= MEMORY_SAVER_CHECK_INTERVAL {
                last_saver_check = Instant::now();
                if unsafe {
                    PostMessageW(Some(target), WM_APP_MEMORY_SAVER_TICK, WPARAM(0), LPARAM(0))
                }
                .is_err()
                {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })
}

struct WinHttpGuard(*mut core::ffi::c_void);

impl Drop for WinHttpGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// Probes whether the update manifest URL responds with HTTP 2xx within 5s so `myna://settings`
/// can distinguish "You're up to date" from "Could not check for updates (offline)" without
/// modifying `crate::updater::check_for_updates()`.
fn probe_manifest_reachable() -> bool {
    let raw_url = std::env::var("MYNA_UPDATE_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_MANIFEST_URL.to_string());
    let Ok(parsed) = url::Url::parse(&raw_url) else {
        return false;
    };
    let is_https = match parsed.scheme() {
        "https" => true,
        "http" => false,
        _ => return false,
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let port = parsed.port_or_known_default().unwrap_or(443);
    let mut path = parsed.path().to_string();
    if path.is_empty() {
        path.push('/');
    }
    if let Some(q) = parsed.query() {
        path.push('?');
        path.push_str(q);
    }

    let agent_w = to_wide("Myna/1.0");
    let host_w = to_wide(host);
    let verb_w = to_wide("GET");
    let path_w = to_wide(&path);

    unsafe {
        let session = WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return false;
        }
        let _gs = WinHttpGuard(session);
        let _ = WinHttpSetTimeouts(session, 5000, 5000, 5000, 5000);

        let connect = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), port, 0);
        if connect.is_null() {
            return false;
        }
        let _gc = WinHttpGuard(connect);

        let flags = if is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = WinHttpOpenRequest(
            connect,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if request.is_null() {
            return false;
        }
        let _gr = WinHttpGuard(request);

        let redirect_policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        let _ = WinHttpSetOption(
            Some(request),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&redirect_policy.to_ne_bytes()),
        );

        if WinHttpSendRequest(request, None, None, 0, 0, 0).is_err()
            || WinHttpReceiveResponse(request, std::ptr::null_mut()).is_err()
        {
            return false;
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .is_err()
        {
            return false;
        }
        (200..300).contains(&status)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        format_address_display, format_window_title, next_tab_index, resolve_digit_tab_index,
        should_auto_focus_newtab,
    };

    #[test]
    fn formats_address_display_empty_on_newtab() {
        assert_eq!(format_address_display("myna://newtab"), "");
        assert_eq!(format_address_display("about:newtab"), "");
        assert_eq!(
            format_address_display("https://github.com/"),
            "https://github.com/"
        );
    }

    #[test]
    fn formats_normal_and_private_titles() {
        assert_eq!(format_window_title("", false), "New Tab - Myna");
        assert_eq!(
            format_window_title("DuckDuckGo", false),
            "DuckDuckGo - Myna"
        );
        assert_eq!(format_window_title("", true), "New Tab - Myna (Private)");
        assert_eq!(
            format_window_title("DuckDuckGo", true),
            "DuckDuckGo - Myna (Private)"
        );
    }

    #[test]
    fn cycles_and_selects_tabs_correctly() {
        assert_eq!(next_tab_index(3, 2, 1), Some(0));
        assert_eq!(next_tab_index(3, 0, -1), Some(2));
        assert_eq!(next_tab_index(0, 0, 1), None);

        assert_eq!(resolve_digit_tab_index(4, 0), Some(0));
        assert_eq!(resolve_digit_tab_index(4, 3), Some(3));
        assert_eq!(resolve_digit_tab_index(4, 4), None);
        assert_eq!(resolve_digit_tab_index(4, 8), Some(3));
    }

    #[test]
    fn auto_focus_newtab_respects_pending_minimized_and_active_guards() {
        assert!(should_auto_focus_newtab(Some(2), 2, true, false, true));
        assert!(!should_auto_focus_newtab(None, 2, true, false, true));
        assert!(!should_auto_focus_newtab(Some(1), 2, true, false, true));
        assert!(!should_auto_focus_newtab(Some(2), 2, false, false, true));
        assert!(!should_auto_focus_newtab(Some(2), 2, true, true, true));
        assert!(!should_auto_focus_newtab(Some(2), 2, true, false, false));
    }
}
