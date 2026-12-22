use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use anyhow::{anyhow, Result};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2Controller,
    ICoreWebView2Environment10, ICoreWebView2EnvironmentOptions, ICoreWebView2_13,
    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC, COREWEBVIEW2_PREFERRED_COLOR_SCHEME,
    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
};
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DocumentTitleChangedEventHandler, HistoryChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, SourceChangedEventHandler,
    WebMessageReceivedEventHandler,
};
use windows::core::{Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_F5, VK_LEFT, VK_MENU, VK_RIGHT, VK_SHIFT, VK_TAB,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavigationState {
    pub is_loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreferredColorScheme {
    #[default]
    Auto,
    Light,
    Dark,
}

impl PreferredColorScheme {
    fn to_raw(self) -> COREWEBVIEW2_PREFERRED_COLOR_SCHEME {
        match self {
            Self::Auto => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
            Self::Light => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
            Self::Dark => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Reload,
    Back,
    Forward,
    NewPrivateWindow,
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    SelectTab(usize),
    #[cfg(debug_assertions)]
    OpenDevTools,
}

pub struct WebViewCallbacks {
    pub on_ready: Rc<dyn Fn()>,
    pub on_error: Rc<dyn Fn(String)>,
    pub on_url_changed: Rc<dyn Fn(String)>,
    pub on_title_changed: Rc<dyn Fn(String)>,
    pub on_state_changed: Rc<dyn Fn(NavigationState)>,
    pub on_navigation_failed: Rc<dyn Fn(String, COREWEBVIEW2_WEB_ERROR_STATUS)>,
    pub on_web_message: Rc<dyn Fn(String)>,
    pub on_focus_address_bar: Rc<dyn Fn()>,
    pub on_shortcut: Rc<dyn Fn(Shortcut)>,
}

#[derive(Default)]
struct EventTokens {
    navigation_starting: Option<i64>,
    navigation_completed: Option<i64>,
    source_changed: Option<i64>,
    history_changed: Option<i64>,
    document_title_changed: Option<i64>,
    new_window_requested: Option<i64>,
    web_message_received: Option<i64>,
    accelerator_key_pressed: Option<i64>,
}

struct Inner {
    parent: HWND,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    webview: RefCell<Option<ICoreWebView2>>,
    tokens: RefCell<EventTokens>,
    state: Cell<NavigationState>,
    pending_url: RefCell<Option<String>>,
    navigating_urls: RefCell<HashMap<u64, String>>,
    showing_error_for: RefCell<Option<String>>,
    bounds: Cell<RECT>,
    visible: Cell<bool>,
    color_scheme: Cell<PreferredColorScheme>,
}

#[derive(Clone)]
pub struct BrowserWebView {
    inner: Rc<Inner>,
}

impl BrowserWebView {
    /// Asynchronously creates an embedded WebView2 environment and controller inside `parent`.
    pub fn create(
        parent: HWND,
        user_data_dir: Option<PathBuf>,
        initial_url: String,
        initial_scheme: PreferredColorScheme,
        is_private: bool,
        callbacks: WebViewCallbacks,
    ) -> Result<Self> {
        let inner = Rc::new(Inner {
            parent,
            controller: RefCell::new(None),
            webview: RefCell::new(None),
            tokens: RefCell::new(EventTokens::default()),
            state: Cell::new(NavigationState::default()),
            pending_url: RefCell::new(Some(initial_url)),
            navigating_urls: RefCell::new(HashMap::new()),
            showing_error_for: RefCell::new(None),
            bounds: Cell::new(RECT::default()),
            visible: Cell::new(true),
            color_scheme: Cell::new(initial_scheme),
        });

        let options: ICoreWebView2EnvironmentOptions =
            CoreWebView2EnvironmentOptions::default().into();
        let user_data_hstring = user_data_dir
            .as_ref()
            .map(|dir| HSTRING::from(dir.to_string_lossy().as_ref()));
        let user_data_pcwstr = user_data_hstring
            .as_ref()
            .map_or(PCWSTR::null(), |s| PCWSTR::from_raw(s.as_ptr()));

        let inner_env = Rc::clone(&inner);
        let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |error_code, environment| {
                if let Err(err) = error_code {
                    debug_log_com_error(parent, "CreateCoreWebView2EnvironmentWithOptions", &err);
                    (callbacks.on_error)(format!("Failed to initialize WebView2 runtime: {err}"));
                    return Ok(());
                }
                let Some(env) = environment else {
                    (callbacks.on_error)("WebView2 environment creation returned null".to_string());
                    return Ok(());
                };

                let inner_ctrl = Rc::clone(&inner_env);
                let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                    move |ctrl_err, controller| {
                        if let Err(err) = ctrl_err {
                            debug_log_com_error(parent, "CreateCoreWebView2Controller", &err);
                            (callbacks.on_error)(format!(
                                "Failed to create WebView2 controller: {err}"
                            ));
                            return Ok(());
                        }
                        let Some(controller) = controller else {
                            (callbacks.on_error)(
                                "WebView2 controller creation returned null".to_string(),
                            );
                            return Ok(());
                        };

                        Self::on_controller_created(&inner_ctrl, controller, callbacks);
                        Ok(())
                    },
                ));

                if is_private {
                    match env.cast::<ICoreWebView2Environment10>() {
                        Ok(env10) => match unsafe { env10.CreateCoreWebView2ControllerOptions() } {
                            Ok(opts) => {
                                if let Err(err) = unsafe { opts.SetIsInPrivateModeEnabled(true) } {
                                    debug_log_com_error(parent, "SetIsInPrivateModeEnabled", &err);
                                }
                                if let Err(err) = unsafe {
                                    env10.CreateCoreWebView2ControllerWithOptions(
                                        parent,
                                        &opts,
                                        &ctrl_handler,
                                    )
                                } {
                                    debug_log_com_error(
                                        parent,
                                        "CreateCoreWebView2ControllerWithOptions",
                                        &err,
                                    );
                                }
                            }
                            Err(err) => {
                                debug_log_com_error(
                                    parent,
                                    "CreateCoreWebView2ControllerOptions",
                                    &err,
                                );
                            }
                        },
                        Err(err) => {
                            debug_log_com_error(parent, "Cast ICoreWebView2Environment10", &err);
                        }
                    }
                } else if let Err(err) =
                    unsafe { env.CreateCoreWebView2Controller(parent, &ctrl_handler) }
                {
                    debug_log_com_error(parent, "CreateCoreWebView2Controller", &err);
                }
                Ok(())
            },
        ));

        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                user_data_pcwstr,
                &options,
                &env_handler,
            )
        }
        .map_err(|err| {
            debug_log_com_error(parent, "CreateCoreWebView2EnvironmentWithOptions", &err);
            anyhow!("Failed to start WebView2 creation: {err}")
        })?;

        Ok(Self { inner })
    }

    fn on_controller_created(
        inner: &Rc<Inner>,
        controller: ICoreWebView2Controller,
        callbacks: WebViewCallbacks,
    ) {
        let webview = match unsafe { controller.CoreWebView2() } {
            Ok(wv) => wv,
            Err(err) => {
                debug_log_com_error(inner.parent, "ICoreWebView2Controller::CoreWebView2", &err);
                (callbacks.on_error)(format!("Failed to acquire CoreWebView2: {err}"));
                return;
            }
        };

        if let Ok(settings) = unsafe { webview.Settings() } {
            let _ = unsafe { settings.SetIsBuiltInErrorPageEnabled(false) };
            #[cfg(not(debug_assertions))]
            {
                let _ = unsafe { settings.SetAreDevToolsEnabled(false) };
            }
        }
        if let Err(err) = unsafe { controller.SetBounds(inner.bounds.get()) } {
            debug_log_com_error(inner.parent, "ICoreWebView2Controller::SetBounds", &err);
        }
        if let Err(err) = unsafe { controller.SetIsVisible(inner.visible.get()) } {
            debug_log_com_error(inner.parent, "ICoreWebView2Controller::SetIsVisible", &err);
        }
        apply_color_scheme(inner.parent, &webview, inner.color_scheme.get());

        if let Err(err) = Self::attach_events(inner, &controller, &webview, &callbacks) {
            debug_log_com_error(inner.parent, "Attach WebView2 events", &err);
            (callbacks.on_error)(format!("Failed to attach WebView2 event handlers: {err}"));
        }

        let pending = inner.pending_url.borrow_mut().take();
        *inner.controller.borrow_mut() = Some(controller);
        *inner.webview.borrow_mut() = Some(webview.clone());

        if let Some(url) = pending {
            if !url.is_empty() {
                let hurl = HSTRING::from(url);
                if let Err(err) = unsafe { webview.Navigate(&hurl) } {
                    debug_log_com_error(inner.parent, "ICoreWebView2::Navigate", &err);
                }
            }
        }

        (callbacks.on_ready)();
    }

    fn attach_events(
        inner: &Rc<Inner>,
        controller: &ICoreWebView2Controller,
        webview: &ICoreWebView2,
        callbacks: &WebViewCallbacks,
    ) -> windows::core::Result<()> {
        let mut tokens = EventTokens::default();

        // NavigationStarting
        {
            let inner_ref = Rc::clone(inner);
            let on_url = Rc::clone(&callbacks.on_url_changed);
            let on_state = Rc::clone(&callbacks.on_state_changed);
            let handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut cancelled = BOOL::default();
                if unsafe { args.Cancel(&mut cancelled) }.is_ok() && cancelled.as_bool() {
                    return Ok(());
                }

                let mut nav_id = 0u64;
                let _ = unsafe { args.NavigationId(&mut nav_id) };

                let mut uri_raw = PWSTR::null();
                let uri = if unsafe { args.Uri(&mut uri_raw) }.is_ok() {
                    take_pwstr(uri_raw)
                } else {
                    String::new()
                };

                if !uri.is_empty() && uri != "about:blank" {
                    *inner_ref.showing_error_for.borrow_mut() = None;
                    inner_ref
                        .navigating_urls
                        .borrow_mut()
                        .insert(nav_id, uri.clone());
                    on_url(uri);
                }

                let mut state = inner_ref.state.get();
                state.is_loading = true;
                inner_ref.state.set(state);
                on_state(state);
                Ok(())
            }));
            let mut token = 0;
            unsafe { webview.add_NavigationStarting(&handler, &mut token)? };
            tokens.navigation_starting = Some(token);
        }

        // SourceChanged (handles redirects and SPA pushState/replaceState URLs natively)
        {
            let inner_ref = Rc::clone(inner);
            let on_url = Rc::clone(&callbacks.on_url_changed);
            let handler = SourceChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(wv) = sender {
                    let url = read_source(&wv);
                    if !url.is_empty()
                        && !(url == "about:blank" && inner_ref.showing_error_for.borrow().is_some())
                    {
                        on_url(url);
                    }
                }
                Ok(())
            }));
            let mut token = 0;
            unsafe { webview.add_SourceChanged(&handler, &mut token)? };
            tokens.source_changed = Some(token);
        }

        // HistoryChanged (authoritative CanGoBack / CanGoForward updates)
        {
            let inner_ref = Rc::clone(inner);
            let on_state = Rc::clone(&callbacks.on_state_changed);
            let handler = HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(wv) = sender {
                    let (back, forward) = read_history_capabilities(&wv);
                    let mut state = inner_ref.state.get();
                    state.can_go_back = back;
                    state.can_go_forward = forward;
                    inner_ref.state.set(state);
                    on_state(state);
                }
                Ok(())
            }));
            let mut token = 0;
            unsafe { webview.add_HistoryChanged(&handler, &mut token)? };
            tokens.history_changed = Some(token);
        }

        // NavigationCompleted (syncs loading state, URL, title, and triggers error page on failure)
        {
            let inner_ref = Rc::clone(inner);
            let on_url = Rc::clone(&callbacks.on_url_changed);
            let on_title = Rc::clone(&callbacks.on_title_changed);
            let on_state = Rc::clone(&callbacks.on_state_changed);
            let on_failed = Rc::clone(&callbacks.on_navigation_failed);
            let handler = NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                let mut is_success = BOOL::from(true);
                let mut error_status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                let mut nav_id = 0u64;
                if let Some(args) = args {
                    let _ = unsafe { args.IsSuccess(&mut is_success) };
                    let _ = unsafe { args.WebErrorStatus(&mut error_status) };
                    let _ = unsafe { args.NavigationId(&mut nav_id) };
                }

                let tracked_url = inner_ref.navigating_urls.borrow_mut().remove(&nav_id);

                let mut state = inner_ref.state.get();
                state.is_loading = false;
                if let Some(wv) = sender {
                    let (back, forward) = read_history_capabilities(&wv);
                    state.can_go_back = back;
                    state.can_go_forward = forward;
                    inner_ref.state.set(state);
                    on_state(state);

                    if !is_success.as_bool() {
                        if error_status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                            let failed_url = tracked_url.unwrap_or_else(|| read_source(&wv));
                            on_failed(failed_url, error_status);
                        }
                        return Ok(());
                    }

                    let url = read_source(&wv);
                    if !url.is_empty()
                        && !(url == "about:blank" && inner_ref.showing_error_for.borrow().is_some())
                    {
                        on_url(url);
                    }
                    if inner_ref.showing_error_for.borrow().is_none() {
                        on_title(read_title(&wv));
                    }
                } else {
                    inner_ref.state.set(state);
                    on_state(state);
                }
                Ok(())
            }));
            let mut token = 0;
            unsafe { webview.add_NavigationCompleted(&handler, &mut token)? };
            tokens.navigation_completed = Some(token);
        }

        // DocumentTitleChanged
        {
            let inner_ref = Rc::clone(inner);
            let on_title = Rc::clone(&callbacks.on_title_changed);
            let handler = DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(wv) = sender {
                    if inner_ref.showing_error_for.borrow().is_none() {
                        on_title(read_title(&wv));
                    }
                }
                Ok(())
            }));
            let mut token = 0;
            unsafe { webview.add_DocumentTitleChanged(&handler, &mut token)? };
            tokens.document_title_changed = Some(token);
        }

        // WebMessageReceived (handles error page Retry button postMessage)
        {
            let on_message = Rc::clone(&callbacks.on_web_message);
            let handler = WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut raw = PWSTR::null();
                if unsafe { args.TryGetWebMessageAsString(&mut raw) }.is_ok() {
                    let msg = take_pwstr(raw);
                    if !msg.is_empty() {
                        on_message(msg);
                    }
                }
                Ok(())
            }));
            let mut token = 0;
            unsafe { webview.add_WebMessageReceived(&handler, &mut token)? };
            tokens.web_message_received = Some(token);
        }

        // Redirect target="_blank" / window.open into current WebView.
        {
            let handler = NewWindowRequestedEventHandler::create(Box::new(move |sender, args| {
                let (Some(wv), Some(args)) = (sender, args) else {
                    return Ok(());
                };
                let mut uri_raw = PWSTR::null();
                if unsafe { args.Uri(&mut uri_raw) }.is_ok() {
                    let uri = take_pwstr(uri_raw);
                    if !uri.is_empty() {
                        let _ = unsafe { args.SetHandled(true) };
                        let huri = HSTRING::from(uri);
                        let _ = unsafe { wv.Navigate(&huri) };
                    }
                }
                Ok(())
            }));
            let mut token = 0;
            unsafe { webview.add_NewWindowRequested(&handler, &mut token)? };
            tokens.new_window_requested = Some(token);
        }

        // Forward global browser shortcuts when WebView2 owns keyboard focus.
        {
            let on_focus_addr = Rc::clone(&callbacks.on_focus_address_bar);
            let on_shortcut = Rc::clone(&callbacks.on_shortcut);
            let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut kind = Default::default();
                let mut vkey = 0u32;
                if unsafe { args.KeyEventKind(&mut kind) }.is_err()
                    || unsafe { args.VirtualKey(&mut vkey) }.is_err()
                {
                    return Ok(());
                }
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                {
                    return Ok(());
                }

                let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0;
                let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
                let alt = unsafe { GetKeyState(i32::from(VK_MENU.0)) } < 0;

                if ctrl && !shift && !alt && vkey == u32::from(b'L') {
                    let _ = unsafe { args.SetHandled(true) };
                    on_focus_addr();
                } else if (ctrl && !shift && !alt && vkey == u32::from(b'R'))
                    || (!ctrl && !shift && !alt && vkey == u32::from(VK_F5.0))
                {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::Reload);
                } else if !ctrl && !shift && alt && vkey == u32::from(VK_LEFT.0) {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::Back);
                } else if !ctrl && !shift && alt && vkey == u32::from(VK_RIGHT.0) {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::Forward);
                } else if ctrl && shift && !alt && vkey == u32::from(b'N') {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::NewPrivateWindow);
                } else if ctrl && !shift && !alt && vkey == u32::from(b'T') {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::NewTab);
                } else if ctrl && !shift && !alt && vkey == u32::from(b'W') {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::CloseTab);
                } else if ctrl && !alt && vkey == u32::from(VK_TAB.0) {
                    let _ = unsafe { args.SetHandled(true) };
                    if shift {
                        on_shortcut(Shortcut::PrevTab);
                    } else {
                        on_shortcut(Shortcut::NextTab);
                    }
                } else if ctrl
                    && !shift
                    && !alt
                    && (u32::from(b'1')..=u32::from(b'9')).contains(&vkey)
                {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::SelectTab((vkey - u32::from(b'1')) as usize));
                } else {
                    #[cfg(debug_assertions)]
                    {
                        use windows::Win32::UI::Input::KeyboardAndMouse::VK_F12;
                        if !ctrl && !shift && !alt && vkey == u32::from(VK_F12.0) {
                            let _ = unsafe { args.SetHandled(true) };
                            on_shortcut(Shortcut::OpenDevTools);
                        }
                    }
                }
                Ok(())
            }));
            let mut token = 0;
            unsafe { controller.add_AcceleratorKeyPressed(&handler, &mut token)? };
            tokens.accelerator_key_pressed = Some(token);
        }

        *inner.tokens.borrow_mut() = tokens;
        Ok(())
    }

    pub fn navigate(&self, url: &str) -> Result<()> {
        *self.inner.showing_error_for.borrow_mut() = None;
        let wv_guard = self.inner.webview.borrow();
        if let Some(wv) = wv_guard.as_ref() {
            let hurl = HSTRING::from(url);
            unsafe { wv.Navigate(&hurl) }.map_err(|err| {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::Navigate", &err);
                anyhow!("Navigation failed: {err}")
            })
        } else {
            *self.inner.pending_url.borrow_mut() = Some(url.to_string());
            Ok(())
        }
    }

    pub fn show_error_page(&self, failed_url: &str, html: &str) -> Result<()> {
        *self.inner.showing_error_for.borrow_mut() = Some(failed_url.to_string());
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            let hhtml = HSTRING::from(html);
            unsafe { wv.NavigateToString(&hhtml) }.map_err(|err| {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::NavigateToString", &err);
                anyhow!("Failed to show error page: {err}")
            })?;
        }
        Ok(())
    }

    pub fn go_back(&self) -> Result<()> {
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            unsafe { wv.GoBack() }.map_err(|err| {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::GoBack", &err);
                anyhow!("Go back failed: {err}")
            })?;
        }
        Ok(())
    }

    pub fn go_forward(&self) -> Result<()> {
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            unsafe { wv.GoForward() }.map_err(|err| {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::GoForward", &err);
                anyhow!("Go forward failed: {err}")
            })?;
        }
        Ok(())
    }

    pub fn reload(&self) -> Result<()> {
        if let Some(failed_url) = self.inner.showing_error_for.borrow().clone() {
            return self.navigate(&failed_url);
        }
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            unsafe { wv.Reload() }.map_err(|err| {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::Reload", &err);
                anyhow!("Reload failed: {err}")
            })?;
        }
        Ok(())
    }

    pub fn stop(&self) -> Result<()> {
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            unsafe { wv.Stop() }.map_err(|err| {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::Stop", &err);
                anyhow!("Stop failed: {err}")
            })?;
        }
        let mut state = self.inner.state.get();
        state.is_loading = false;
        self.inner.state.set(state);
        Ok(())
    }

    #[allow(dead_code)]
    pub fn can_go_back(&self) -> bool {
        self.inner
            .webview
            .borrow()
            .as_ref()
            .map(|wv| read_history_capabilities(wv).0)
            .unwrap_or(false)
    }

    #[allow(dead_code)]
    pub fn can_go_forward(&self) -> bool {
        self.inner
            .webview
            .borrow()
            .as_ref()
            .map(|wv| read_history_capabilities(wv).1)
            .unwrap_or(false)
    }

    pub fn set_bounds(&self, left: i32, top: i32, right: i32, bottom: i32) {
        let rect = RECT {
            left,
            top,
            right,
            bottom,
        };
        self.inner.bounds.set(rect);
        if let Some(controller) = self.inner.controller.borrow().as_ref() {
            if let Err(err) = unsafe { controller.SetBounds(rect) } {
                debug_log_com_error(
                    self.inner.parent,
                    "ICoreWebView2Controller::SetBounds",
                    &err,
                );
            }
        }
    }

    pub fn set_visible(&self, visible: bool) {
        self.inner.visible.set(visible);
        if let Some(controller) = self.inner.controller.borrow().as_ref() {
            if let Err(err) = unsafe { controller.SetIsVisible(visible) } {
                debug_log_com_error(
                    self.inner.parent,
                    "ICoreWebView2Controller::SetIsVisible",
                    &err,
                );
            }
        }
    }

    pub fn set_preferred_color_scheme(&self, scheme: PreferredColorScheme) {
        self.inner.color_scheme.set(scheme);
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            apply_color_scheme(self.inner.parent, wv, scheme);
        }
    }

    pub fn notify_position_changed(&self) {
        if let Some(controller) = self.inner.controller.borrow().as_ref() {
            let _ = unsafe { controller.NotifyParentWindowPositionChanged() };
        }
    }

    #[cfg(debug_assertions)]
    pub fn open_dev_tools(&self) {
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            if let Err(err) = unsafe { wv.OpenDevToolsWindow() } {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::OpenDevToolsWindow", &err);
            }
        }
    }

    pub fn focus(&self) {
        if let Some(controller) = self.inner.controller.borrow().as_ref() {
            let _ = unsafe { controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    pub fn state(&self) -> NavigationState {
        self.inner.state.get()
    }

    pub fn close(&self) {
        let tokens = std::mem::take(&mut *self.inner.tokens.borrow_mut());
        let controller = self.inner.controller.borrow_mut().take();
        let webview = self.inner.webview.borrow_mut().take();

        if let Some(wv) = webview {
            if let Some(t) = tokens.navigation_starting {
                let _ = unsafe { wv.remove_NavigationStarting(t) };
            }
            if let Some(t) = tokens.navigation_completed {
                let _ = unsafe { wv.remove_NavigationCompleted(t) };
            }
            if let Some(t) = tokens.source_changed {
                let _ = unsafe { wv.remove_SourceChanged(t) };
            }
            if let Some(t) = tokens.history_changed {
                let _ = unsafe { wv.remove_HistoryChanged(t) };
            }
            if let Some(t) = tokens.document_title_changed {
                let _ = unsafe { wv.remove_DocumentTitleChanged(t) };
            }
            if let Some(t) = tokens.new_window_requested {
                let _ = unsafe { wv.remove_NewWindowRequested(t) };
            }
            if let Some(t) = tokens.web_message_received {
                let _ = unsafe { wv.remove_WebMessageReceived(t) };
            }
        }

        if let Some(ctrl) = controller {
            if let Some(t) = tokens.accelerator_key_pressed {
                let _ = unsafe { ctrl.remove_AcceleratorKeyPressed(t) };
            }
            if let Err(err) = unsafe { ctrl.Close() } {
                debug_log_com_error(self.inner.parent, "ICoreWebView2Controller::Close", &err);
            }
        }
    }
}

fn read_source(webview: &ICoreWebView2) -> String {
    let mut raw = PWSTR::null();
    if unsafe { webview.Source(&mut raw) }.is_ok() {
        take_pwstr(raw)
    } else {
        String::new()
    }
}

fn read_title(webview: &ICoreWebView2) -> String {
    let mut raw = PWSTR::null();
    if unsafe { webview.DocumentTitle(&mut raw) }.is_ok() {
        take_pwstr(raw)
    } else {
        String::new()
    }
}

fn read_history_capabilities(webview: &ICoreWebView2) -> (bool, bool) {
    let mut back = BOOL::default();
    let mut forward = BOOL::default();
    let _ = unsafe { webview.CanGoBack(&mut back) };
    let _ = unsafe { webview.CanGoForward(&mut forward) };
    (back.as_bool(), forward.as_bool())
}

fn apply_color_scheme(parent: HWND, webview: &ICoreWebView2, scheme: PreferredColorScheme) {
    let Ok(wv13) = webview.cast::<ICoreWebView2_13>() else {
        return;
    };
    match unsafe { wv13.Profile() } {
        Ok(profile) => {
            if let Err(err) = unsafe { profile.SetPreferredColorScheme(scheme.to_raw()) } {
                debug_log_com_error(
                    parent,
                    "ICoreWebView2Profile::SetPreferredColorScheme",
                    &err,
                );
            }
        }
        Err(err) => {
            debug_log_com_error(parent, "ICoreWebView2_13::Profile", &err);
        }
    }
}

#[cfg(debug_assertions)]
fn debug_log_com_error(parent: HWND, context: &str, err: &windows::core::Error) {
    use crate::util::to_wide;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};

    let title = to_wide("Myna - WebView2 COM Error (Debug)");
    let msg = to_wide(&format!(
        "{context} failed\nHRESULT: 0x{:08X}\n{}",
        err.code().0 as u32,
        err.message()
    ));
    let owner = if parent.0.is_null() {
        None
    } else {
        Some(parent)
    };
    unsafe {
        MessageBoxW(
            owner,
            PCWSTR(msg.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONWARNING,
        );
    }
}

#[cfg(not(debug_assertions))]
fn debug_log_com_error(_parent: HWND, _context: &str, _err: &windows::core::Error) {}
