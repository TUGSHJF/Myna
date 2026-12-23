use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Once;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, InvalidateRect, ScreenToClient,
    SelectObject, HBRUSH, HDC, HFONT, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_SETSEL, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent,
    TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, LoadCursorW, MoveWindow, RegisterClassExW, SendMessageW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage, GWLP_USERDATA, HMENU,
    HTCAPTION, HTCLIENT, IDCANCEL, IDC_ARROW, IDOK, MSG, SW_SHOW, WM_CHAR, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_SETFOCUS, WM_SETFONT,
    WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_DISABLED, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};

use crate::config::{Config, Theme};
use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::popup_menu::{monitor_work_area, PopupMenu, PopupOption};
use crate::ui::theme::{
    apply_rounded_window_corners, apply_title_bar_dark_mode, EffectiveTheme, ThemeResources,
};
use crate::ui::theme_palette::{argb_to_colorref, palette_for, scale_alpha};
use crate::ui::{create_ui_font, window_dpi};
use crate::util::{get_window_text, set_window_text, to_wide};

const ID_EDIT_HOMEPAGE: u16 = 4001;
const ID_EDIT_CUSTOM_SEARCH: u16 = 4003;
const EDIT_SUBCLASS_ID: usize = 2;
const ES_AUTOHSCROLL_STYLE: u32 = 0x0080;

const SEARCH_LABELS: [&str; 4] = ["DuckDuckGo", "Google", "Bing", "Custom"];
const THEME_LABELS: [&str; 3] = ["System", "Light", "Dark"];

