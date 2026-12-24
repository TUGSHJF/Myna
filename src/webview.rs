use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{anyhow, Result};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2BrowserExtension,
    ICoreWebView2Controller, ICoreWebView2DownloadOperation, ICoreWebView2Environment,
    ICoreWebView2Environment10, ICoreWebView2EnvironmentOptions, ICoreWebView2Profile7,
    ICoreWebView2Settings4, ICoreWebView2Settings6, ICoreWebView2_13, ICoreWebView2_4,
    ICoreWebView2_8, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
    COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC,
    COREWEBVIEW2_PREFERRED_COLOR_SCHEME, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
    COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK, COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
    COREWEBVIEW2_WEB_ERROR_STATUS, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
    COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN,
};
use webview2_com::{
    take_pwstr, AcceleratorKeyPressedEventHandler, BrowserExtensionEnableCompletedHandler,
    BrowserExtensionRemoveCompletedHandler, BytesReceivedChangedEventHandler,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    DownloadStartingEventHandler, FocusChangedEventHandler, HistoryChangedEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, ProfileAddBrowserExtensionCompletedHandler,
    ProfileGetBrowserExtensionsCompletedHandler, SourceChangedEventHandler,
    StateChangedEventHandler, WebMessageReceivedEventHandler,
};
use windows::core::{Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_ESCAPE, VK_F5, VK_LEFT, VK_MENU, VK_OEM_COMMA, VK_RIGHT, VK_SHIFT,
    VK_TAB,
};

use crate::config::clamp_renderer_process_limit;
use crate::downloads::DownloadState;
use crate::error_page::{validate_error_html, MINIMAL_ERROR_HTML};
use crate::extensions::{apply_synced_id, resolve_extension_dir, ExtensionEntry};
use crate::util::{HISTORY_URL, NEWTAB_URL, SETTINGS_URL};

pub const WEBVIEW_MEMORY_BROWSER_ARGS: &str =
    "--disable-features=msEdgeOnRamp,msEdgeShopping,msEdgeIdentity,msEdgeSync,msEdgeMediaFoundation,msEdgeCollections,msEdgeReadAloud,msEdgeTranslate,msEdgePasswordManager,msEdgeAutofill,msEdgeSidebar,msEdgeVideoCapture \
     --enable-features=MemorySaver \
     --disable-background-networking --disable-component-update --disable-default-apps \
     --disable-sync --disable-breakpad --no-pings --disable-domain-reliability \
     --disable-client-side-phishing-detection --disable-ipc-flooding-protection \
     --disable-hang-monitor --disable-prompt-on-repost \
     --autoplay-policy=user-gesture-required --disable-background-video-track --limit-fps=60";

static RENDERER_PROCESS_LIMIT: AtomicU32 = AtomicU32::new(0);

pub fn build_memory_browser_args(renderer_process_limit: u32) -> String {
    let clamped = clamp_renderer_process_limit(renderer_process_limit);
    if clamped > 0 {
        format!("{WEBVIEW_MEMORY_BROWSER_ARGS} --renderer-process-limit={clamped}")
    } else {
        WEBVIEW_MEMORY_BROWSER_ARGS.to_string()
    }
}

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
    OpenExtensions,
    OpenSettings,
    ToggleBookmark,
    ManageBookmarks,
    OpenHistory,
    OpenDownloads,
    Escape,
    #[cfg(debug_assertions)]
    OpenDevTools,
}

pub type StartupExtensionSync = (Vec<ExtensionEntry>, Rc<dyn Fn(Vec<ExtensionEntry>)>);
pub type DownloadStartCallback =
    Rc<dyn Fn(String, String, i64, ICoreWebView2DownloadOperation) -> Option<(u64, PathBuf)>>;
pub type DownloadProgressCallback = Rc<dyn Fn(u64, i64, i64)>;
pub type DownloadStateCallback = Rc<dyn Fn(u64, DownloadState, i64, i64)>;

