use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Once;

use anyhow::Result;
use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_ERROR_STATUS;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, HDC};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, DispatchMessageW, GetAncestor, GetMessageW, IsIconic, IsWindow, MessageBoxW,
    PostMessageW, TranslateMessage, GA_ROOT, MB_ICONERROR, MB_OK, MSG, SW_SHOWNORMAL, WM_APP,
};

use crate::config::{webview_user_data_dir, Config, Theme};
use crate::error_page::render_error_page;
use crate::extensions::{
    load_extensions, remove_extension_files, resolve_launch_target, resolve_options_url,
    resolve_popup_url, save_extensions, ExtensionEntry, ExtensionLaunchTarget,
};
use crate::newtab::render_newtab_page;
use crate::ui::extension_popup_window::ExtensionPopupWindow;
use crate::ui::extensions_dialog::show_extensions_dialog;
use crate::ui::extensions_popup::ExtensionsPopup;
use crate::ui::popup_menu::{PopupMenu, PopupOption};
use crate::ui::settings_dialog::show_settings_dialog;
use crate::ui::tab_bar::TabBarItem;
use crate::ui::theme::EffectiveTheme;
use crate::ui::toolbar::{
    ID_BTN_BACK, ID_BTN_EXTENSIONS, ID_BTN_FORWARD, ID_BTN_HOME, ID_BTN_MENU, ID_BTN_PINNED_BASE,
    ID_BTN_PINNED_CTX_BASE, ID_BTN_PINNED_OVERFLOW, ID_BTN_RELOAD, ID_BTN_STOP, MAX_PINNED_SLOTS,
};
use crate::ui::update_dialog::{show_update_dialog, UpdateDialogAction};
use crate::ui::{
    Ui, ID_MENU_ABOUT, ID_MENU_EXIT, ID_MENU_EXTENSIONS, ID_MENU_NEW_PRIVATE, ID_MENU_NEW_TAB,
    ID_MENU_SETTINGS,
};
use crate::updater::{check_for_updates, AvailableUpdate};
use crate::util::{is_newtab_url, resolve_navigation_target, set_window_text, to_wide, NEWTAB_URL};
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
pub const WM_APP_UPDATE_AVAILABLE: u32 = WM_APP + 20;

static STARTUP_UPDATE_CHECK_ONCE: Once = Once::new();

pub struct Tab {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub webview: BrowserWebView,
    pub is_loading: bool,
    pub last_failed_url: Option<String>,
}

pub struct App {
    hwnd: HWND,
    is_private: bool,
    config: Rc<RefCell<Config>>,
    ui: RefCell<Ui>,
    tabs: RefCell<Vec<Tab>>,
    active_tab_id: Cell<u64>,
    next_tab_id: Cell<u64>,
    extensions: Rc<RefCell<Vec<ExtensionEntry>>>,
    startup_ext_synced: Cell<bool>,
    ext_popup_overlay: RefCell<Option<ExtensionPopupWindow>>,
    on_new_window: Rc<dyn Fn(bool)>,
}