static REGISTER_CLASS: Once = Once::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitTarget {
    Close,
    HomepagePill,
    SearchPicker,
    CustomPill,
    ThemePicker,
    CheckUpdates,
    CancelBtn,
    SaveBtn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusTarget {
    Homepage,
    SearchPicker,
    CustomUrl,
    ThemePicker,
    CheckUpdates,
    CancelBtn,
    SaveBtn,
}

#[derive(Clone, Copy, Debug)]
struct DialogLayout {
    width: i32,
    height: i32,
    header_h: i32,
    close_rect: [f32; 4],
    homepage_label_rect: [f32; 4],
    homepage_pill: [f32; 4],
    homepage_edit_rect: RECT,
    search_label_rect: [f32; 4],
    search_pill: [f32; 4],
    custom_label_rect: [f32; 4],
    custom_pill: [f32; 4],
    custom_edit_rect: RECT,
    error_rect: [f32; 4],
    theme_label_rect: [f32; 4],
    theme_pill: [f32; 4],
    check_updates_row: [f32; 4],
    check_updates_box: [f32; 4],
    cancel_rect: [f32; 4],
    save_rect: [f32; 4],
}

struct DialogState {
    dlg: HWND,
    homepage_edit: HWND,
    custom_search_edit: HWND,
    font: HFONT,
    effective: EffectiveTheme,
    dpi: u32,
    theme: ThemeResources,
    disabled_brush: HBRUSH,
    base_config: Config,
    search_idx: usize,
    theme_idx: usize,
    check_updates: bool,
    layout: DialogLayout,
    hovered: Option<HitTarget>,
    pressed: Option<HitTarget>,
    focused: FocusTarget,
    tracking_mouse: bool,
    validation_error: Option<&'static str>,
    result: Option<Config>,
    done: bool,
}

impl Drop for DialogState {
    fn drop(&mut self) {
        if !self.font.0.is_null() {
            let _ = unsafe { DeleteObject(self.font.into()) };
        }
        if !self.disabled_brush.0.is_null() {
            let _ = unsafe { DeleteObject(self.disabled_brush.into()) };
        }
    }
}

impl DialogState {
    fn paint(&self, hdc: HDC) {
        let w = self.layout.width.max(1);
        let h = self.layout.height.max(1);
        let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
        if mem_dc.0.is_null() {
            return;
        }
        let bmp = unsafe { CreateCompatibleBitmap(hdc, w, h) };
        if bmp.0.is_null() {
            let _ = unsafe { DeleteDC(mem_dc) };
            return;
        }
        let old_obj = unsafe { SelectObject(mem_dc, bmp.into()) };
        self.paint_contents(mem_dc);
        let _ = unsafe { BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY) };
        unsafe { SelectObject(mem_dc, old_obj) };
        let _ = unsafe { DeleteObject(bmp.into()) };
        let _ = unsafe { DeleteDC(mem_dc) };
    }

    fn paint_contents(&self, hdc: HDC) {
        let Some(canvas) = GraphicsCanvas::from_hdc(hdc) else {
            return;
        };
        let palette = palette_for(self.effective);
        let dpi_scale = (self.dpi as f32 / 96.0).max(1.0);
        let w = self.layout.width as f32;
        let h = self.layout.height as f32;
        let outer_radius = 12.0 * dpi_scale;
        let pill_radius = 17.0 * dpi_scale;
        let btn_radius = 18.0 * dpi_scale;

        let text_color = palette.address_text;
        let label_font_px = 12.0 * dpi_scale;
        let body_font_px = 13.5 * dpi_scale;
        let title_font_px = 16.0 * dpi_scale;
        let margin = 16.0 * dpi_scale;

        // Background candy gradient + 1px border + top highlight.
        canvas.fill_rect_gradient([0.0, 0.0, w, h], &palette.toolbar_gradient);
        canvas.rounded_rect_stroke(
            [0.5, 0.5, w - 1.0, h - 1.0],
            outer_radius,
            palette.pill_border,
            1.0 * dpi_scale,
        );
        canvas.draw_line(
            outer_radius,
            1.0,
            w - outer_radius,
            1.0,
            palette.island_highlight,
            1.0,
        );

        // Header: "Settings" bold 12pt + 28x28 circular Close × button.
        canvas.draw_text_styled(
            "Settings",
            [
                margin,
                0.0,
                w - margin * 2.0 - 36.0 * dpi_scale,
                self.layout.header_h as f32,
            ],
            title_font_px,
            text_color,
            true,
            false,
        );

        let [cx, cy, cw, ch] = self.layout.close_rect;
        let close_hovered = self.hovered == Some(HitTarget::Close);
        let close_pressed = self.pressed == Some(HitTarget::Close) && close_hovered;
        if close_pressed {
            canvas.rounded_rect_fill(
                self.layout.close_rect,
                cw * 0.5,
                &[scale_alpha(palette.win_close_hover, 0.85)],
            );
        } else if close_hovered {
            canvas.rounded_rect_fill(self.layout.close_rect, cw * 0.5, &[palette.win_close_hover]);
        }
        let close_glyph_size = 12.0 * dpi_scale;
        let close_fg = if close_hovered {
            palette.icon_on_accent
        } else if self.effective.is_dark() {
            palette.icon_neutral
        } else {
            palette.address_text
        };
        canvas.draw_glyph(
            Glyph::Close,
            cx + (cw - close_glyph_size) * 0.5,
            cy + (ch - close_glyph_size) * 0.5,
            close_glyph_size,
            close_fg,
        );

        // Field 1: Homepage EDIT pill
        canvas.draw_text(
            "Homepage",
            self.layout.homepage_label_rect,
            label_font_px,
            palette.text_muted,
        );
        let home_focused =
            unsafe { GetFocus() } == self.homepage_edit || self.focused == FocusTarget::Homepage;
        draw_field_pill(
            &canvas,
            self.layout.homepage_pill,
            pill_radius,
            palette.address_bg,
            palette.pill_border,
            palette.address_focus_border,
            home_focused,
            dpi_scale,
        );

        // Field 2: Search engine custom picker pill
        canvas.draw_text(
            "Search engine",
            self.layout.search_label_rect,
            label_font_px,
            palette.text_muted,
        );
        let search_focused = self.focused == FocusTarget::SearchPicker
            || self.hovered == Some(HitTarget::SearchPicker);
        draw_picker_pill(
            &canvas,
            self.layout.search_pill,
            pill_radius,
            SEARCH_LABELS[self.search_idx],
            body_font_px,
            text_color,
            palette.address_bg,
            palette.pill_border,
            palette.address_focus_border,
            palette.icon_neutral,
            search_focused,
            dpi_scale,
        );

        // Field 3: Custom search URL EDIT pill
        canvas.draw_text(
            "Custom search URL (use {query}):",
            self.layout.custom_label_rect,
            label_font_px,
            palette.text_muted,
        );
        let custom_enabled = self.search_idx == 3;
        let custom_focused = custom_enabled
            && (unsafe { GetFocus() } == self.custom_search_edit
                || self.focused == FocusTarget::CustomUrl);
        let custom_bg = if custom_enabled {
            palette.address_bg
        } else {
            scale_alpha(palette.address_bg, 0.55)
        };
        draw_field_pill(
            &canvas,
            self.layout.custom_pill,
            pill_radius,
            custom_bg,
            palette.pill_border,
            palette.address_focus_border,
            custom_focused,
            dpi_scale,
        );

        if let Some(err) = self.validation_error {
            canvas.draw_text(err, self.layout.error_rect, 11.5 * dpi_scale, 0xFFFF_4DA6);
        }

        // Field 4: Theme custom picker pill
        canvas.draw_text(
            "Theme",
            self.layout.theme_label_rect,
            label_font_px,
            palette.text_muted,
        );
        let theme_focused = self.focused == FocusTarget::ThemePicker
            || self.hovered == Some(HitTarget::ThemePicker);
        draw_picker_pill(
            &canvas,
            self.layout.theme_pill,
            pill_radius,
            THEME_LABELS[self.theme_idx],
            body_font_px,
            text_color,
            palette.address_bg,
            palette.pill_border,
            palette.address_focus_border,
            palette.icon_neutral,
            theme_focused,
            dpi_scale,
        );

        // Field 5: Check for updates on startup checkbox
        let chk_focused = self.focused == FocusTarget::CheckUpdates
            || self.hovered == Some(HitTarget::CheckUpdates);
        let [cbx, cby, cbw, cbh] = self.layout.check_updates_box;
        let chk_radius = 6.0 * dpi_scale;
        if self.check_updates {
            canvas.rounded_rect_fill(
                self.layout.check_updates_box,
                chk_radius,
                &palette.accent_gradient,
            );
            let ck = 12.0 * dpi_scale;
            canvas.draw_glyph(
                Glyph::Check,
                cbx + (cbw - ck) * 0.5,
                cby + (cbh - ck) * 0.5,
                ck,
                palette.icon_on_accent,
            );
        } else {
            canvas.rounded_rect_fill(
                self.layout.check_updates_box,
                chk_radius,
                &[palette.address_bg],
            );
            canvas.rounded_rect_stroke(
                self.layout.check_updates_box,
                chk_radius,
                if chk_focused {
                    palette.address_focus_border
                } else {
                    palette.pill_border
                },
                1.25 * dpi_scale,
            );
        }
        let [rx, ry, rw, rh] = self.layout.check_updates_row;
        let lbl_x = cbx + cbw + 10.0 * dpi_scale;
        canvas.draw_text_styled(
            "Check for updates on startup",
            [lbl_x, ry, (rx + rw - lbl_x).max(40.0), rh],
            13.0 * dpi_scale,
            if chk_focused {
                text_color
            } else {
                palette.text_muted
            },
            false,
            false,
        );

        // Footer Cancel button
        let cancel_hovered = self.hovered == Some(HitTarget::CancelBtn);
        let cancel_pressed = self.pressed == Some(HitTarget::CancelBtn) && cancel_hovered;
        let cancel_focused = self.focused == FocusTarget::CancelBtn;
        if cancel_pressed {
            canvas.rounded_rect_fill(self.layout.cancel_rect, btn_radius, &[palette.btn_pressed]);
        } else if cancel_hovered {
            canvas.rounded_rect_fill(self.layout.cancel_rect, btn_radius, &[palette.tab_hover]);
        }
        canvas.rounded_rect_stroke(
            self.layout.cancel_rect,
            btn_radius,
            if cancel_focused {
                palette.address_focus_border
            } else {
                palette.pill_border
            },
            if cancel_focused { 1.5 } else { 1.0 } * dpi_scale,
        );
        canvas.draw_text_styled(
            "Cancel",
            self.layout.cancel_rect,
            body_font_px,
            if cancel_hovered || cancel_focused {
                text_color
            } else {
                palette.text_muted
            },
            false,
            true,
        );

        // Footer Save button (accent gradient + white bold text + hover glow)
        let [sx, sy, sw, sh] = self.layout.save_rect;
        let save_hovered = self.hovered == Some(HitTarget::SaveBtn);
        let save_pressed = self.pressed == Some(HitTarget::SaveBtn) && save_hovered;
        let save_focused = self.focused == FocusTarget::SaveBtn;
        canvas.rounded_rect_fill(self.layout.save_rect, btn_radius, &palette.accent_gradient);
        if save_pressed {
            canvas.rounded_rect_fill(self.layout.save_rect, btn_radius, &[palette.btn_pressed]);
        } else if save_hovered || save_focused {
            canvas.rounded_rect_fill(self.layout.save_rect, btn_radius, &[0x30FF_FFFF]);
            canvas.rounded_rect_stroke(
                [sx + 1.0, sy + 1.0, sw - 2.0, sh - 2.0],
                btn_radius - 1.0,
                0xCCFF_FFFF,
                1.25 * dpi_scale,
            );
        }
        canvas.draw_text_styled(
            "Save",
            self.layout.save_rect,
            body_font_px,
            palette.icon_on_accent,
            true,
            true,
        );
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<HitTarget> {
        let candidates = [
            (HitTarget::Close, self.layout.close_rect),
            (HitTarget::HomepagePill, self.layout.homepage_pill),
            (HitTarget::SearchPicker, self.layout.search_pill),
            (HitTarget::CustomPill, self.layout.custom_pill),
            (HitTarget::ThemePicker, self.layout.theme_pill),
            (HitTarget::CheckUpdates, self.layout.check_updates_row),
            (HitTarget::CancelBtn, self.layout.cancel_rect),
            (HitTarget::SaveBtn, self.layout.save_rect),
        ];
        for (target, rect) in candidates {
            if target == HitTarget::CustomPill && self.search_idx != 3 {
                continue;
            }
            if point_in_rect(x, y, rect) {
                return Some(target);
            }
        }
        None
    }

    fn pill_screen_rect(&self, rect: [f32; 4]) -> RECT {
        let mut tl = POINT {
            x: rect[0].round() as i32,
            y: rect[1].round() as i32,
        };
        let mut br = POINT {
            x: (rect[0] + rect[2]).round() as i32,
            y: (rect[1] + rect[3]).round() as i32,
        };
        let _ = unsafe { ClientToScreen(self.dlg, &mut tl) };
        let _ = unsafe { ClientToScreen(self.dlg, &mut br) };
        RECT {
            left: tl.x,
            top: tl.y,
            right: br.x,
            bottom: br.y,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_field_pill(
    canvas: &GraphicsCanvas,
    rect: [f32; 4],
    radius: f32,
    bg: u32,
    border: u32,
    focus_border: u32,
    focused: bool,
    dpi_scale: f32,
) {
    let [x, y, w, h] = rect;
    if focused {
        canvas.rounded_rect_stroke(
            [x - 1.5, y - 1.5, w + 3.0, h + 3.0],
            radius + 1.5,
            scale_alpha(focus_border, 0.30),
            3.0 * dpi_scale,
        );
    }
    canvas.rounded_rect_fill(rect, radius, &[bg]);
    canvas.rounded_rect_stroke(
        rect,
        radius,
        if focused { focus_border } else { border },
        if focused { 1.5 } else { 1.0 } * dpi_scale,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_picker_pill(
    canvas: &GraphicsCanvas,
    rect: [f32; 4],
    radius: f32,
    label: &str,
    font_px: f32,
    text_color: u32,
    bg: u32,
    border: u32,
    focus_border: u32,
    chevron_color: u32,
    focused: bool,
    dpi_scale: f32,
) {
    draw_field_pill(
        canvas,
        rect,
        radius,
        bg,
        border,
        focus_border,
        focused,
        dpi_scale,
    );
    let [x, y, w, h] = rect;
    let pad_x = 14.0 * dpi_scale;
    let chev_size = 12.0 * dpi_scale;
    let text_w = (w - pad_x * 2.0 - chev_size - 6.0 * dpi_scale).max(20.0);
    canvas.draw_text(label, [x + pad_x, y, text_w, h], font_px, text_color);
    canvas.draw_glyph(
        Glyph::ChevronDown,
        x + w - pad_x - chev_size,
        y + (h - chev_size) * 0.5,
        chev_size,
        if focused { focus_border } else { chevron_color },
    );
}

/// Shows the custom-drawn Candy modal Settings dialog and returns the updated config on Save.
pub fn show_settings_dialog(
    owner: HWND,
    current: &Config,
    effective: EffectiveTheme,
) -> Option<Config> {
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        return None;
    };

    let class_name = w!("MynaSettingsDialog");
    REGISTER_CLASS.call_once(|| {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(dialog_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc) };
    });

    let dpi = window_dpi(owner);
    let layout = compute_dialog_layout(dpi);

    let mut owner_rect = RECT::default();
    let _ = unsafe { GetWindowRect(owner, &mut owner_rect) };
    let work = monitor_work_area(owner);
    let (x, y) = center_on_owner(owner_rect, layout.width, layout.height, work, dpi);

    let title = to_wide("Settings");
    let dlg = match unsafe {
        CreateWindowExW(
            Default::default(),
            class_name,
            PCWSTR(title.as_ptr()),
            WS_POPUP | WS_CLIPCHILDREN,
            x,
            y,
            layout.width,
            layout.height,
            Some(owner),
            None,
            Some(hinstance.into()),
            None,
        )
    } {
        Ok(hwnd) => hwnd,
        Err(_err) => {
            #[cfg(debug_assertions)]
            {
                use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK};
                let err_title = to_wide("Myna - Settings Dialog Error");
                let err_body = to_wide(&format!("Failed to create Settings dialog: {_err:#}"));
                unsafe {
                    MessageBoxW(
                        Some(owner),
                        PCWSTR(err_body.as_ptr()),
                        PCWSTR(err_title.as_ptr()),
                        MB_OK | MB_ICONWARNING,
                    );
                }
            }
            return None;
        }
    };

    let dark = effective.is_dark();
    apply_title_bar_dark_mode(dlg, dark);
    apply_rounded_window_corners(dlg);

    let font = create_ui_font(dpi);
    let search_idx = search_combo_index(&current.search_engine);
    let theme_idx = match current.theme {
        Theme::System => 0,
        Theme::Light => 1,
        Theme::Dark => 2,
    };

    let homepage_edit = create_edit(
        dlg,
        ID_EDIT_HOMEPAGE,
        layout.homepage_edit_rect,
        false,
        font,
    );
    set_window_text(homepage_edit, &current.homepage);

    let custom_search_edit = create_edit(
        dlg,
        ID_EDIT_CUSTOM_SEARCH,
        layout.custom_edit_rect,
        search_idx != 3,
        font,
    );
    if search_idx == 3 {
        set_window_text(custom_search_edit, &current.search_engine);
    }

    let palette = palette_for(effective);
    let disabled_brush = unsafe { CreateSolidBrush(argb_to_colorref(palette.address_bg)) };

    let state = Rc::new(RefCell::new(DialogState {
        dlg,
        homepage_edit,
        custom_search_edit,
        font,
        effective,
        dpi,
        theme: ThemeResources::new(effective),
        disabled_brush,
        base_config: current.clone(),
        search_idx,
        theme_idx,
        check_updates: current.check_updates,
        layout,
        hovered: None,
        pressed: None,
        focused: FocusTarget::Homepage,
        tracking_mouse: false,
        validation_error: None,
        result: None,
        done: false,
    }));

    let state_ptr = Box::into_raw(Box::new(Rc::clone(&state)));
    unsafe { SetWindowLongPtrW(dlg, GWLP_USERDATA, state_ptr as isize) };

    for (ctrl, target) in [
        (homepage_edit, FocusTarget::Homepage as usize),
        (custom_search_edit, FocusTarget::CustomUrl as usize),
    ] {
        let _ = unsafe {
            SetWindowSubclass(
                ctrl,
                Some(dialog_edit_subclass_proc),
                EDIT_SUBCLASS_ID,
                target,
            )
        };
    }

    let _ = unsafe { EnableWindow(owner, false) };
    let _ = unsafe { ShowWindow(dlg, SW_SHOW) };
    let _ = unsafe { SetForegroundWindow(dlg) };
    focus_target(&state, FocusTarget::Homepage);

    let mut msg = MSG::default();
    while !state.borrow().done {
        let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if res.0 <= 0 {
            break;
        }
        if msg.message == WM_KEYDOWN && handle_dialog_key(&state, msg.wParam.0 as u16) {
            continue;
        }
        let _ = unsafe { TranslateMessage(&msg) };
        unsafe { DispatchMessageW(&msg) };
    }

    let _ = unsafe { EnableWindow(owner, true) };
    let _ = unsafe { SetForegroundWindow(owner) };
    let _ = unsafe { DestroyWindow(dlg) };

    let result = state.borrow_mut().result.take();
    result
}

fn handle_dialog_key(state: &Rc<RefCell<DialogState>>, vk: u16) -> bool {
    if vk == VK_ESCAPE.0 {
        state.borrow_mut().done = true;
        return true;
    }
    if vk == VK_TAB.0 {
        let backward = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
        let next = {
            let s = state.borrow();
            next_focus_target(s.focused, s.search_idx == 3, backward)
        };
        focus_target(state, next);
        return true;
    }
    if vk == VK_RETURN.0 {
        let focused = state.borrow().focused;
        match focused {
            FocusTarget::CancelBtn => state.borrow_mut().done = true,
            FocusTarget::SearchPicker => open_search_picker(state),
            FocusTarget::ThemePicker => open_theme_picker(state),
            _ => handle_save(state),
        }
        return true;
    }
    if vk == VK_SPACE.0 || vk == VK_DOWN.0 {
        let focused = state.borrow().focused;
        match focused {
            FocusTarget::SearchPicker => {
                open_search_picker(state);
                return true;
            }
            FocusTarget::ThemePicker if vk == VK_DOWN.0 => {
                open_theme_picker(state);
                return true;
            }
            FocusTarget::CheckUpdates if vk == VK_SPACE.0 => {
                let dlg = {
                    let mut s = state.borrow_mut();
                    s.check_updates = !s.check_updates;
                    s.dlg
                };
                let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
                return true;
            }
            FocusTarget::CancelBtn if vk == VK_SPACE.0 => {
                state.borrow_mut().done = true;
                return true;
            }
            FocusTarget::SaveBtn if vk == VK_SPACE.0 => {
                handle_save(state);
                return true;
            }
            _ => {}
        }
    }
    false
}

fn focus_target(state: &Rc<RefCell<DialogState>>, target: FocusTarget) {
    let (dlg, home_edit, custom_edit) = {
        let mut s = state.borrow_mut();
        s.focused = target;
        (s.dlg, s.homepage_edit, s.custom_search_edit)
    };
    match target {
        FocusTarget::Homepage => {
            let _ = unsafe { SetFocus(Some(home_edit)) };
            unsafe { SendMessageW(home_edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1))) };
        }
        FocusTarget::CustomUrl => {
            let _ = unsafe { SetFocus(Some(custom_edit)) };
            unsafe { SendMessageW(custom_edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1))) };
        }
        _ => {
            let _ = unsafe { SetFocus(Some(dlg)) };
        }
    }
    let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
}