pub struct WebViewCallbacks {
    pub on_ready: Rc<dyn Fn()>,
    pub on_error: Rc<dyn Fn(String)>,
    pub on_url_changed: Rc<dyn Fn(String)>,
    pub on_title_changed: Rc<dyn Fn(String)>,
    pub on_state_changed: Rc<dyn Fn(NavigationState)>,
    pub on_navigation_completed: Option<Rc<dyn Fn(String, String)>>,
    pub on_navigation_failed: Rc<dyn Fn(String, COREWEBVIEW2_WEB_ERROR_STATUS)>,
    pub on_web_message: Rc<dyn Fn(String)>,
    pub on_focus_address_bar: Rc<dyn Fn()>,
    pub on_shortcut: Rc<dyn Fn(Shortcut)>,
    pub on_download_starting: Option<DownloadStartCallback>,
    pub on_download_progress: Option<DownloadProgressCallback>,
    pub on_download_state: Option<DownloadStateCallback>,
    pub on_got_focus: Option<Rc<dyn Fn()>>,
    pub on_lost_focus: Option<Rc<dyn Fn()>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SyntheticPage {
    #[default]
    None,
    NewTab,
    Settings,
    History,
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
    download_starting: Option<i64>,
    got_focus: Option<i64>,
    lost_focus: Option<i64>,
}

struct Inner {
    parent: HWND,
    environment: RefCell<Option<ICoreWebView2Environment>>,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    webview: RefCell<Option<ICoreWebView2>>,
    tokens: RefCell<EventTokens>,
    state: Cell<NavigationState>,
    pending_url: RefCell<Option<String>>,
    pending_newtab_html: RefCell<Option<String>>,
    navigating_urls: RefCell<HashMap<u64, String>>,
    known_newtab_data_uris: RefCell<HashSet<String>>,
    known_settings_data_uris: RefCell<HashSet<String>>,
    known_history_data_uris: RefCell<HashSet<String>>,
    showing_error_for: RefCell<Option<String>>,
    synthetic_page: Cell<SyntheticPage>,
    pending_synthetic: Cell<SyntheticPage>,
    browser_pid: Cell<Option<u32>>,
    bounds: Cell<RECT>,
    visible: Cell<bool>,
    color_scheme: Cell<PreferredColorScheme>,
}

impl Inner {
    fn map_display_url(&self, raw_url: &str) -> Option<String> {
        if raw_url.is_empty() {
            return None;
        }
        let cur = self.synthetic_page.get();
        if self.known_settings_data_uris.borrow().contains(raw_url)
            || ((raw_url.starts_with("data:text/html;") || raw_url == "about:blank")
                && cur == SyntheticPage::Settings)
        {
            if self.showing_error_for.borrow().is_none() {
                if raw_url.starts_with("data:text/html;") {
                    self.known_settings_data_uris
                        .borrow_mut()
                        .insert(raw_url.to_string());
                }
                self.synthetic_page.set(SyntheticPage::Settings);
                return Some(SETTINGS_URL.to_string());
            }
            return None;
        }
        if self.known_history_data_uris.borrow().contains(raw_url)
            || ((raw_url.starts_with("data:text/html;") || raw_url == "about:blank")
                && cur == SyntheticPage::History)
        {
            if self.showing_error_for.borrow().is_none() {
                if raw_url.starts_with("data:text/html;") {
                    self.known_history_data_uris
                        .borrow_mut()
                        .insert(raw_url.to_string());
                }
                self.synthetic_page.set(SyntheticPage::History);
                return Some(HISTORY_URL.to_string());
            }
            return None;
        }
        let is_known_newtab =
            raw_url == "about:blank" || self.known_newtab_data_uris.borrow().contains(raw_url);
        if is_known_newtab {
            if self.showing_error_for.borrow().is_none() {
                self.synthetic_page.set(SyntheticPage::NewTab);
                return Some(NEWTAB_URL.to_string());
            }
            return None;
        }
        if raw_url.starts_with("data:text/html;") && cur == SyntheticPage::NewTab {
            self.known_newtab_data_uris
                .borrow_mut()
                .insert(raw_url.to_string());
            return Some(NEWTAB_URL.to_string());
        }
        self.synthetic_page.set(SyntheticPage::None);
        Some(raw_url.to_string())
    }
}

#[derive(Clone)]
pub struct BrowserWebView {
    inner: Rc<Inner>,
}

impl BrowserWebView {
    pub fn set_renderer_process_limit(limit: u32) {
        RENDERER_PROCESS_LIMIT.store(clamp_renderer_process_limit(limit), Ordering::Relaxed);
    }

    /// Creates an embedded WebView2 configured with an initial built-in New Tab HTML document.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_newtab(
        parent: HWND,
        user_data_dir: Option<PathBuf>,
        shared_env: Option<ICoreWebView2Environment>,
        newtab_html: String,
        initial_scheme: PreferredColorScheme,
        is_private: bool,
        startup_sync: Option<StartupExtensionSync>,
        callbacks: WebViewCallbacks,
    ) -> Result<Self> {
        Self::create_internal(
            parent,
            user_data_dir,
            shared_env,
            String::new(),
            Some(newtab_html),
            SyntheticPage::NewTab,
            initial_scheme,
            is_private,
            startup_sync,
            callbacks,
        )
    }