impl App {
    pub fn create(
        hwnd: HWND,
        config: Rc<RefCell<Config>>,
        is_private: bool,
        on_new_window: Rc<dyn Fn(bool)>,
    ) -> Result<Rc<Self>> {
        let theme_setting = config.borrow().theme;
        let ui = Ui::create(hwnd, theme_setting)?;
        let extensions = Rc::new(RefCell::new(load_extensions().unwrap_or_default()));
        let app = Rc::new(Self {
            hwnd,
            is_private,
            config,
            ui: RefCell::new(ui),
            tabs: RefCell::new(Vec::new()),
            active_tab_id: Cell::new(0),
            next_tab_id: Cell::new(1),
            extensions,
            startup_ext_synced: Cell::new(false),
            ext_popup_overlay: RefCell::new(None),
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

        let user_data_dir = webview_user_data_dir().ok();
        let initial_scheme = to_webview_color_scheme(self.ui.borrow().effective_theme());
        let callbacks = self.build_tab_callbacks(tab_id);
        let shared_env = self
            .tabs
            .borrow()
            .first()
            .and_then(|t| t.webview.environment());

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
                        *exts_ref.borrow_mut() = updated.clone();
                        if let Err(err) = save_extensions(&updated) {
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

        let is_newtab = is_newtab_url(initial_url);
        let wv = if is_newtab {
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
        } else {
            BrowserWebView::create_with_shared_env(
                self.hwnd,
                user_data_dir,
                shared_env,
                initial_url.to_string(),
                initial_scheme,
                self.is_private,
                startup_sync,
                callbacks,
            )?
        };
        wv.set_bounds(bounds.left, bounds.top, bounds.right, bounds.bottom);

        let prev_active = self.active_tab_id.get();
        if prev_active != 0 {
            let tabs = self.tabs.borrow();
            if let Some(prev) = tabs.iter().find(|t| t.id == prev_active) {
                prev.webview.set_visible(false);
            }
        }

        self.tabs.borrow_mut().push(Tab {
            id: tab_id,
            title: if is_newtab {
                "New Tab".to_string()
            } else {
                String::new()
            },
            url: if is_newtab {
                NEWTAB_URL.to_string()
            } else {
                initial_url.to_string()
            },
            webview: wv,
            is_loading: !is_newtab,
            last_failed_url: None,
        });

        self.switch_to_tab(tab_id);
        Ok(())
    }

    fn build_tab_callbacks(self: &Rc<Self>, tab_id: u64) -> WebViewCallbacks {
        let app_ready = Rc::downgrade(self);
        let app_error = Rc::downgrade(self);
        let app_url = Rc::downgrade(self);
        let app_title = Rc::downgrade(self);
        let app_state = Rc::downgrade(self);
        let app_failed = Rc::downgrade(self);
        let app_msg = Rc::downgrade(self);
        let app_focus = Rc::downgrade(self);
        let app_shortcut = Rc::downgrade(self);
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
            on_got_focus: Some(Rc::new(move || {
                if let Some(app) = app_got_focus.upgrade() {
                    app.dismiss_extension_popup();
                }
            })),
            on_lost_focus: None,
        }
    }

    fn on_tab_ready(&self, tab_id: u64) {
        if self.active_tab_id.get() == tab_id {
            self.layout();
        } else {
            let tabs = self.tabs.borrow();
            if let Some(tab) = tabs.iter().find(|t| t.id == tab_id) {
                tab.webview.set_visible(false);
            }
        }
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

    fn on_tab_url_changed(&self, tab_id: u64, url: String) {
        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.url = url.clone();
            }
        }
        if self.active_tab_id.get() == tab_id {
            self.ui
                .borrow()
                .toolbar
                .set_address_text(format_address_display(&url), false);
        }
    }

    fn on_tab_title_changed(&self, tab_id: u64, title: String) {
        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.title = title.clone();
            }
        }
        self.sync_tab_bar();
        if self.active_tab_id.get() == tab_id {
            set_window_text(self.hwnd, &format_window_title(&title, self.is_private));
        }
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

    pub fn switch_to_tab(&self, tab_id: u64) {
        self.dismiss_extension_popup();
        let old_id = self.active_tab_id.get();
        let bounds = self.ui.borrow().webview_bounds(self.hwnd);

        let target_info = {
            let tabs = self.tabs.borrow();
            let Some(target) = tabs.iter().find(|t| t.id == tab_id) else {
                return;
            };
            if old_id != 0 && old_id != tab_id {
                if let Some(old_tab) = tabs.iter().find(|t| t.id == old_id) {
                    old_tab.webview.set_visible(false);
                }
            }
            target
                .webview
                .set_bounds(bounds.left, bounds.top, bounds.right, bounds.bottom);
            target.webview.set_visible(true);
            let mut nav_state = target.webview.state();
            nav_state.is_loading = target.is_loading;
            (target.url.clone(), target.title.clone(), nav_state)
        };

        self.active_tab_id.set(tab_id);
        self.ui
            .borrow()
            .toolbar
            .set_address_text(format_address_display(&target_info.0), true);
        self.ui
            .borrow()
            .toolbar
            .update_navigation_state(target_info.2);
        set_window_text(
            self.hwnd,
            &format_window_title(&target_info.1, self.is_private),
        );
        self.sync_tab_bar();
    }

