use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Once;

use anyhow::{Context, Result};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetAncestor, GetClientRect,
    GetForegroundWindow, GetWindowLongPtrW, LoadCursorW, RegisterClassExW, SetWindowLongPtrW,
    SetWindowPos, GA_ROOT, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_NCDESTROY, WM_PAINT, WM_SIZE,
    WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::webview_user_data_dir;
use crate::ui::apply_owner_window_icons;
use crate::ui::draw::GraphicsCanvas;
use crate::ui::popup_menu::{compute_popup_position, monitor_work_area};
use crate::ui::theme::{apply_title_bar_dark_mode, apply_window_dwm_frame, EffectiveTheme};
use crate::ui::theme_palette::palette_for;
use crate::webview::{BrowserWebView, PreferredColorScheme, Shortcut, WebViewCallbacks};

static REGISTER_OVERLAY_CLASS: Once = Once::new();

const POPUP_BASE_W: i32 = 320;
const POPUP_BASE_H: i32 = 400;

struct OverlayInner {
    hwnd: HWND,
    slot_idx: usize,
    effective: EffectiveTheme,
    dpi: u32,
    webview: RefCell<Option<BrowserWebView>>,
    closed: Cell<bool>,
    on_dismiss: Rc<dyn Fn()>,
}

#[derive(Clone)]
pub struct ExtensionPopupWindow {
    inner: Rc<OverlayInner>,
}

impl ExtensionPopupWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        owner: HWND,
        slot_idx: usize,
        anchor_rect: RECT,
        url: String,
        shared_env: Option<ICoreWebView2Environment>,
        scheme: PreferredColorScheme,
        effective: EffectiveTheme,
        dpi: u32,
        on_dismiss: Rc<dyn Fn()>,
        on_fallback: Rc<dyn Fn(String)>,
    ) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None) }.context("Failed to get module handle")?;
        let class_name = w!("MynaExtensionPopupOverlay");
        REGISTER_OVERLAY_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(overlay_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        });

        let w = scale(POPUP_BASE_W, dpi);
        let h = scale(POPUP_BASE_H, dpi);
        let work = monitor_work_area(owner);
        let (x, y) = compute_popup_position(anchor_rect, w, h, work, dpi);

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                class_name,
                w!(""),
                WS_POPUP | WS_CLIPCHILDREN,
                x,
                y,
                w,
                h,
                Some(owner),
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .context("Failed to create extension popup overlay window")?;

        apply_title_bar_dark_mode(hwnd, effective.is_dark());
        apply_window_dwm_frame(hwnd, true);
        apply_owner_window_icons(owner, hwnd);

        let inner = Rc::new(OverlayInner {
            hwnd,
            slot_idx,
            effective,
            dpi,
            webview: RefCell::new(None),
            closed: Cell::new(false),
            on_dismiss,
        });
        let ptr = Box::into_raw(Box::new(Rc::clone(&inner)));
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize) };

        let _ = unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                w,
                h,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            )
        };

        let inner_shortcut = Rc::downgrade(&inner);
        let inner_lost = Rc::downgrade(&inner);
        let inner_err = Rc::downgrade(&inner);
        let url_fallback = url.clone();

        let callbacks = WebViewCallbacks {
            on_ready: Rc::new(|| {}),
            on_error: Rc::new(move |_err| {
                if let Some(overlay) = inner_err.upgrade() {
                    let already = overlay.closed.replace(true);
                    if !already {
                        (overlay.on_dismiss)();
                        let _ = unsafe { DestroyWindow(overlay.hwnd) };
                    }
                    (on_fallback)(url_fallback.clone());
                }
            }),
            on_url_changed: Rc::new(|_| {}),
            on_title_changed: Rc::new(|_| {}),
            on_state_changed: Rc::new(|_| {}),
            on_navigation_completed: None,
            on_navigation_failed: Rc::new(|_, _| {}),
            on_web_message: Rc::new(|_| {}),
            on_focus_address_bar: Rc::new(|| {}),
            on_shortcut: Rc::new(move |shortcut| {
                if shortcut == Shortcut::Escape {
                    if let Some(overlay) = inner_shortcut.upgrade() {
                        dismiss_overlay(&overlay);
                    }
                }
            }),
            on_download_starting: None,
            on_download_progress: None,
            on_download_state: None,
            on_got_focus: None,
            on_lost_focus: Some(Rc::new(move || {
                if let Some(overlay) = inner_lost.upgrade() {
                    // Close when focus truly leaves this popup overlay.
                    let fg = unsafe { GetForegroundWindow() };
                    let active = unsafe { GetActiveWindow() };
                    let fg_root = if fg.0.is_null() {
                        HWND::default()
                    } else {
                        unsafe { GetAncestor(fg, GA_ROOT) }
                    };
                    if fg_root != overlay.hwnd && active != overlay.hwnd {
                        dismiss_overlay(&overlay);
                    }
                }
            })),
        };

        let user_data_dir = webview_user_data_dir().ok();
        let wv = match BrowserWebView::create_with_shared_env(
            hwnd,
            user_data_dir,
            shared_env,
            url,
            scheme,
            false,
            None,
            callbacks,
        ) {
            Ok(wv) => wv,
            Err(err) => {
                inner.closed.set(true);
                let _ = unsafe { DestroyWindow(hwnd) };
                return Err(err);
            }
        };

        let inset = scale(1, dpi).max(1);
        wv.set_bounds(inset, inset, (w - inset).max(inset), (h - inset).max(inset));
        *inner.webview.borrow_mut() = Some(wv);

        Ok(Self { inner })
    }

    pub fn hwnd(&self) -> HWND {
        self.inner.hwnd
    }

    pub fn slot_idx(&self) -> usize {
        self.inner.slot_idx
    }

    pub fn set_preferred_color_scheme(&self, scheme: PreferredColorScheme) {
        if let Some(wv) = self.inner.webview.borrow().as_ref() {
            wv.set_preferred_color_scheme(scheme);
        }
    }

    pub fn close(&self) {
        if self.inner.closed.replace(true) {
            return;
        }
        if let Some(wv) = self.inner.webview.borrow_mut().take() {
            wv.close();
        }
        if !self.inner.hwnd.0.is_null() {
            let _ = unsafe { DestroyWindow(self.inner.hwnd) };
        }
    }
}