fn open_search_picker(state: &Rc<RefCell<DialogState>>) {
    let (dlg, anchor, card_w, effective, dpi, cur_idx, custom_edit) = {
        let s = state.borrow();
        (
            s.dlg,
            s.pill_screen_rect(s.layout.search_pill),
            s.layout.search_pill[2].round() as i32,
            s.effective,
            s.dpi,
            s.search_idx,
            s.custom_search_edit,
        )
    };

    let options: Vec<PopupOption<'_>> = SEARCH_LABELS
        .iter()
        .enumerate()
        .map(|(i, label)| PopupOption {
            id: i as u32,
            label,
            selected: i == cur_idx,
        })
        .collect();

    if let Some(chosen) = PopupMenu::show_picker(dlg, anchor, card_w, effective, dpi, &options) {
        let idx = (chosen as usize).min(SEARCH_LABELS.len() - 1);
        let is_custom = idx == 3;
        {
            let mut s = state.borrow_mut();
            s.search_idx = idx;
            s.validation_error = None;
            s.focused = FocusTarget::SearchPicker;
        }
        let _ = unsafe { EnableWindow(custom_edit, is_custom) };
        let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
        let _ = unsafe { InvalidateRect(Some(custom_edit), None, true) };
        if is_custom {
            focus_target(state, FocusTarget::CustomUrl);
        }
    }
}

