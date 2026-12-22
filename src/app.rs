use std::cell::{Cell, RefCell};
use std::rc::Rc;

use anyhow::Result;
use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_ERROR_STATUS;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LRESULT};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, MessageBoxW, MB_ICONERROR, MB_OK};

use crate::config::{webview_user_data_dir, Config, Theme};
use crate::error_page::render_error_page;
use crate::ui::settings_dialog::show_settings_dialog;
use crate::ui::tab_bar::TabBarItem;
use crate::ui::theme::EffectiveTheme;
use crate::ui::toolbar::{
    ID_BTN_BACK, ID_BTN_FORWARD, ID_BTN_HOME, ID_BTN_MENU, ID_BTN_RELOAD, ID_BTN_STOP,
};
use crate::ui::{
    Ui, ID_MENU_ABOUT, ID_MENU_EXIT, ID_MENU_NEW_PRIVATE, ID_MENU_NEW_TAB, ID_MENU_SETTINGS,
};
use crate::util::{resolve_navigation_target, set_window_text, to_wide};
use crate::webview::{
    BrowserWebView, NavigationState, PreferredColorScheme, Shortcut, WebViewCallbacks,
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
        let app = Rc::new(Self {
            hwnd,
            is_private,
            config,
            ui: RefCell::new(ui),
            tabs: RefCell::new(Vec::new()),
            active_tab_id: Cell::new(0),
            next_tab_id: Cell::new(1),
            on_new_window,
        });

        set_window_text(hwnd, &format_window_title("", is_private));
        app.layout();
        let homepage = app.config.borrow().homepage.clone();
        app.new_tab(&homepage)?;
        Ok(app)
    }

    pub fn new_homepage_tab(self: &Rc<Self>) {
        let homepage = self.config.borrow().homepage.clone();
        if let Err(err) = self.new_tab(&homepage) {
            self.show_error(&format!("Failed to open new tab: {err:#}"));
        }
    }

    pub fn new_tab(self: &Rc<Self>, initial_url: &str) -> Result<()> {
        let tab_id = self.next_tab_id.get();
        self.next_tab_id.set(tab_id + 1);

        let user_data_dir = webview_user_data_dir().ok();
        let initial_scheme = to_webview_color_scheme(self.ui.borrow().effective_theme());
        let callbacks = self.build_tab_callbacks(tab_id);

        let bounds = self.ui.borrow().webview_bounds(self.hwnd);
        let wv = BrowserWebView::create(
            self.hwnd,
            user_data_dir,
            initial_url.to_string(),
            initial_scheme,
            self.is_private,
            callbacks,
        )?;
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
            title: String::new(),
            url: initial_url.to_string(),
            webview: wv,
            is_loading: true,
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
    }

    fn on_tab_url_changed(&self, tab_id: u64, url: String) {
        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == tab_id) {
                tab.url = url.clone();
            }
        }
        if self.active_tab_id.get() == tab_id {
            self.ui.borrow().toolbar.set_address_text(&url, false);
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
            .set_address_text(&target_info.0, true);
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
        let active_id = self.active_tab_id.get();
        let tabs = self.tabs.borrow();
        if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
            tab.webview.notify_position_changed();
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

    pub fn effective_theme(&self) -> EffectiveTheme {
        self.ui.borrow().effective_theme()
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
        }
    }

    fn handle_shortcut(self: &Rc<Self>, shortcut: Shortcut) {
        let active_id = self.active_tab_id.get();
        match shortcut {
            Shortcut::Reload => {
                let tabs = self.tabs.borrow();
                if let Some(tab) = tabs.iter().find(|t| t.id == active_id) {
                    let _ = tab.webview.reload();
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
            id if u32::from(id) == ID_MENU_NEW_TAB => self.new_homepage_tab(),
            id if u32::from(id) == ID_MENU_NEW_PRIVATE => (self.on_new_window)(true),
            id if u32::from(id) == ID_MENU_SETTINGS => self.open_settings(),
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

    fn apply_theme(&self) {
        let theme_setting = self.config.borrow().theme;
        let effective = self.ui.borrow_mut().apply_theme(self.hwnd, theme_setting);
        let scheme = to_webview_color_scheme(effective);
        for tab in self.tabs.borrow().iter() {
            tab.webview.set_preferred_color_scheme(scheme);
        }
    }

    pub fn close(&self) {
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
    use super::{format_window_title, next_tab_index, resolve_digit_tab_index};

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