fn dismiss_overlay(inner: &Rc<OverlayInner>) {
    if inner.closed.replace(true) {
        return;
    }
    if let Some(wv) = inner.webview.borrow_mut().take() {
        wv.close();
    }
    (inner.on_dismiss)();
    if !inner.hwnd.0.is_null() {
        let _ = unsafe { DestroyWindow(inner.hwnd) };
    }
}

fn scale(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32) / 96
}

fn get_state(hwnd: HWND) -> Option<Rc<OverlayInner>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<OverlayInner>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if let Some(inner) = get_state(hwnd) {
                let mut rc = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut rc) };
                let w = (rc.right - rc.left).max(1) as f32;
                let h = (rc.bottom - rc.top).max(1) as f32;
                if let Some(canvas) = GraphicsCanvas::from_hdc(hdc) {
                    let palette = palette_for(inner.effective);
                    let dpi_scale = (inner.dpi as f32 / 96.0).max(1.0);
                    canvas.fill_rect_gradient([0.0, 0.0, w, h], &palette.popup_gradient);
                    canvas.rounded_rect_stroke(
                        [0.5, 0.5, w - 1.0, h - 1.0],
                        12.0 * dpi_scale,
                        palette.pill_border,
                        1.0 * dpi_scale,
                    );
                }
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            return LRESULT(0);
        }
        WM_SIZE => {
            if let Some(inner) = get_state(hwnd) {
                let w = (lparam.0 & 0xFFFF) as i16 as i32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let inset = scale(1, inner.dpi).max(1);
                if let Some(wv) = inner.webview.borrow().as_ref() {
                    wv.set_bounds(inset, inset, (w - inset).max(inset), (h - inset).max(inset));
                }
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                if let Some(inner) = get_state(hwnd) {
                    dismiss_overlay(&inner);
                }
                return LRESULT(0);
            }
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                if let Some(inner) = get_state(hwnd) {
                    dismiss_overlay(&inner);
                }
                return LRESULT(0);
            }
        }
        WM_CLOSE => {
            if let Some(inner) = get_state(hwnd) {
                dismiss_overlay(&inner);
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut Rc<OverlayInner>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