fn open_theme_picker(state: &Rc<RefCell<DialogState>>) {
    let (dlg, anchor, card_w, effective, dpi, cur_idx) = {
        let s = state.borrow();
        (
            s.dlg,
            s.pill_screen_rect(s.layout.theme_pill),
            s.layout.theme_pill[2].round() as i32,
            s.effective,
            s.dpi,
            s.theme_idx,
        )
    };

    let options: Vec<PopupOption<'_>> = THEME_LABELS
        .iter()
        .enumerate()
        .map(|(i, label)| PopupOption {
            id: i as u32,
            label,
            selected: i == cur_idx,
        })
        .collect();

    if let Some(chosen) = PopupMenu::show_picker(dlg, anchor, card_w, effective, dpi, &options) {
        {
            let mut s = state.borrow_mut();
            s.theme_idx = (chosen as usize).min(THEME_LABELS.len() - 1);
            s.focused = FocusTarget::ThemePicker;
        }
        let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
    }
}

fn handle_save(state: &Rc<RefCell<DialogState>>) {
    let (dlg, home_edit, custom_edit, search_idx, theme_idx, check_updates, mut cfg) = {
        let s = state.borrow();
        (
            s.dlg,
            s.homepage_edit,
            s.custom_search_edit,
            s.search_idx,
            s.theme_idx,
            s.check_updates,
            s.base_config.clone(),
        )
    };

    let homepage = get_window_text(home_edit).trim().to_string();
    if homepage.is_empty() {
        state.borrow_mut().validation_error = Some("Please enter a homepage URL");
        focus_target(state, FocusTarget::Homepage);
        return;
    }

    let search_engine = match search_idx {
        0 => "duckduckgo".to_string(),
        1 => "google".to_string(),
        2 => "bing".to_string(),
        _ => {
            let custom = get_window_text(custom_edit).trim().to_string();
            if custom.is_empty() {
                state.borrow_mut().validation_error = Some("Please enter a URL containing {query}");
                focus_target(state, FocusTarget::CustomUrl);
                return;
            }
            custom
        }
    };

    let theme = match theme_idx {
        1 => Theme::Light,
        2 => Theme::Dark,
        _ => Theme::System,
    };

    cfg.homepage = homepage;
    cfg.search_engine = search_engine;
    cfg.theme = theme;
    cfg.check_updates = check_updates;

    {
        let mut s = state.borrow_mut();
        s.validation_error = None;
        s.result = Some(cfg);
        s.done = true;
    }
    let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
}