    pub fn close_tab(&self, tab_id: u64) {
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

        removed.webview.close();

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

    fn cycle_tab(&self, delta: isize) {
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

    fn select_tab_by_digit(&self, digit_index: usize) {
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
        let active_wv = tabs.iter().find(|t| t.id == active_id).map(|t| &t.webview);
        self.ui.borrow().layout(self.hwnd, active_wv);
    }

    pub fn on_dpi_changed(&self, new_dpi: u32) {
        self.ui.borrow_mut().update_dpi(self.hwnd, new_dpi);
        self.layout();
    }

    pub fn on_window_moved(&self) {
        self.dismiss_extension_popup();
        let active_id = self.active_tab_id.get();
        let tabs = self.tabs.borrow();
        if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
            tab.webview.notify_position_changed();
        }
    }

    pub fn on_window_deactivated(&self, activating_hwnd: HWND) {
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
                    tab.webview
                        .set_bounds(bounds.left, bounds.top, bounds.right, bounds.bottom);
                    tab.webview.notify_position_changed();
                    tab.webview.set_visible(true);
                } else {
                    tab.webview.set_visible(false);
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
            tab.webview.focus();
        }
    }

    pub fn focus_address_bar(&self) {
        self.ui.borrow().toolbar.focus_address_bar();
    }

    pub fn navigate_from_address_bar(&self) {
        let raw = self.ui.borrow().toolbar.address_text();
        let search_engine = self.config.borrow().search_engine.clone();
        let Some(target) = resolve_navigation_target(&raw, &search_engine) else {
            return;
        };

        let active_id = self.active_tab_id.get();
        self.navigate_tab(active_id, &target);
        self.focus_webview();
    }

