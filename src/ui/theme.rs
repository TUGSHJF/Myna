use std::ffi::c_void;

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DeleteObject, InvalidateRect, SetBkColor, SetTextColor, HBRUSH, HDC,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::WindowsAndMessaging::{
    IsZoomed, SetWindowPos, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
};

use crate::config::Theme;
use crate::ui::theme_palette::{argb_to_colorref, palette_for};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectiveTheme {
    Light,
    Dark,
}

impl EffectiveTheme {
    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }
}

pub struct ThemeResources {
    pub effective: EffectiveTheme,
    pub bg_color: COLORREF,
    pub edit_color: COLORREF,
    pub text_color: COLORREF,
    pub bg_brush: HBRUSH,
    pub edit_brush: HBRUSH,
}

impl ThemeResources {
    pub fn new(effective: EffectiveTheme) -> Self {
        let palette = palette_for(effective);
        let bg_color = argb_to_colorref(palette.toolbar_gradient[0]);
        let edit_color = argb_to_colorref(palette.address_bg);
        let text_color = argb_to_colorref(palette.address_text);
        let bg_brush = unsafe { CreateSolidBrush(bg_color) };
        let edit_brush = unsafe { CreateSolidBrush(edit_color) };
        Self {
            effective,
            bg_color,
            edit_color,
            text_color,
            bg_brush,
            edit_brush,
        }
    }

    pub fn handle_ctlcolor_edit(&self, hdc: HDC) -> LRESULT {
        unsafe {
            SetTextColor(hdc, self.text_color);
            SetBkColor(hdc, self.edit_color);
        }
        LRESULT(self.edit_brush.0 as isize)
    }

    pub fn handle_ctlcolor_static(&self, hdc: HDC) -> LRESULT {
        unsafe {
            SetTextColor(hdc, self.text_color);
            SetBkColor(hdc, self.bg_color);
        }
        LRESULT(self.bg_brush.0 as isize)
    }
}

impl Drop for ThemeResources {
    fn drop(&mut self) {
        if !self.bg_brush.0.is_null() {
            let _ = unsafe { DeleteObject(self.bg_brush.into()) };
        }
        if !self.edit_brush.0.is_null() {
            let _ = unsafe { DeleteObject(self.edit_brush.into()) };
        }
    }
}

pub fn resolve_effective_theme(theme: Theme) -> EffectiveTheme {
    match theme {
        Theme::Light => EffectiveTheme::Light,
        Theme::Dark => EffectiveTheme::Dark,
        Theme::System => {
            if is_system_dark_mode() {
                EffectiveTheme::Dark
            } else {
                EffectiveTheme::Light
            }
        }
    }
}

/// Reads Windows `AppsUseLightTheme` (0 = dark, 1 = light). Defaults to light if unreadable.
pub fn is_system_dark_mode() -> bool {
    let mut value: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 0
}

/// Returns `true` if `WM_SETTINGCHANGE` `lParam` equals `"ImmersiveColorSet"`.
pub fn is_immersive_color_set_change(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    let ptr = PCWSTR(lparam.0 as *const u16);
    unsafe { ptr.to_string() }.is_ok_and(|s| s == "ImmersiveColorSet")
}

pub fn apply_title_bar_dark_mode(hwnd: HWND, dark: bool) {
    let use_dark = BOOL::from(dark);
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &use_dark as *const BOOL as *const c_void,
            std::mem::size_of::<BOOL>() as u32,
        )
    };
}

pub fn apply_window_dwm_frame(hwnd: HWND, rounded: bool) {
    let pref = if rounded {
        DWMWCP_ROUND
    } else {
        DWMWCP_DONOTROUND
    };
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &pref as *const DWM_WINDOW_CORNER_PREFERENCE as *const c_void,
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };
    let border_none = DWMWA_COLOR_NONE;
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_none as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
}

pub fn apply_rounded_window_corners(hwnd: HWND) {
    let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
    apply_window_dwm_frame(hwnd, !zoomed);
}

#[allow(dead_code)]
pub fn apply_control_dark_mode(hwnd: HWND, dark: bool) {
    let theme_name = if dark {
        w!("DarkMode_Explorer")
    } else {
        w!("Explorer")
    };
    let _ = unsafe { SetWindowTheme(hwnd, theme_name, None) };
    let _ = unsafe { InvalidateRect(Some(hwnd), None, true) };
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_resource_transitions_toggle_repeatedly_without_panic() {
        let initial = ThemeResources::new(resolve_effective_theme(Theme::System));
        assert!(!initial.bg_brush.0.is_null());
        for next in [
            EffectiveTheme::Dark,
            EffectiveTheme::Light,
            EffectiveTheme::Dark,
            EffectiveTheme::Light,
            EffectiveTheme::Dark,
        ] {
            let current = ThemeResources::new(next);
            assert_eq!(current.effective, next);
            assert!(!current.bg_brush.0.is_null());
            assert!(!current.edit_brush.0.is_null());
        }
    }
}