fn compute_dialog_layout(dpi: u32) -> DialogLayout {
    let width = scale(460, dpi);
    let height = scale(436, dpi);
    let margin = scale(16, dpi) as f32;
    let content_w = width as f32 - margin * 2.0;

    let header_h = scale(44, dpi);
    let close_size = scale(28, dpi) as f32;
    let close_rect = [
        width as f32 - scale(12, dpi) as f32 - close_size,
        (header_h as f32 - close_size) * 0.5,
        close_size,
        close_size,
    ];

    let label_h = scale(18, dpi) as f32;
    let label_gap = scale(4, dpi) as f32;
    let pill_h = scale(34, dpi) as f32;
    let row_gap = scale(12, dpi) as f32;

    let mut y = header_h as f32 + scale(8, dpi) as f32;
    let homepage_label_rect = [margin, y, content_w, label_h];
    y += label_h + label_gap;
    let homepage_pill = [margin, y, content_w, pill_h];
    let homepage_edit_rect = pill_edit_rect(homepage_pill, dpi);
    y += pill_h + row_gap;

    let search_label_rect = [margin, y, content_w, label_h];
    y += label_h + label_gap;
    let search_pill = [margin, y, content_w, pill_h];
    y += pill_h + row_gap;

    let custom_label_rect = [margin, y, content_w, label_h];
    y += label_h + label_gap;
    let custom_pill = [margin, y, content_w, pill_h];
    let custom_edit_rect = pill_edit_rect(custom_pill, dpi);
    y += pill_h + scale(2, dpi) as f32;
    let err_h = scale(16, dpi) as f32;
    let error_rect = [margin + scale(4, dpi) as f32, y, content_w, err_h];
    y += err_h + scale(8, dpi) as f32;

    let theme_label_rect = [margin, y, content_w, label_h];
    y += label_h + label_gap;
    let theme_pill = [margin, y, content_w, pill_h];
    y += pill_h + scale(14, dpi) as f32;

    let chk_row_h = scale(24, dpi) as f32;
    let chk_size = scale(20, dpi) as f32;
    let check_updates_row = [margin, y, content_w, chk_row_h];
    let check_updates_box = [margin, y + (chk_row_h - chk_size) * 0.5, chk_size, chk_size];

    let footer_h = scale(56, dpi) as f32;
    let btn_w = scale(96, dpi) as f32;
    let btn_h = scale(36, dpi) as f32;
    let btn_gap = scale(10, dpi) as f32;
    let btn_y = height as f32 - footer_h + (footer_h - btn_h) * 0.5 - scale(2, dpi) as f32;
    let save_x = width as f32 - margin - btn_w;
    let cancel_x = save_x - btn_gap - btn_w;

    DialogLayout {
        width,
        height,
        header_h,
        close_rect,
        homepage_label_rect,
        homepage_pill,
        homepage_edit_rect,
        search_label_rect,
        search_pill,
        custom_label_rect,
        custom_pill,
        custom_edit_rect,
        error_rect,
        theme_label_rect,
        theme_pill,
        check_updates_row,
        check_updates_box,
        cancel_rect: [cancel_x, btn_y, btn_w, btn_h],
        save_rect: [save_x, btn_y, btn_w, btn_h],
    }
}