    /// Creates an embedded WebView2 initialized with the built-in Settings HTML document.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_settings(
        parent: HWND,
        user_data_dir: Option<PathBuf>,
        shared_env: Option<ICoreWebView2Environment>,
        settings_html: String,
        initial_scheme: PreferredColorScheme,
        is_private: bool,
        startup_sync: Option<StartupExtensionSync>,
        callbacks: WebViewCallbacks,
    ) -> Result<Self> {
        Self::create_internal(
            parent,
            user_data_dir,
            shared_env,
            String::new(),
            Some(settings_html),
            SyntheticPage::Settings,
            initial_scheme,
            is_private,
            startup_sync,
            callbacks,
        )
    }

    /// Creates an embedded WebView2 initialized with the built-in History HTML document.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_history(
        parent: HWND,
        user_data_dir: Option<PathBuf>,
        shared_env: Option<ICoreWebView2Environment>,
        history_html: String,
        initial_scheme: PreferredColorScheme,
        is_private: bool,
        startup_sync: Option<StartupExtensionSync>,
        callbacks: WebViewCallbacks,
    ) -> Result<Self> {
        Self::create_internal(
            parent,
            user_data_dir,
            shared_env,
            String::new(),
            Some(history_html),
            SyntheticPage::History,
            initial_scheme,
            is_private,
            startup_sync,
            callbacks,
        )
    }

    /// Creates an embedded WebView2 reusing a shared `ICoreWebView2Environment` when available.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_shared_env(
        parent: HWND,
        user_data_dir: Option<PathBuf>,
        shared_env: Option<ICoreWebView2Environment>,
        initial_url: String,
        initial_scheme: PreferredColorScheme,
        is_private: bool,
        startup_sync: Option<StartupExtensionSync>,
        callbacks: WebViewCallbacks,
    ) -> Result<Self> {
        Self::create_internal(
            parent,
            user_data_dir,
            shared_env,
            initial_url,
            None,
            SyntheticPage::None,
            initial_scheme,
            is_private,
            startup_sync,
            callbacks,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create_internal(
        parent: HWND,
        user_data_dir: Option<PathBuf>,
        shared_env: Option<ICoreWebView2Environment>,
        initial_url: String,
        initial_newtab_html: Option<String>,
        initial_synthetic: SyntheticPage,
        initial_scheme: PreferredColorScheme,
        is_private: bool,
        startup_sync: Option<StartupExtensionSync>,
        callbacks: WebViewCallbacks,
    ) -> Result<Self> {
        let inner = Rc::new(Inner {
            parent,
            environment: RefCell::new(shared_env.clone()),
            controller: RefCell::new(None),
            webview: RefCell::new(None),
            tokens: RefCell::new(EventTokens::default()),
            state: Cell::new(NavigationState::default()),
            pending_url: RefCell::new(Some(initial_url)),
            pending_newtab_html: RefCell::new(initial_newtab_html),
            navigating_urls: RefCell::new(HashMap::new()),
            known_newtab_data_uris: RefCell::new(HashSet::new()),
            known_settings_data_uris: RefCell::new(HashSet::new()),
            known_history_data_uris: RefCell::new(HashSet::new()),
            showing_error_for: RefCell::new(None),
            synthetic_page: Cell::new(initial_synthetic),
            pending_synthetic: Cell::new(initial_synthetic),
            browser_pid: Cell::new(None),
            bounds: Cell::new(RECT::default()),
            visible: Cell::new(true),
            color_scheme: Cell::new(initial_scheme),
        });

        if let Some(env) = shared_env {
            Self::create_controller_on_env(
                parent,
                is_private,
                env,
                Rc::clone(&inner),
                startup_sync,
                callbacks,
            );
            return Ok(Self { inner });
        }

        let raw_options = CoreWebView2EnvironmentOptions::default();
        let browser_args =
            build_memory_browser_args(RENDERER_PROCESS_LIMIT.load(Ordering::Relaxed));
        unsafe {
            raw_options.set_are_browser_extensions_enabled(true);
            raw_options.set_additional_browser_arguments(browser_args);
        };
        let options: ICoreWebView2EnvironmentOptions = raw_options.into();
        let user_data_hstring = user_data_dir
            .as_ref()
            .map(|dir| HSTRING::from(dir.to_string_lossy().as_ref()));
        let user_data_pcwstr = user_data_hstring
            .as_ref()
            .map_or(PCWSTR::null(), |s| PCWSTR::from_raw(s.as_ptr()));

        let startup_sync_cell = RefCell::new(startup_sync);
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
                let sync_for_ctrl = startup_sync_cell.borrow_mut().take();
                Self::create_controller_on_env(
                    parent,
                    is_private,
                    env,
                    Rc::clone(&inner_env),
                    sync_for_ctrl,
                    callbacks,
                );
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

    pub fn environment(&self) -> Option<ICoreWebView2Environment> {
        self.inner.environment.borrow().clone()
    }

    fn create_controller_on_env(
        parent: HWND,
        is_private: bool,
        env: ICoreWebView2Environment,
        inner_ctrl: Rc<Inner>,
        sync_for_ctrl: Option<StartupExtensionSync>,
        cbs: WebViewCallbacks,
    ) {
        *inner_ctrl.environment.borrow_mut() = Some(env.clone());
        let inner_done = Rc::clone(&inner_ctrl);
        let error_cb = Rc::clone(&cbs.on_error);
        let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |ctrl_err, controller| {
                if let Err(err) = ctrl_err {
                    debug_log_com_error(parent, "CreateCoreWebView2Controller", &err);
                    (error_cb)(format!("Failed to create WebView2 controller: {err}"));
                    return Ok(());
                }
                let Some(controller) = controller else {
                    (error_cb)("WebView2 controller creation returned null".to_string());
                    return Ok(());
                };

                Self::on_controller_created(&inner_done, controller, sync_for_ctrl, cbs);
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
                        debug_log_com_error(parent, "CreateCoreWebView2ControllerOptions", &err);
                    }
                },
                Err(err) => {
                    debug_log_com_error(parent, "Cast ICoreWebView2Environment10", &err);
                }
            }
        } else if let Err(err) = unsafe { env.CreateCoreWebView2Controller(parent, &ctrl_handler) }
        {
            debug_log_com_error(parent, "CreateCoreWebView2Controller", &err);
        }
    }

    fn on_controller_created(
        inner: &Rc<Inner>,
        controller: ICoreWebView2Controller,
        startup_sync: Option<StartupExtensionSync>,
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

        let mut bpid = 0u32;
        if unsafe { webview.BrowserProcessId(&mut bpid) }.is_ok() && bpid != 0 {
            inner.browser_pid.set(Some(bpid));
        }

        if let Ok(settings) = unsafe { webview.Settings() } {
            let _ = unsafe { settings.SetIsBuiltInErrorPageEnabled(false) };
            let _ = unsafe { settings.SetIsStatusBarEnabled(false) };
            if let Ok(s4) = settings.cast::<ICoreWebView2Settings4>() {
                let _ = unsafe { s4.SetIsPasswordAutosaveEnabled(false) };
                let _ = unsafe { s4.SetIsGeneralAutofillEnabled(false) };
            }
            if let Ok(s6) = settings.cast::<ICoreWebView2Settings6>() {
                let _ = unsafe { s6.SetIsSwipeNavigationEnabled(false) };
            }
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
        let pending_newtab = inner.pending_newtab_html.borrow_mut().take();
        *inner.controller.borrow_mut() = Some(controller);
        *inner.webview.borrow_mut() = Some(webview.clone());

        let parent_hwnd = inner.parent;
        let on_ready = Rc::clone(&callbacks.on_ready);
        let inner_nav = Rc::clone(inner);
        let navigate_pending = Rc::new(move || {
            if let Some(html) = &pending_newtab {
                *inner_nav.showing_error_for.borrow_mut() = None;
                inner_nav
                    .synthetic_page
                    .set(inner_nav.pending_synthetic.get());
                let hhtml = HSTRING::from(html.as_str());
                if let Err(err) = unsafe { webview.NavigateToString(&hhtml) } {
                    debug_log_com_error(parent_hwnd, "ICoreWebView2::NavigateToString", &err);
                }
            } else if let Some(url) = &pending {
                if !url.is_empty() {
                    let hurl = HSTRING::from(url.as_str());
                    if let Err(err) = unsafe { webview.Navigate(&hurl) } {
                        debug_log_com_error(parent_hwnd, "ICoreWebView2::Navigate", &err);
                    }
                }
            }
            (on_ready)();
        });

        if let Some((entries, on_synced)) = startup_sync {
            if !entries.is_empty() {
                if let Some(wv) = inner.webview.borrow().clone() {
                    EnvironmentExtensions::sync_startup_extensions(&wv, entries, move |updated| {
                        on_synced(updated);
                        navigate_pending();
                    });
                    return;
                }
            }
        }
        navigate_pending();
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

                let cur_syn = inner_ref.synthetic_page.get();
                if inner_ref.known_settings_data_uris.borrow().contains(&uri)
                    || ((uri.starts_with("data:text/html;") || uri == "about:blank")
                        && cur_syn == SyntheticPage::Settings)
                {
                    if inner_ref.showing_error_for.borrow().is_none() {
                        if uri.starts_with("data:text/html;") {
                            inner_ref.known_settings_data_uris.borrow_mut().insert(uri);
                        }
                        inner_ref.synthetic_page.set(SyntheticPage::Settings);
                        on_url(SETTINGS_URL.to_string());
                    }
                } else if inner_ref.known_history_data_uris.borrow().contains(&uri)
                    || ((uri.starts_with("data:text/html;") || uri == "about:blank")
                        && cur_syn == SyntheticPage::History)
                {
                    if inner_ref.showing_error_for.borrow().is_none() {
                        if uri.starts_with("data:text/html;") {
                            inner_ref.known_history_data_uris.borrow_mut().insert(uri);
                        }
                        inner_ref.synthetic_page.set(SyntheticPage::History);
                        on_url(HISTORY_URL.to_string());
                    }
                } else if uri == "about:blank"
                    || inner_ref.known_newtab_data_uris.borrow().contains(&uri)
                {
                    if inner_ref.showing_error_for.borrow().is_none() {
                        inner_ref.synthetic_page.set(SyntheticPage::NewTab);
                        on_url(NEWTAB_URL.to_string());
                    }
                } else if uri.starts_with("data:text/html;") && cur_syn == SyntheticPage::NewTab {
                    inner_ref.known_newtab_data_uris.borrow_mut().insert(uri);
                } else if !uri.is_empty() {
                    *inner_ref.showing_error_for.borrow_mut() = None;
                    inner_ref.synthetic_page.set(SyntheticPage::None);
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
                    if let Some(mapped) = inner_ref.map_display_url(&url) {
                        on_url(mapped);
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

        // NavigationCompleted (syncs loading state, URL, title, history, and error page)
        {
            let inner_ref = Rc::clone(inner);
            let on_url = Rc::clone(&callbacks.on_url_changed);
            let on_title = Rc::clone(&callbacks.on_title_changed);
            let on_state = Rc::clone(&callbacks.on_state_changed);
            let on_nav_done = callbacks.on_navigation_completed.as_ref().map(Rc::clone);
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
                        if should_show_navigation_error(error_status)
                            && inner_ref.controller.borrow().is_some()
                            && inner_ref.webview.borrow().is_some()
                        {
                            let failed_url = tracked_url.unwrap_or_else(|| read_source(&wv));
                            if !failed_url.trim().is_empty() && !failed_url.starts_with("data:") {
                                on_failed(failed_url, error_status);
                            }
                        }
                        return Ok(());
                    }

                    let url = read_source(&wv);
                    let mapped_opt = inner_ref.map_display_url(&url);
                    if let Some(ref mapped) = mapped_opt {
                        on_url(mapped.clone());
                    }
                    let title = if inner_ref.showing_error_for.borrow().is_none() {
                        let t = read_title(&wv);
                        on_title(t.clone());
                        t
                    } else {
                        String::new()
                    };
                    if inner_ref.showing_error_for.borrow().is_none() {
                        if let (Some(done_cb), Some(recorded_url)) =
                            (on_nav_done.as_ref(), mapped_opt)
                        {
                            done_cb(recorded_url, title);
                        }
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
                } else if ctrl && shift && !alt && vkey == u32::from(b'E') {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::OpenExtensions);
                } else if ctrl && !shift && !alt && vkey == u32::from(VK_OEM_COMMA.0) {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::OpenSettings);
                } else if ctrl && !shift && !alt && vkey == u32::from(b'D') {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::ToggleBookmark);
                } else if ctrl && !shift && !alt && vkey == u32::from(b'B') {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::ManageBookmarks);
                } else if ctrl && !shift && !alt && vkey == u32::from(b'H') {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::OpenHistory);
                } else if ctrl && !shift && !alt && vkey == u32::from(b'J') {
                    let _ = unsafe { args.SetHandled(true) };
                    on_shortcut(Shortcut::OpenDownloads);
                } else if !ctrl && !shift && !alt && vkey == u32::from(VK_ESCAPE.0) {
                    on_shortcut(Shortcut::Escape);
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

        // Downloads (ICoreWebView2_4::add_DownloadStarting)
        if let Some(on_start) = callbacks.on_download_starting.as_ref().map(Rc::clone) {
            if let Ok(wv4) = webview.cast::<ICoreWebView2_4>() {
                let on_prog = callbacks.on_download_progress.as_ref().map(Rc::clone);
                let on_st = callbacks.on_download_state.as_ref().map(Rc::clone);
                let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let Ok(op) = (unsafe { args.DownloadOperation() }) else {
                        return Ok(());
                    };
                    let mut uri_raw = PWSTR::null();
                    let url = if unsafe { op.Uri(&mut uri_raw) }.is_ok() {
                        take_pwstr(uri_raw)
                    } else {
                        String::new()
                    };
                    let mut path_raw = PWSTR::null();
                    let suggested = if unsafe { args.ResultFilePath(&mut path_raw) }.is_ok() {
                        take_pwstr(path_raw)
                    } else {
                        String::new()
                    };
                    let mut total_bytes = -1i64;
                    let _ = unsafe { op.TotalBytesToReceive(&mut total_bytes) };

                    let deferral = unsafe { args.GetDeferral() }.ok();
                    if let Some((dl_id, target_path)) =
                        on_start(url, suggested, total_bytes, op.clone())
                    {
                        let hpath = HSTRING::from(target_path.to_string_lossy().as_ref());
                        let _ = unsafe { args.SetResultFilePath(&hpath) };
                        let _ = unsafe { args.SetHandled(true) };

                        if let Some(ref prog_cb) = on_prog {
                            let cb = Rc::clone(prog_cb);
                            let ph = BytesReceivedChangedEventHandler::create(Box::new(
                                move |sender, _| {
                                    if let Some(op_ref) = sender {
                                        let mut rec = 0i64;
                                        let mut tot = -1i64;
                                        let _ = unsafe { op_ref.BytesReceived(&mut rec) };
                                        let _ = unsafe { op_ref.TotalBytesToReceive(&mut tot) };
                                        cb(dl_id, rec, tot);
                                    }
                                    Ok(())
                                },
                            ));
                            let mut tok = 0;
                            let _ = unsafe { op.add_BytesReceivedChanged(&ph, &mut tok) };
                        }

                        if let Some(ref st_cb) = on_st {
                            let cb = Rc::clone(st_cb);
                            let sh =
                                StateChangedEventHandler::create(Box::new(move |sender, _| {
                                    if let Some(op_ref) = sender {
                                        let mut raw_state = Default::default();
                                        let mut rec = 0i64;
                                        let mut tot = -1i64;
                                        let _ = unsafe { op_ref.State(&mut raw_state) };
                                        let _ = unsafe { op_ref.BytesReceived(&mut rec) };
                                        let _ = unsafe { op_ref.TotalBytesToReceive(&mut tot) };
                                        let mapped = if raw_state
                                            == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED
                                        {
                                            DownloadState::Completed
                                        } else if raw_state
                                            == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED
                                        {
                                            let mut reason = Default::default();
                                            let _ = unsafe { op_ref.InterruptReason(&mut reason) };
                                            DownloadState::Interrupted(format!("{reason:?}"))
                                        } else {
                                            DownloadState::InProgress
                                        };
                                        cb(dl_id, mapped, rec, tot);
                                    }
                                    Ok(())
                                }));
                            let mut tok = 0;
                            let _ = unsafe { op.add_StateChanged(&sh, &mut tok) };
                        }
                    } else {
                        let _ = unsafe { args.SetCancel(true) };
                        let _ = unsafe { args.SetHandled(true) };
                    }
                    if let Some(d) = deferral {
                        let _ = unsafe { d.Complete() };
                    }
                    Ok(())
                }));
                let mut token = 0;
                if unsafe { wv4.add_DownloadStarting(&handler, &mut token) }.is_ok() {
                    inner.tokens.borrow_mut().download_starting = Some(token);
                }
            }
        }

        if let Some(cb) = callbacks.on_got_focus.as_ref().map(Rc::clone) {
            let handler = FocusChangedEventHandler::create(Box::new(move |_, _| {
                cb();
                Ok(())
            }));
            let mut token = 0;
            if unsafe { controller.add_GotFocus(&handler, &mut token) }.is_ok() {
                inner.tokens.borrow_mut().got_focus = Some(token);
            }
        }
        if let Some(cb) = callbacks.on_lost_focus.as_ref().map(Rc::clone) {
            let handler = FocusChangedEventHandler::create(Box::new(move |_, _| {
                cb();
                Ok(())
            }));
            let mut token = 0;
            if unsafe { controller.add_LostFocus(&handler, &mut token) }.is_ok() {
                inner.tokens.borrow_mut().lost_focus = Some(token);
            }
        }
        Ok(())
    }

    pub fn navigate(&self, url: &str) -> Result<()> {
        *self.inner.showing_error_for.borrow_mut() = None;
        self.inner.synthetic_page.set(SyntheticPage::None);
        self.inner.pending_synthetic.set(SyntheticPage::None);
        *self.inner.pending_newtab_html.borrow_mut() = None;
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

    pub fn navigate_to_newtab(&self, html: &str) -> Result<()> {
        *self.inner.showing_error_for.borrow_mut() = None;
        self.inner.synthetic_page.set(SyntheticPage::NewTab);
        self.inner.pending_synthetic.set(SyntheticPage::NewTab);
        *self.inner.pending_url.borrow_mut() = None;
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            let hhtml = HSTRING::from(html);
            unsafe { wv.NavigateToString(&hhtml) }.map_err(|err| {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::NavigateToString", &err);
                anyhow!("Failed to render New Tab page: {err}")
            })?;
        } else {
            *self.inner.pending_newtab_html.borrow_mut() = Some(html.to_string());
        }
        Ok(())
    }

    pub fn navigate_to_settings(&self, html: &str) -> Result<()> {
        *self.inner.showing_error_for.borrow_mut() = None;
        self.inner.synthetic_page.set(SyntheticPage::Settings);
        self.inner.pending_synthetic.set(SyntheticPage::Settings);
        *self.inner.pending_url.borrow_mut() = None;
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            let hhtml = HSTRING::from(html);
            unsafe { wv.NavigateToString(&hhtml) }.map_err(|err| {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::NavigateToString", &err);
                anyhow!("Failed to render Settings page: {err}")
            })?;
        } else {
            *self.inner.pending_newtab_html.borrow_mut() = Some(html.to_string());
        }
        Ok(())
    }

    pub fn navigate_to_history(&self, html: &str) -> Result<()> {
        *self.inner.showing_error_for.borrow_mut() = None;
        self.inner.synthetic_page.set(SyntheticPage::History);
        self.inner.pending_synthetic.set(SyntheticPage::History);
        *self.inner.pending_url.borrow_mut() = None;
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            let hhtml = HSTRING::from(html);
            unsafe { wv.NavigateToString(&hhtml) }.map_err(|err| {
                debug_log_com_error(self.inner.parent, "ICoreWebView2::NavigateToString", &err);
                anyhow!("Failed to render History page: {err}")
            })?;
        } else {
            *self.inner.pending_newtab_html.borrow_mut() = Some(html.to_string());
        }
        Ok(())
    }

    pub fn has_live_controller(&self) -> bool {
        self.inner.controller.borrow().is_some() && self.inner.webview.borrow().is_some()
    }

    pub fn show_error_page(&self, failed_url: &str, html: &str) -> Result<()> {
        if !self.has_live_controller() || failed_url.trim().is_empty() {
            return Ok(());
        }
        let safe_html = validate_error_html(html).unwrap_or(MINIMAL_ERROR_HTML);
        *self.inner.showing_error_for.borrow_mut() = Some(failed_url.to_string());
        self.inner.synthetic_page.set(SyntheticPage::None);
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            let hhtml = HSTRING::from(safe_html);
            if let Err(err) = unsafe { wv.NavigateToString(&hhtml) } {
                #[cfg(debug_assertions)]
                eprintln!(
                    "[myna::error_page] NavigateToString failed for {failed_url}: 0x{:08X} ({})",
                    err.code().0 as u32,
                    err.message()
                );
                return Err(anyhow!("Failed to show error page: {err}"));
            }
        }
        Ok(())
    }

    /// Sends a string message from the host to scripts running inside the page.
    pub fn post_web_message(&self, msg: &str) -> Result<()> {
        let Some(wv) = self.inner.webview.borrow().as_ref().cloned() else {
            return Ok(());
        };
        let hmsg = HSTRING::from(msg);
        unsafe { wv.PostWebMessageAsString(&hmsg) }.map_err(|err| {
            debug_log_com_error(
                self.inner.parent,
                "ICoreWebView2::PostWebMessageAsString",
                &err,
            );
            anyhow!("Failed to post web message: {err}")
        })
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

    pub fn browser_process_id(&self) -> Option<u32> {
        self.inner.browser_pid.get()
    }

    /// Queries `ICoreWebView2_8::IsDocumentPlayingAudio` when available.
    pub fn is_playing_audio(&self) -> bool {
        let Some(wv) = self.inner.webview.borrow().as_ref().cloned() else {
            return false;
        };
        let Ok(wv8) = wv.cast::<ICoreWebView2_8>() else {
            return false;
        };
        let mut playing = BOOL::default();
        unsafe { wv8.IsDocumentPlayingAudio(&mut playing) }.is_ok() && playing.as_bool()
    }

    pub fn close(&self) {
        let tokens = std::mem::take(&mut *self.inner.tokens.borrow_mut());
        let controller = self.inner.controller.borrow_mut().take();
        let webview = self.inner.webview.borrow_mut().take();
        *self.inner.environment.borrow_mut() = None;
        self.inner.known_newtab_data_uris.borrow_mut().clear();
        self.inner.known_settings_data_uris.borrow_mut().clear();
        self.inner.known_history_data_uris.borrow_mut().clear();
        *self.inner.pending_url.borrow_mut() = None;
        *self.inner.pending_newtab_html.borrow_mut() = None;
        self.inner.navigating_urls.borrow_mut().clear();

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
            if let Some(t) = tokens.download_starting {
                if let Ok(wv4) = wv.cast::<ICoreWebView2_4>() {
                    let _ = unsafe { wv4.remove_DownloadStarting(t) };
                }
            }
        }

        if let Some(ctrl) = controller {
            if let Some(t) = tokens.accelerator_key_pressed {
                let _ = unsafe { ctrl.remove_AcceleratorKeyPressed(t) };
            }
            if let Some(t) = tokens.got_focus {
                let _ = unsafe { ctrl.remove_GotFocus(t) };
            }
            if let Some(t) = tokens.lost_focus {
                let _ = unsafe { ctrl.remove_LostFocus(t) };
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

/// Helper around WebView2's `ICoreWebView2Profile7` and `ICoreWebView2BrowserExtension` APIs.
pub struct EnvironmentExtensions;

impl EnvironmentExtensions {
    pub fn add_extension<F: FnOnce(Result<(String, String)>) + 'static>(
        bv: &BrowserWebView,
        folder: &Path,
        on_done: F,
    ) {
        let Some(wv) = bv.inner.webview.borrow().clone() else {
            on_done(Err(anyhow!("WebView2 is not ready yet")));
            return;
        };
        let profile = match profile7(&wv) {
            Ok(p) => p,
            Err(err) => {
                on_done(Err(err));
                return;
            }
        };
        let hpath = HSTRING::from(folder.to_string_lossy().as_ref());
        let cb = RefCell::new(Some(on_done));
        let handler =
            ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |err, ext_opt| {
                let Some(done) = cb.borrow_mut().take() else {
                    return Ok(());
                };
                if let Err(e) = err {
                    done(Err(anyhow!("AddBrowserExtension failed: {e}")));
                    return Ok(());
                }
                let Some(ext) = ext_opt else {
                    done(Err(anyhow!("AddBrowserExtension returned null extension")));
                    return Ok(());
                };
                let (id, name, _) = read_extension_info(&ext);
                done(Ok((id, name)));
                Ok(())
            }));
        if let Err(err) = unsafe { profile.AddBrowserExtension(&hpath, &handler) } {
            debug_log_com_error(
                bv.inner.parent,
                "ICoreWebView2Profile7::AddBrowserExtension",
                &err,
            );
        }
    }

    pub fn set_extension_enabled<F: FnOnce(Result<()>) + 'static>(
        bv: &BrowserWebView,
        ext_id: &str,
        enabled: bool,
        on_done: F,
    ) {
        let Some(wv) = bv.inner.webview.borrow().clone() else {
            on_done(Err(anyhow!("WebView2 is not ready yet")));
            return;
        };
        let target_id = ext_id.to_string();
        let cb = RefCell::new(Some(on_done));
        fetch_profile_extensions(&wv, move |res| {
            let Some(done) = cb.borrow_mut().take() else {
                return;
            };
            match res {
                Err(err) => done(Err(err)),
                Ok(exts) => {
                    let Some((_, _, _, ext)) =
                        exts.into_iter().find(|(id, _, _, _)| id == &target_id)
                    else {
                        done(Ok(()));
                        return;
                    };
                    let inner_cb = RefCell::new(Some(done));
                    let handler =
                        BrowserExtensionEnableCompletedHandler::create(Box::new(move |err| {
                            if let Some(finish) = inner_cb.borrow_mut().take() {
                                finish(err.map_err(|e| anyhow!("Enable failed: {e}")));
                            }
                            Ok(())
                        }));
                    if let Err(err) = unsafe { ext.Enable(enabled, &handler) } {
                        debug_log_com_error(
                            HWND::default(),
                            "ICoreWebView2BrowserExtension::Enable",
                            &err,
                        );
                    }
                }
            }
        });
    }

    pub fn remove_extension<F: FnOnce(Result<()>) + 'static>(
        bv: &BrowserWebView,
        ext_id: &str,
        on_done: F,
    ) {
        let Some(wv) = bv.inner.webview.borrow().clone() else {
            on_done(Err(anyhow!("WebView2 is not ready yet")));
            return;
        };
        let target_id = ext_id.to_string();
        let cb = RefCell::new(Some(on_done));
        fetch_profile_extensions(&wv, move |res| {
            let Some(done) = cb.borrow_mut().take() else {
                return;
            };
            match res {
                Err(err) => done(Err(err)),
                Ok(exts) => {
                    let Some((_, _, _, ext)) =
                        exts.into_iter().find(|(id, _, _, _)| id == &target_id)
                    else {
                        done(Ok(()));
                        return;
                    };
                    let inner_cb = RefCell::new(Some(done));
                    let handler =
                        BrowserExtensionRemoveCompletedHandler::create(Box::new(move |err| {
                            if let Some(finish) = inner_cb.borrow_mut().take() {
                                finish(err.map_err(|e| anyhow!("Remove failed: {e}")));
                            }
                            Ok(())
                        }));
                    if let Err(err) = unsafe { ext.Remove(&handler) } {
                        debug_log_com_error(
                            HWND::default(),
                            "ICoreWebView2BrowserExtension::Remove",
                            &err,
                        );
                    }
                }
            }
        });
    }

    pub fn sync_startup_extensions<F: FnOnce(Vec<ExtensionEntry>) + 'static>(
        webview: &ICoreWebView2,
        entries: Vec<ExtensionEntry>,
        on_done: F,
    ) {
        let Ok(profile) = profile7(webview) else {
            on_done(entries);
            return;
        };
        let cb = RefCell::new(Some(on_done));
        fetch_profile_extensions(webview, move |res| {
            let Some(done) = cb.borrow_mut().take() else {
                return;
            };
            let existing = res.unwrap_or_default();
            sync_step(0, entries, existing, profile, Box::new(done));
        });
    }
}

