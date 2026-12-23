pub mod draw;
pub mod extension_popup_window;
pub mod extensions_dialog;
pub mod extensions_popup;
pub mod popup_menu;
pub mod settings_dialog;
pub mod tab_bar;
pub mod theme;
pub mod theme_palette;
pub mod toolbar;
pub mod update_dialog;

use anyhow::Result;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, EnumFontFamiliesExW, GetDC, ReleaseDC, CLEARTYPE_QUALITY,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE, FW_NORMAL, HDC, HFONT,
    LOGFONTW, OUT_DEFAULT_PRECIS, TEXTMETRICW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, MessageBoxW, PostMessageW, MB_ICONINFORMATION, MB_OK, WM_COMMAND,
};

use crate::config::Theme;
use crate::util::to_wide;
use crate::webview::BrowserWebView;
use draw::GraphicsCanvas;
use popup_menu::PopupMenu;
use tab_bar::TabBar;
use theme::{
    apply_rounded_window_corners, apply_title_bar_dark_mode, resolve_effective_theme,
    EffectiveTheme, ThemeResources,
};
use theme_palette::palette_for;
use toolbar::Toolbar;

pub const ID_MENU_NEW_TAB: u32 = 2005;
pub const ID_MENU_NEW_PRIVATE: u32 = 2001;
pub const ID_MENU_SETTINGS: u32 = 2002;
pub const ID_MENU_EXTENSIONS: u32 = 2006;
pub const ID_MENU_ABOUT: u32 = 2003;
pub const ID_MENU_EXIT: u32 = 2004;

pub struct Ui {
    pub tab_bar: TabBar,
    pub toolbar: Toolbar,
    font: HFONT,
    dpi: u32,
    theme: ThemeResources,
}

impl Ui {
    pub fn create(parent: HWND, theme_setting: Theme) -> Result<Self> {
        let dpi = window_dpi(parent);
        let font = create_ui_font(dpi);
        let effective = resolve_effective_theme(theme_setting);
        let tab_bar = TabBar::create(parent, dpi, effective)?;
        let toolbar = Toolbar::create(parent, font, effective)?;
        let theme = ThemeResources::new(effective);
        let ui = Self {
            tab_bar,
            toolbar,
            font,
            dpi,
            theme,
        };
        ui.apply_to_window(parent);
        Ok(ui)
    }

    pub fn dpi(&self) -> u32 {
        self.dpi
    }

    pub fn effective_theme(&self) -> EffectiveTheme {
        self.theme.effective
    }

    pub fn apply_theme(&mut self, parent: HWND, theme_setting: Theme) -> EffectiveTheme {
        let effective = resolve_effective_theme(theme_setting);
        self.theme = ThemeResources::new(effective);
        self.apply_to_window(parent);
        effective
    }

    fn apply_to_window(&self, parent: HWND) {
        let dark = self.theme.effective.is_dark();
        apply_title_bar_dark_mode(parent, dark);
        apply_rounded_window_corners(parent);
        self.tab_bar.apply_theme(self.theme.effective);
        self.toolbar.apply_theme(self.theme.effective);
    }

    pub fn erase_background(&self, parent: HWND, hdc: HDC) -> LRESULT {
        let mut rect = RECT::default();
        if unsafe { GetClientRect(parent, &mut rect) }.is_ok() {
            let w = (rect.right - rect.left).max(1) as f32;
            let h = (rect.bottom - rect.top).max(1) as f32;
            if let Some(canvas) = GraphicsCanvas::from_hdc(hdc) {
                let palette = palette_for(self.theme.effective);
                canvas.fill_rect_gradient([0.0, 0.0, w, h], &palette.toolbar_gradient);
                return LRESULT(1);
            }
        }
        LRESULT(1)
    }

    pub fn handle_ctlcolor_edit(&self, hdc: HDC) -> LRESULT {
        self.theme.handle_ctlcolor_edit(hdc)
    }

    pub fn handle_ctlcolor_static(&self, hdc: HDC) -> LRESULT {
        self.theme.handle_ctlcolor_static(hdc)
    }