fn pill_edit_rect(pill: [f32; 4], dpi: u32) -> RECT {
    let pad_x = scale(14, dpi);
    let edit_h = scale(19, dpi);
    let x = pill[0].round() as i32 + pad_x;
    let w = (pill[2].round() as i32 - pad_x * 2).max(scale(40, dpi));
    let y = pill[1].round() as i32 + (pill[3].round() as i32 - edit_h) / 2 + scale(1, dpi);
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + edit_h,
    }
}

fn center_on_owner(owner: RECT, w: i32, h: i32, work: RECT, dpi: u32) -> (i32, i32) {
    let margin = scale(8, dpi);
    let min_x = work.left + margin;
    let max_x = (work.right - w - margin).max(min_x);
    let min_y = work.top + margin;
    let max_y = (work.bottom - h - margin).max(min_y);

    let cx = owner.left + ((owner.right - owner.left) - w) / 2;
    let cy = owner.top + ((owner.bottom - owner.top) - h) / 2;
    (cx.clamp(min_x, max_x), cy.clamp(min_y, max_y))
}

fn next_focus_target(current: FocusTarget, custom_enabled: bool, backward: bool) -> FocusTarget {
    let mut order = Vec::with_capacity(6);
    order.push(FocusTarget::Homepage);
    order.push(FocusTarget::SearchPicker);
    if custom_enabled {
        order.push(FocusTarget::CustomUrl);
    }
    order.push(FocusTarget::ThemePicker);
    order.push(FocusTarget::CheckUpdates);
    order.push(FocusTarget::CancelBtn);
    order.push(FocusTarget::SaveBtn);

    let idx = order.iter().position(|&t| t == current).unwrap_or(0);
    let len = order.len() as isize;
    let step = if backward { -1 } else { 1 };
    let next_idx = ((idx as isize + step).rem_euclid(len)) as usize;
    order[next_idx]
}

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<DialogState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<DialogState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn dialog_wnd_proc(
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
            if let Some(state) = get_state(hwnd) {
                state.borrow().paint(hdc);
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            return LRESULT(0);
        }
        WM_NCHITTEST => {
            if let Some(state) = get_state(hwnd) {
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                if unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool() {
                    let s = state.borrow();
                    if pt.y >= 0
                        && pt.y < s.layout.header_h
                        && !point_in_rect(pt.x as f32, pt.y as f32, s.layout.close_rect)
                    {
                        return LRESULT(HTCAPTION as isize);
                    }
                }
                return LRESULT(HTCLIENT as isize);
            }
        }
        WM_CTLCOLOREDIT => {
            if let Some(state) = get_state(hwnd) {
                let s = state.borrow();
                let palette = palette_for(s.effective);
                let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
                unsafe {
                    windows::Win32::Graphics::Gdi::SetTextColor(
                        hdc,
                        argb_to_colorref(palette.address_text),
                    );
                    windows::Win32::Graphics::Gdi::SetBkColor(
                        hdc,
                        argb_to_colorref(palette.address_bg),
                    );
                }
                return LRESULT(s.theme.edit_brush.0 as isize);
            }
        }
        WM_CTLCOLORSTATIC => {
            if let Some(state) = get_state(hwnd) {
                let s = state.borrow();
                let palette = palette_for(s.effective);
                let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
                unsafe {
                    windows::Win32::Graphics::Gdi::SetTextColor(
                        hdc,
                        argb_to_colorref(palette.text_muted),
                    );
                    windows::Win32::Graphics::Gdi::SetBkColor(
                        hdc,
                        argb_to_colorref(palette.address_bg),
                    );
                }
                return LRESULT(s.disabled_brush.0 as isize);
            }
        }
        WM_MOUSEMOVE => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let (changed, need_track) = {
                    let mut s = state.borrow_mut();
                    let hit = s.hit_test(x, y);
                    let changed = hit != s.hovered;
                    s.hovered = hit;
                    let need_track = !s.tracking_mouse;
                    s.tracking_mouse = true;
                    (changed, need_track)
                };
                if need_track {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = unsafe { TrackMouseEvent(&mut tme) };
                }
                if changed {
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            if let Some(state) = get_state(hwnd) {
                {
                    let mut s = state.borrow_mut();
                    s.tracking_mouse = false;
                    s.hovered = None;
                }
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let hit = state.borrow().hit_test(x, y);
                match hit {
                    Some(HitTarget::HomepagePill) => {
                        focus_target(&state, FocusTarget::Homepage);
                    }
                    Some(HitTarget::CustomPill) => {
                        focus_target(&state, FocusTarget::CustomUrl);
                    }
                    Some(target) => {
                        state.borrow_mut().pressed = Some(target);
                        unsafe { SetCapture(hwnd) };
                        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                    }
                    None => {}
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let fire = {
                    let mut s = state.borrow_mut();
                    let pressed = s.pressed.take();
                    let hit = s.hit_test(x, y);
                    match (pressed, hit) {
                        (Some(a), Some(b)) if a == b => Some(a),
                        _ => None,
                    }
                };
                let _ = unsafe { ReleaseCapture() };
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };

                if let Some(target) = fire {
                    match target {
                        HitTarget::Close | HitTarget::CancelBtn => {
                            state.borrow_mut().done = true;
                        }
                        HitTarget::SaveBtn => handle_save(&state),
                        HitTarget::SearchPicker => open_search_picker(&state),
                        HitTarget::ThemePicker => open_theme_picker(&state),
                        HitTarget::CheckUpdates => {
                            {
                                let mut s = state.borrow_mut();
                                s.check_updates = !s.check_updates;
                                s.focused = FocusTarget::CheckUpdates;
                            }
                            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                        }
                        HitTarget::HomepagePill | HitTarget::CustomPill => {}
                    }
                }
            }
            return LRESULT(0);
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u16;
            if let Some(state) = get_state(hwnd) {
                if id == IDOK.0 as u16 {
                    handle_save(&state);
                    return LRESULT(0);
                }
                if id == IDCANCEL.0 as u16 {
                    state.borrow_mut().done = true;
                    return LRESULT(0);
                }
            }
        }
        WM_CLOSE => {
            if let Some(state) = get_state(hwnd) {
                state.borrow_mut().done = true;
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<DialogState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn dialog_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    dw_ref_data: usize,
) -> LRESULT {
    match msg {
        WM_CHAR => {
            if wparam.0 == '\r' as usize || wparam.0 == '\n' as usize || wparam.0 == '\t' as usize {
                return LRESULT(0);
            }
        }
        WM_SETFOCUS => {
            if let Ok(dlg) = unsafe { windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) } {
                if let Some(state) = get_state(dlg) {
                    let target = if dw_ref_data == FocusTarget::CustomUrl as usize {
                        FocusTarget::CustomUrl
                    } else {
                        FocusTarget::Homepage
                    };
                    state.borrow_mut().focused = target;
                }
                let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
            }
        }
        WM_KILLFOCUS => {
            if let Ok(dlg) = unsafe { windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd) } {
                let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
            }
        }
        WM_NCDESTROY => {
            let _ = unsafe {
                RemoveWindowSubclass(hwnd, Some(dialog_edit_subclass_proc), uid_subclass)
            };
        }
        _ => {}
    }

    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn search_combo_index(search_engine: &str) -> usize {
    match search_engine.trim().to_ascii_lowercase().as_str() {
        "" | "duckduckgo" | "ddg" => 0,
        "google" => 1,
        "bing" => 2,
        _ => 3,
    }
}

fn point_in_rect(x: f32, y: f32, rect: [f32; 4]) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

fn scale(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32) / 96
}