fn sync_step(
    idx: usize,
    entries: Vec<ExtensionEntry>,
    existing: Vec<(String, String, bool, ICoreWebView2BrowserExtension)>,
    profile: ICoreWebView2Profile7,
    on_done: Box<dyn FnOnce(Vec<ExtensionEntry>)>,
) {
    if idx >= entries.len() {
        on_done(entries);
        return;
    }

    let entry = entries[idx].clone();
    if let Some((_, _, cur_enabled, ext)) = existing.iter().find(|(id, _, _, _)| id == &entry.id) {
        if *cur_enabled != entry.enabled {
            let ext = ext.clone();
            let state_cell = Rc::new(RefCell::new(Some((entries, existing, profile, on_done))));
            let state_cb = Rc::clone(&state_cell);
            let handler = BrowserExtensionEnableCompletedHandler::create(Box::new(move |_| {
                if let Some((entries_inner, existing_inner, profile_inner, done)) =
                    state_cb.borrow_mut().take()
                {
                    sync_step(idx + 1, entries_inner, existing_inner, profile_inner, done);
                }
                Ok(())
            }));
            if unsafe { ext.Enable(entry.enabled, &handler) }.is_err() {
                if let Some((entries_fallback, _, _, done)) = state_cell.borrow_mut().take() {
                    done(entries_fallback);
                }
            }
            return;
        }
        sync_step(idx + 1, entries, existing, profile, on_done);
        return;
    }

    if !entry.enabled {
        sync_step(idx + 1, entries, existing, profile, on_done);
        return;
    }

    let Ok(dir) = resolve_extension_dir(&entry) else {
        sync_step(idx + 1, entries, existing, profile, on_done);
        return;
    };
    if !dir.join("manifest.json").is_file() {
        sync_step(idx + 1, entries, existing, profile, on_done);
        return;
    }

    let hpath = HSTRING::from(dir.to_string_lossy().as_ref());
    let state_cell = Rc::new(RefCell::new(Some((entries, existing, profile, on_done))));
    let state_cb = Rc::clone(&state_cell);
    let handler =
        ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |err, ext_opt| {
            let Some((mut entries_inner, existing_inner, profile_inner, done)) =
                state_cb.borrow_mut().take()
            else {
                return Ok(());
            };
            if err.is_ok() {
                if let Some(ext) = ext_opt {
                    let (wv2_id, wv2_name, _) = read_extension_info(&ext);
                    apply_synced_id(&mut entries_inner, idx, &wv2_id, &wv2_name);
                }
            }
            sync_step(idx + 1, entries_inner, existing_inner, profile_inner, done);
            Ok(())
        }));
    let prof = state_cell
        .borrow()
        .as_ref()
        .expect("state present")
        .2
        .clone();
    if unsafe { prof.AddBrowserExtension(&hpath, &handler) }.is_err() {
        if let Some((entries_fb, existing_fb, profile_fb, done_fb)) = state_cell.borrow_mut().take()
        {
            sync_step(idx + 1, entries_fb, existing_fb, profile_fb, done_fb);
        }
    }
}