    pub fn update_dpi(&mut self, parent: HWND, new_dpi: u32) {
        if new_dpi == 0 || new_dpi == self.dpi {
            return;
        }
        self.dpi = new_dpi;
        let new_font = create_ui_font(new_dpi);
        if !new_font.0.is_null() {
            self.toolbar.set_font(new_font);
            if !self.font.0.is_null() {
                let _ = unsafe { DeleteObject(self.font.into()) };
            }
            self.font = new_font;
        }
        self.tab_bar.update_dpi(new_dpi);
        self.layout(parent, None);
    }

    pub fn layout(&self, parent: HWND, webview: Option<&BrowserWebView>) {
        let mut rect = RECT::default();
        if unsafe { GetClientRect(parent, &mut rect) }.is_err() {
            return;
        }
        let width = (rect.right - rect.left).max(0);
        let height = (rect.bottom - rect.top).max(0);
        let tab_bar_height = self.tab_bar.layout(0, width, self.dpi);
        let toolbar_height = self.toolbar.layout(tab_bar_height, width, self.dpi);
        let chrome_height = tab_bar_height + toolbar_height;
        if let Some(wv) = webview {
            wv.set_bounds(0, chrome_height, width, height.max(chrome_height));
        }
    }

    pub fn webview_bounds(&self, parent: HWND) -> RECT {
        let mut rect = RECT::default();
        let _ = unsafe { GetClientRect(parent, &mut rect) };
        let width = (rect.right - rect.left).max(0);
        let height = (rect.bottom - rect.top).max(0);
        let tab_h = (tab_bar::TAB_BAR_HEIGHT * self.dpi as i32) / 96;
        let toolbar_h = (56 * self.dpi as i32) / 96;
        let chrome_height = tab_h + toolbar_h;
        RECT {
            left: 0,
            top: chrome_height,
            right: width,
            bottom: height.max(chrome_height),
        }
    }

    /// Opens the custom candy popup menu below `anchor` and posts `WM_COMMAND` on selection.
    pub fn show_menu_with(parent: HWND, anchor: RECT, effective: EffectiveTheme, dpi: u32) {
        PopupMenu::show(parent, anchor, effective, dpi, |cmd_id| {
            let _ = unsafe {
                PostMessageW(Some(parent), WM_COMMAND, WPARAM(cmd_id as usize), LPARAM(0))
            };
        });
    }

    pub fn show_about(parent: HWND) {
        let title = to_wide("About Myna");
        let body = to_wide(&format!(
            "Myna {}\nA lightweight web browser written in Rust.",
            env!("CARGO_PKG_VERSION")
        ));
        unsafe {
            MessageBoxW(
                Some(parent),
                PCWSTR(body.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
}

impl Drop for Ui {
    fn drop(&mut self) {
        if !self.font.0.is_null() {
            let _ = unsafe { DeleteObject(self.font.into()) };
        }
    }
}

pub fn window_dpi(hwnd: HWND) -> u32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        96
    } else {
        dpi
    }
}

pub fn create_ui_font(dpi: u32) -> HFONT {
    // 10pt typographic height scaled by DPI; prefer Segoe UI Variable Text on Win11.
    let height = -((15 * dpi as i32) / 96);
    let face_name = if has_font_family("Segoe UI Variable Text") {
        "Segoe UI Variable Text"
    } else {
        "Segoe UI"
    };
    let face = to_wide(face_name);
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

fn has_font_family(name: &str) -> bool {
    let hdc = unsafe { GetDC(None) };
    if hdc.0.is_null() {
        return false;
    }
    let mut lf = LOGFONTW {
        lfCharSet: DEFAULT_CHARSET,
        ..Default::default()
    };
    for (dst, src) in lf.lfFaceName.iter_mut().zip(name.encode_utf16()) {
        *dst = src;
    }
    let mut found = false;
    unsafe {
        EnumFontFamiliesExW(
            hdc,
            &lf,
            Some(enum_font_family_proc),
            LPARAM(&mut found as *mut bool as isize),
            0,
        );
        ReleaseDC(None, hdc);
    }
    found
}

unsafe extern "system" fn enum_font_family_proc(
    _lpelfe: *const LOGFONTW,
    _lpntme: *const TEXTMETRICW,
    _font_type: u32,
    lparam: LPARAM,
) -> i32 {
    let found = lparam.0 as *mut bool;
    if !found.is_null() {
        unsafe { *found = true };
    }
    0
}