fn create_edit(parent: HWND, id: u16, rect: RECT, disabled: bool, font: HFONT) -> HWND {
    let cls = to_wide("EDIT");
    let empty = to_wide("");
    let mut style = (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | ES_AUTOHSCROLL_STYLE;
    if disabled {
        style |= WS_DISABLED.0;
    }
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls.as_ptr()),
            PCWSTR(empty.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            Some(parent),
            Some(HMENU(usize::from(id) as *mut core::ffi::c_void)),
            None,
            None,
        )
    }
    .unwrap_or_default();
    if !font.0.is_null() {
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
    let _ = unsafe {
        MoveWindow(
            hwnd,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            true,
        )
    };
    hwnd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_dialog_inside_work_area() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        let owner = RECT {
            left: 1100,
            top: 500,
            right: 1300,
            bottom: 760,
        };
        let (x, y) = center_on_owner(owner, 460, 396, work, 96);
        assert!(x >= 8 && x + 460 <= 1272);
        assert!(y >= 8 && y + 396 <= 712);
    }

    #[test]
    fn advances_tab_order_skipping_disabled_custom_url() {
        assert_eq!(
            next_focus_target(FocusTarget::SearchPicker, false, false),
            FocusTarget::ThemePicker
        );
        assert_eq!(
            next_focus_target(FocusTarget::SearchPicker, true, false),
            FocusTarget::CustomUrl
        );
        assert_eq!(
            next_focus_target(FocusTarget::ThemePicker, false, true),
            FocusTarget::SearchPicker
        );
        assert_eq!(
            next_focus_target(FocusTarget::SaveBtn, false, false),
            FocusTarget::Homepage
        );
    }
}
