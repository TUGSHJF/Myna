use std::cell::RefCell;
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
use crate::ui::theme::EffectiveTheme;
use crate::ui::toolbar::{
    ID_BTN_BACK, ID_BTN_FORWARD, ID_BTN_HOME, ID_BTN_MENU, ID_BTN_PRIVATE, ID_BTN_RELOAD,
    ID_BTN_STOP,
};
use crate::ui::{Ui, ID_MENU_ABOUT, ID_MENU_EXIT, ID_MENU_NEW_PRIVATE, ID_MENU_SETTINGS};
use crate::util::{resolve_navigation_target, set_window_text, to_wide};
use crate::webview::{BrowserWebView, PreferredColorScheme, Shortcut, WebViewCallbacks};

pub const ID_ACCEL_FOCUS_ADDRESS: u16 = 3001;
pub const ID_ACCEL_RELOAD: u16 = 3002;
pub const ID_ACCEL_BACK: u16 = 3003;
pub const ID_ACCEL_FORWARD: u16 = 3004;
pub const ID_ACCEL_NEW_PRIVATE: u16 = 3005;
#[cfg(debug_assertions)]
pub const ID_ACCEL_DEVTOOLS: u16 = 3006;

pub struct App {
    hwnd: HWND,
    is_private: bool,
    config: Rc<RefCell<Config>>,
    ui: RefCell<Ui>,
    webview: RefCell<Option<BrowserWebView>>,
    last_failed_url: RefCell<Option<String>>,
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
            webview: RefCell::new(None),
            last_failed_url: RefCell::new(None),
            on_new_window,
        });

        set_window_text(hwnd, &format_window_title("", is_private));
        app.init_webview()?;
        app.layout();
        Ok(app)
    }

    fn init_webview(self: &Rc<Self>) -> Result<()> {
        let user_data_dir = webview_user_data_dir().ok();
        let initial_url = self.config.borrow().homepage.clone();
        let initial_scheme = to_webview_color_scheme(self.ui.borrow().effective_theme());
        self.ui
            .borrow()
            .toolbar
            .set_address_text(&initial_url, true);

        let app_ready = Rc::downgrade(self);
        let app_error = Rc::downgrade(self);
        let app_url = Rc::downgrade(self);
        let app_title = Rc::downgrade(self);
        let app_state = Rc::downgrade(self);
        let app_failed = Rc::downgrade(self);
        let app_msg = Rc::downgrade(self);
        let app_focus = Rc::downgrade(self);
        let app_shortcut = Rc::downgrade(self);

        let callbacks = WebViewCallbacks {
            on_ready: Rc::new(move || {
                if let Some(app) = app_ready.upgrade() {
                    app.layout();
                }
            }),
            on_error: Rc::new(move |msg| {
                if let Some(app) = app_error.upgrade() {
                    app.show_error(&msg);
                }
            }),
            on_url_changed: Rc::new(move |url| {
                if let Some(app) = app_url.upgrade() {
                    app.ui.borrow().toolbar.set_address_text(&url, false);
                }
            }),
            on_title_changed: Rc::new(move |title| {
                if let Some(app) = app_title.upgrade() {
                    set_window_text(app.hwnd, &format_window_title(&title, app.is_private));
                }
            }),
            on_state_changed: Rc::new(move |state| {
                if let Some(app) = app_state.upgrade() {
                    app.ui.borrow().toolbar.update_navigation_state(state);
                }
            }),
            on_navigation_failed: Rc::new(move |failed_url, status| {
                if let Some(app) = app_failed.upgrade() {
                    app.handle_navigation_failed(failed_url, status);
                }
            }),
            on_web_message: Rc::new(move |msg| {
                if let Some(app) = app_msg.upgrade() {
                    app.handle_web_message(&msg);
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
        };

        let wv = BrowserWebView::create(
            self.hwnd,
            user_data_dir,
            initial_url,
            initial_scheme,
            self.is_private,
            callbacks,
        )?;
        *self.webview.borrow_mut() = Some(wv);
        Ok(())
    }

    pub fn layout(&self) {
        let wv = self.webview.borrow();
        self.ui.borrow().layout(self.hwnd, wv.as_ref());
    }

    pub fn on_dpi_changed(&self, new_dpi: u32) {
        self.ui.borrow_mut().update_dpi(self.hwnd, new_dpi);
        self.layout();
    }

    pub fn on_window_moved(&self) {
        if let Some(wv) = self.webview.borrow().as_ref() {
            wv.notify_position_changed();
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

    pub fn handle_ctlcolor_edit(&self, hdc: HDC) -> LRESULT {
        self.ui.borrow().handle_ctlcolor_edit(hdc)
    }

    pub fn handle_ctlcolor_static(&self, hdc: HDC) -> LRESULT {
        self.ui.borrow().handle_ctlcolor_static(hdc)
    }

    pub fn focus_webview(&self) {
        if let Some(wv) = self.webview.borrow().as_ref() {
            wv.focus();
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

        self.navigate_to(&target);
        if let Some(wv) = self.webview.borrow().as_ref() {
            wv.focus();
        }
    }

    fn navigate_to(&self, url: &str) {
        *self.last_failed_url.borrow_mut() = None;
        self.ui.borrow().toolbar.set_address_text(url, true);
        if let Some(wv) = self.webview.borrow().as_ref() {
            if let Err(err) = wv.navigate(url) {
                self.show_error(&err.to_string());
            }
        }
    }

    fn handle_navigation_failed(&self, failed_url: String, status: COREWEBVIEW2_WEB_ERROR_STATUS) {
        *self.last_failed_url.borrow_mut() = Some(failed_url.clone());
        self.ui.borrow().toolbar.set_address_text(&failed_url, true);
        set_window_text(
            self.hwnd,
            &format_window_title("Can't reach this page", self.is_private),
        );

        let html = render_error_page(&failed_url, status);
        if let Some(wv) = self.webview.borrow().as_ref() {
            if let Err(err) = wv.show_error_page(&failed_url, &html) {
                self.show_error(&err.to_string());
            }
        }
    }

    fn handle_web_message(&self, msg: &str) {
        if msg == "retry" {
            let retry_url = self.last_failed_url.borrow().clone();
            if let Some(url) = retry_url {
                self.navigate_to(&url);
            }
        }
    }

    fn handle_shortcut(&self, shortcut: Shortcut) {
        match shortcut {
            Shortcut::Reload => {
                if let Some(wv) = self.webview.borrow().as_ref() {
                    let _ = wv.reload();
                }
            }
            Shortcut::Back => {
                if let Some(wv) = self.webview.borrow().as_ref() {
                    let _ = wv.go_back();
                }
            }
            Shortcut::Forward => {
                if let Some(wv) = self.webview.borrow().as_ref() {
                    let _ = wv.go_forward();
                }
            }
            Shortcut::NewPrivateWindow => (self.on_new_window)(true),
            #[cfg(debug_assertions)]
            Shortcut::OpenDevTools => {
                if let Some(wv) = self.webview.borrow().as_ref() {
                    wv.open_dev_tools();
                }
            }
        }
    }

    pub fn handle_command(&self, id: u16) {
        match id {
            ID_BTN_BACK | ID_ACCEL_BACK => self.handle_shortcut(Shortcut::Back),
            ID_BTN_FORWARD | ID_ACCEL_FORWARD => self.handle_shortcut(Shortcut::Forward),
            ID_BTN_RELOAD | ID_ACCEL_RELOAD => self.handle_shortcut(Shortcut::Reload),
            ID_ACCEL_FOCUS_ADDRESS => self.focus_address_bar(),
            ID_BTN_PRIVATE | ID_ACCEL_NEW_PRIVATE => {
                self.handle_shortcut(Shortcut::NewPrivateWindow);
            }
            #[cfg(debug_assertions)]
            ID_ACCEL_DEVTOOLS => self.handle_shortcut(Shortcut::OpenDevTools),
            ID_BTN_HOME => {
                let home = self.config.borrow().homepage.clone();
                self.navigate_to(&home);
            }
            ID_BTN_STOP => {
                let updated_state = {
                    let wv = self.webview.borrow();
                    wv.as_ref().map(|w| {
                        let _ = w.stop();
                        w.state()
                    })
                };
                if let Some(state) = updated_state {
                    self.ui.borrow().toolbar.update_navigation_state(state);
                }
            }
            ID_BTN_MENU => {
                self.ui.borrow().show_menu(self.hwnd);
            }
            id if u32::from(id) == ID_MENU_NEW_PRIVATE => (self.on_new_window)(true),
            id if u32::from(id) == ID_MENU_SETTINGS => self.open_settings(),
            id if u32::from(id) == ID_MENU_ABOUT => self.ui.borrow().show_about(self.hwnd),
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
        if let Some(wv) = self.webview.borrow().as_ref() {
            wv.set_preferred_color_scheme(scheme);
        }
    }

    pub fn close(&self) {
        if let Some(wv) = self.webview.borrow_mut().take() {
            wv.close();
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
    if trimmed.is_empty() {
        suffix.to_string()
    } else {
        format!("{trimmed} - {suffix}")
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
    use super::format_window_title;

    #[test]
    fn formats_normal_and_private_titles() {
        assert_eq!(format_window_title("", false), "Myna");
        assert_eq!(
            format_window_title("DuckDuckGo", false),
            "DuckDuckGo - Myna"
        );
        assert_eq!(format_window_title("", true), "Myna (Private)");
        assert_eq!(
            format_window_title("DuckDuckGo", true),
            "DuckDuckGo - Myna (Private)"
        );
    }
}