fn profile7(webview: &ICoreWebView2) -> Result<ICoreWebView2Profile7> {
    let wv13: ICoreWebView2_13 = webview
        .cast()
        .map_err(|e| anyhow!("ICoreWebView2_13 unsupported: {e}"))?;
    let profile =
        unsafe { wv13.Profile() }.map_err(|e| anyhow!("Failed to query WebView2 profile: {e}"))?;
    profile
        .cast::<ICoreWebView2Profile7>()
        .map_err(|e| anyhow!("WebView2 Profile7 extensions API unavailable: {e}"))
}

fn fetch_profile_extensions<
    F: FnOnce(Result<Vec<(String, String, bool, ICoreWebView2BrowserExtension)>>) + 'static,
>(
    webview: &ICoreWebView2,
    on_done: F,
) {
    let profile = match profile7(webview) {
        Ok(p) => p,
        Err(err) => {
            on_done(Err(err));
            return;
        }
    };
    let cb = Rc::new(RefCell::new(Some(on_done)));
    let cb_inner = Rc::clone(&cb);
    let handler =
        ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |err, list| {
            let Some(done) = cb_inner.borrow_mut().take() else {
                return Ok(());
            };
            if let Err(e) = err {
                done(Err(anyhow!("GetBrowserExtensions failed: {e}")));
                return Ok(());
            }
            let Some(list) = list else {
                done(Ok(Vec::new()));
                return Ok(());
            };
            let mut count = 0u32;
            if unsafe { list.Count(&mut count) }.is_err() {
                done(Ok(Vec::new()));
                return Ok(());
            }
            let mut out = Vec::with_capacity(count as usize);
            for i in 0..count {
                if let Ok(ext) = unsafe { list.GetValueAtIndex(i) } {
                    let (id, name, enabled) = read_extension_info(&ext);
                    out.push((id, name, enabled, ext));
                }
            }
            done(Ok(out));
            Ok(())
        }));
    if let Err(err) = unsafe { profile.GetBrowserExtensions(&handler) } {
        if let Some(done) = cb.borrow_mut().take() {
            done(Err(anyhow!("GetBrowserExtensions call failed: {err}")));
        }
    }
}