    fn navigate_tab(&self, tab_id: u64, url: &str) {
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
                }
            }
            if self.active_tab_id.get() == tab_id {
                self.ui.borrow().toolbar.set_address_text("", true);
                set_window_text(self.hwnd, &format_window_title("New Tab", self.is_private));
            }
            self.sync_tab_bar();
            let err_msg = {
                let tabs = self.tabs.borrow();
                tabs.iter()
                    .find(|t| t.id == tab_id)
                    .and_then(|tab| tab.webview.navigate_to_newtab(&html).err())
                    .map(|e| e.to_string())
            };
            if let Some(msg) = err_msg {
                self.show_error(&msg);
            }
            return;
        }

        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.last_failed_url = None;
                tab.url = url.to_string();
            }
        }
        if self.active_tab_id.get() == tab_id {
            self.ui.borrow().toolbar.set_address_text(url, true);
        }
        let err_msg = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == tab_id)
                .and_then(|tab| tab.webview.navigate(url).err())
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
        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.last_failed_url = Some(failed_url.clone());
                tab.url = failed_url.clone();
                tab.title = "Can't reach this page".to_string();
                tab.is_loading = false;
            }
        }

        if self.active_tab_id.get() == tab_id {
            self.ui.borrow().toolbar.set_address_text(&failed_url, true);
            set_window_text(
                self.hwnd,
                &format_window_title("Can't reach this page", self.is_private),
            );
        }
        self.sync_tab_bar();

        let html = render_error_page(&failed_url, status);
        let err_msg = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == tab_id)
                .and_then(|tab| tab.webview.show_error_page(&failed_url, &html).err())
                .map(|e| e.to_string())
        };
        if let Some(msg) = err_msg {
            self.show_error(&msg);
        }
    }

    fn handle_web_message(&self, tab_id: u64, msg: &str) {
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
                self.focus_webview();
            }
        } else if msg == "set_homepage" {
            {
                let mut cfg = self.config.borrow_mut();
                cfg.homepage = NEWTAB_URL.to_string();
                if let Err(err) = cfg.save() {
                    self.show_error(&format!("Failed to save homepage: {err:#}"));
                }
            }
        }
    }

    fn handle_shortcut(self: &Rc<Self>, shortcut: Shortcut) {
        let active_id = self.active_tab_id.get();
        match shortcut {
            Shortcut::Reload => {
                let is_nt = {
                    let tabs = self.tabs.borrow();
                    tabs.iter()
                        .find(|t| t.id == active_id)
                        .is_some_and(|t| is_newtab_url(&t.url))
                };
                if is_nt {
                    self.navigate_tab(active_id, NEWTAB_URL);
                } else {
                    let tabs = self.tabs.borrow();
                    if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
                        let _ = tab.webview.reload();
                    }
                }
            }
            Shortcut::Back => {
                let tabs = self.tabs.borrow();
                if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
                    let _ = tab.webview.go_back();
                }
            }
            Shortcut::Forward => {
                let tabs = self.tabs.borrow();
                if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
                    let _ = tab.webview.go_forward();
                }
            }
            Shortcut::NewPrivateWindow => (self.on_new_window)(true),
            Shortcut::NewTab => self.new_homepage_tab(),
            Shortcut::CloseTab => self.close_tab(active_id),
            Shortcut::NextTab => self.cycle_tab(1),
            Shortcut::PrevTab => self.cycle_tab(-1),
            Shortcut::SelectTab(idx) => self.select_tab_by_digit(idx),
            Shortcut::OpenExtensions => self.open_extensions(),
            Shortcut::Escape => self.dismiss_extension_popup(),
            #[cfg(debug_assertions)]
            Shortcut::OpenDevTools => {
                let tabs = self.tabs.borrow();
                if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
                    tab.webview.open_dev_tools();
                }
            }
        }
    }

    pub fn handle_command(self: &Rc<Self>, id: u16) {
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
            #[cfg(debug_assertions)]
            ID_ACCEL_DEVTOOLS => self.handle_shortcut(Shortcut::OpenDevTools),
            ID_BTN_HOME => {
                let home = self.config.borrow().homepage.clone();
                self.navigate_tab(active_id, &home);
            }
            ID_BTN_STOP => {
                let updated_state = {
                    let tabs = self.tabs.borrow();
                    tabs.iter().find(|t| t.id == active_id).map(|tab| {
                        let _ = tab.webview.stop();
                        tab.webview.state()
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
            id if u32::from(id) == ID_MENU_SETTINGS => self.open_settings(),
            id if u32::from(id) == ID_MENU_EXTENSIONS => self.open_extensions(),
            id if u32::from(id) == ID_MENU_ABOUT => Ui::show_about(self.hwnd),
            id if u32::from(id) == ID_MENU_EXIT => {
                let _ = unsafe { DestroyWindow(self.hwnd) };
            }
            _ => {}
        }
    }

    fn open_settings(&self) {
        let current = self.config.borrow().clone();
        let effective = self.ui.borrow().effective_theme();
        let Some(updated) = show_settings_dialog(self.hwnd, &current, effective) else {
            return;
        };

        if let Err(err) = updated.save() {
            self.show_error(&format!("Failed to save settings: {err:#}"));
            return;
        }
        *self.config.borrow_mut() = updated;
        self.apply_theme();
    }

    fn open_extensions(&self) {
        let effective = self.ui.borrow().effective_theme();
        let active_id = self.active_tab_id.get();
        let active_webview = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == active_id)
                .map(|t| t.webview.clone())
        };
        let mut entries = load_extensions().unwrap_or_else(|_| self.extensions.borrow().clone());
        show_extensions_dialog(self.hwnd, active_webview, &mut entries, effective);
        *self.extensions.borrow_mut() = entries;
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
                .map(|t| t.webview.clone())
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
        *self.extensions.borrow_mut() = entries;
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
        let shared_env = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|t| t.id == active_id)
                .or_else(|| tabs.first())
                .and_then(|t| t.webview.environment())
        };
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
                        .map(|t| t.webview.clone())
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
        let effective = self.ui.borrow_mut().apply_theme(self.hwnd, theme_setting);
        let scheme = to_webview_color_scheme(effective);
        if let Some(overlay) = self.ext_popup_overlay.borrow().as_ref() {
            overlay.set_preferred_color_scheme(scheme);
        }
        let html = render_newtab_page(
            &self.config.borrow().newtab_links,
            effective,
            self.is_private,
        );
        for tab in self.tabs.borrow().iter() {
            tab.webview.set_preferred_color_scheme(scheme);
            if is_newtab_url(&tab.url) {
                let _ = tab.webview.navigate_to_newtab(&html);
            }
        }
    }

    pub fn close(&self) {
        self.dismiss_extension_popup();
        let tabs = std::mem::take(&mut *self.tabs.borrow_mut());
        self.active_tab_id.set(0);
        for tab in tabs {
            tab.webview.close();
        }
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

#[cfg(test)]
mod tests {
    use super::{
        format_address_display, format_window_title, next_tab_index, resolve_digit_tab_index,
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
}