fn read_extension_info(ext: &ICoreWebView2BrowserExtension) -> (String, String, bool) {
    let mut id_raw = PWSTR::null();
    let id = if unsafe { ext.Id(&mut id_raw) }.is_ok() {
        take_pwstr(id_raw)
    } else {
        String::new()
    };
    let mut name_raw = PWSTR::null();
    let name = if unsafe { ext.Name(&mut name_raw) }.is_ok() {
        take_pwstr(name_raw)
    } else {
        String::new()
    };
    let mut enabled = BOOL::default();
    let _ = unsafe { ext.IsEnabled(&mut enabled) };
    (id, name, enabled.as_bool())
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

pub fn should_show_navigation_error(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> bool {
    status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
        && status != COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN
        && status.0 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suppresses_benign_navigation_error_statuses() {
        assert!(!should_show_navigation_error(
            COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
        ));
        assert!(!should_show_navigation_error(
            COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN
        ));
        assert!(!should_show_navigation_error(
            COREWEBVIEW2_WEB_ERROR_STATUS(0)
        ));
        assert!(should_show_navigation_error(
            webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED
        ));
    }

    #[test]
    fn builds_memory_browser_args_with_and_without_renderer_limit() {
        let unlimited = build_memory_browser_args(0);
        assert!(unlimited.contains("--enable-features=MemorySaver"));
        assert!(unlimited.contains("--disable-sync"));
        assert!(unlimited.contains("--disable-breakpad"));
        assert!(!unlimited.contains("--renderer-process-limit"));
        assert!(!unlimited.contains("--disable-renderer-backgrounding"));
        assert!(!unlimited.contains("--disable-gpu"));

        let limited = build_memory_browser_args(2);
        assert!(limited.contains("--renderer-process-limit=2"));

        let clamped_low = build_memory_browser_args(1);
        assert!(clamped_low.contains("--renderer-process-limit=2"));
    }
}
