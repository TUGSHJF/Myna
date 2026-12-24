use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Once;

use anyhow::{Context, Result};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint,
    SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE, FW_NORMAL, HDC, HFONT,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_SUBCLASS, TTF_TRANSPARENT, TTM_ADDTOOLW, TTM_DELTOOLW, TTM_NEWTOOLRECTW,
    TTS_NOPREFIX, TTTOOLINFOW, WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, IsZoomed, LoadCursorW, MoveWindow, PostMessageW,
    PostQuitMessage, RegisterClassExW, SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, CS_DBLCLKS, GWLP_USERDATA, HTCLIENT, HTTRANSPARENT, IDC_ARROW, MSG,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WM_APP,
    WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_COMMAND, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY,
    WM_NCHITTEST, WM_PAINT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WNDCLASSEXW, WS_CHILD, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::theme::EffectiveTheme;
use crate::ui::theme_palette::{argb_to_colorref, lerp_argb, palette_for, scale_alpha};
use crate::ui::toolbar::ID_BTN_MEMORY;
use crate::ui::ID_MENU_NEW_PRIVATE;
use crate::util::to_wide;

pub const TAB_BAR_HEIGHT: i32 = 36;
pub const WM_APP_TAB_SWITCH: u32 = WM_APP + 10;
pub const WM_APP_TAB_CLOSE: u32 = WM_APP + 11;
pub const WM_APP_TAB_NEW: u32 = WM_APP + 12;

const MAXIMIZED_DRAG_THRESHOLD_PX: i32 = 4;

static REGISTER_TAB_BAR_CLASS: Once = Once::new();

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabBarItem {
    pub id: u64,
    pub title: String,
    pub is_active: bool,
    pub is_discarded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitTarget {
    Tab(u64),
    Close(u64),
    Plus,
    Memory,
    Shield,
    Minimize,
    Maximize,
    WindowClose,
}

#[derive(Clone, Copy, Debug)]
struct TabSlot {
    id: u64,
    is_active: bool,
    rect: [f32; 4],
    close_rect: [f32; 4],
}

#[derive(Clone, Debug)]
struct TabStripLayout {
    tabs: Vec<TabSlot>,
    plus_rect: [f32; 4],
    memory_rect: [f32; 4],
    shield_rect: [f32; 4],
    minimize_rect: [f32; 4],
    maximize_rect: [f32; 4],
    window_close_rect: [f32; 4],
}

struct TabBarState {
    parent: HWND,
    hwnd: HWND,
    tooltip: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    width: i32,
    height: i32,
    font: HFONT,
    items: Vec<TabBarItem>,
    layout: TabStripLayout,
    show_memory_indicator: bool,
    memory_limit_enabled: bool,
    memory_over_limit: bool,
    memory_label: String,
    discarded_tooltip_uids: Vec<usize>,
    hovered: Option<HitTarget>,
    pressed: Option<HitTarget>,
    tracking_mouse: bool,
}

impl TabBarState {
    fn new(parent: HWND, hwnd: HWND, tooltip: HWND, effective: EffectiveTheme, dpi: u32) -> Self {
        let font = create_tab_font(dpi);
        let height = scale(TAB_BAR_HEIGHT, dpi);
        Self {
            parent,
            hwnd,
            tooltip,
            effective,
            dpi,
            width: 0,
            height,
            font,
            items: Vec::new(),
            layout: compute_tab_layout(&[], 0, dpi, true, false, false),
            show_memory_indicator: true,
            memory_limit_enabled: false,
            memory_over_limit: false,
            memory_label: "Myna · -- MB".to_string(),
            discarded_tooltip_uids: Vec::new(),
            hovered: None,
            pressed: None,
            tracking_mouse: false,
        }
    }

    fn recompute_layout(&mut self) {
        self.height = scale(TAB_BAR_HEIGHT, self.dpi);
        self.layout = compute_tab_layout(
            &self.items,
            self.width,
            self.dpi,
            self.show_memory_indicator,
            self.memory_limit_enabled,
            self.memory_over_limit,
        );
        self.update_shield_tooltip_rect();
        self.update_memory_tooltip_rect();
        self.rebuild_discarded_tooltips();
    }

    fn rebuild_discarded_tooltips(&mut self) {
        if self.tooltip.0.is_null() {
            return;
        }
        for uid in self.discarded_tooltip_uids.drain(..) {
            let ti = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                hwnd: self.hwnd,
                uId: uid,
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    self.tooltip,
                    TTM_DELTOOLW,
                    Some(WPARAM(0)),
                    Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
                );
            }
        }

        let tip = w!("Discarded to save memory — click to reload");
        let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        for (idx, (item, slot)) in self.items.iter().zip(self.layout.tabs.iter()).enumerate() {
            if !item.is_discarded {
                continue;
            }
            let uid = 100 + idx;
            let [tx, ty, tw, th] = slot.rect;
            let ti = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                uFlags: TTF_SUBCLASS | TTF_TRANSPARENT,
                hwnd: self.hwnd,
                uId: uid,
                hinst: hinstance.into(),
                rect: RECT {
                    left: tx.round() as i32,
                    top: ty.round() as i32,
                    right: (tx + tw).round() as i32,
                    bottom: (ty + th).round() as i32,
                },
                lpszText: PWSTR(tip.as_ptr() as *mut u16),
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    self.tooltip,
                    TTM_ADDTOOLW,
                    Some(WPARAM(0)),
                    Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
                );
            }
            self.discarded_tooltip_uids.push(uid);
        }
    }

    fn update_shield_tooltip_rect(&self) {
        if self.tooltip.0.is_null() {
            return;
        }
        let [sx, sy, sw, sh] = self.layout.shield_rect;
        let ti = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            hwnd: self.hwnd,
            uId: 1,
            rect: RECT {
                left: sx.round() as i32,
                top: sy.round() as i32,
                right: (sx + sw).round() as i32,
                bottom: (sy + sh).round() as i32,
            },
            ..Default::default()
        };
        unsafe {
            SendMessageW(
                self.tooltip,
                TTM_NEWTOOLRECTW,
                Some(WPARAM(0)),
                Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
            );
        }
    }

    fn update_memory_tooltip_rect(&self) {
        if self.tooltip.0.is_null() {
            return;
        }
        let [mx, my, mw, mh] = if self.show_memory_indicator {
            self.layout.memory_rect
        } else {
            [0.0; 4]
        };
        let ti = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            hwnd: self.hwnd,
            uId: 2,
            rect: RECT {
                left: mx.round() as i32,
                top: my.round() as i32,
                right: (mx + mw).round() as i32,
                bottom: (my + mh).round() as i32,
            },
            ..Default::default()
        };
        unsafe {
            SendMessageW(
                self.tooltip,
                TTM_NEWTOOLRECTW,
                Some(WPARAM(0)),
                Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
            );
        }
    }

    fn update_dpi(&mut self, dpi: u32) {
        if dpi == 0 || dpi == self.dpi {
            return;
        }
        self.dpi = dpi;
        let new_font = create_tab_font(dpi);
        if !new_font.0.is_null() {
            if !self.font.0.is_null() {
                let _ = unsafe { DeleteObject(self.font.into()) };
            }
            self.font = new_font;
        }
        self.recompute_layout();
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<HitTarget> {
        for (idx, slot) in self.layout.tabs.iter().enumerate() {
            let show_close = slot.is_active
                || matches!(
                    self.hovered,
                    Some(HitTarget::Tab(id) | HitTarget::Close(id)) if id == slot.id
                );
            if show_close && point_in_rect(x, y, slot.close_rect) {
                return Some(HitTarget::Close(slot.id));
            }
            if point_in_rect(x, y, slot.rect) {
                return Some(HitTarget::Tab(self.items[idx].id));
            }
        }
        if point_in_rect(x, y, self.layout.plus_rect) {
            return Some(HitTarget::Plus);
        }
        if self.show_memory_indicator
            && self.layout.memory_rect[2] > 0.0
            && point_in_rect(x, y, self.layout.memory_rect)
        {
            return Some(HitTarget::Memory);
        }
        if point_in_rect(x, y, self.layout.shield_rect) {
            return Some(HitTarget::Shield);
        }
        if point_in_rect(x, y, self.layout.minimize_rect) {
            return Some(HitTarget::Minimize);
        }
        if point_in_rect(x, y, self.layout.maximize_rect) {
            return Some(HitTarget::Maximize);
        }
        if point_in_rect(x, y, self.layout.window_close_rect) {
            return Some(HitTarget::WindowClose);
        }
        None
    }

    fn hit_test_tab_for_middle_click(&self, x: f32, y: f32) -> Option<u64> {
        self.layout
            .tabs
            .iter()
            .find(|slot| point_in_rect(x, y, slot.rect))
            .map(|slot| slot.id)
    }

    fn paint(&self, hdc: HDC) {
        let mut rc = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut rc) }.is_err() {
            return;
        }
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);

        let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
        if mem_dc.0.is_null() {
            return;
        }
        let bmp = unsafe { CreateCompatibleBitmap(hdc, w, h) };
        if bmp.0.is_null() {
            let _ = unsafe { DeleteDC(mem_dc) };
            return;
        }
        let old_bmp = unsafe { SelectObject(mem_dc, bmp.into()) };

        self.paint_contents(mem_dc, w, h);

        let _ = unsafe { BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY) };
        unsafe { SelectObject(mem_dc, old_bmp) };
        let _ = unsafe { DeleteObject(bmp.into()) };
        let _ = unsafe { DeleteDC(mem_dc) };
    }

    fn paint_contents(&self, mem_dc: HDC, w: i32, h: i32) {
        let palette = palette_for(self.effective);
        let dpi_scale = (self.dpi as f32 / 96.0).max(1.0);
        let tab_radius = 15.0 * dpi_scale;
        let close_icon_size = 10.0 * dpi_scale;
        let plus_icon_size = 14.0 * dpi_scale;
        let pad_left = 12.0 * dpi_scale;
        let pad_right = 8.0 * dpi_scale;
        let close_gap = 4.0 * dpi_scale;

        let mut text_draws: Vec<(String, RECT, u32)> = Vec::with_capacity(self.items.len());

        if let Some(canvas) = GraphicsCanvas::from_hdc(mem_dc) {
            // Paint the same horizontal candy gradient as the parent window so the strip blends cleanly.
            canvas.fill_rect_gradient([0.0, 0.0, w as f32, h as f32], &palette.toolbar_gradient);
            canvas.draw_line(
                0.0,
                h as f32 - 0.5,
                w as f32,
                h as f32 - 0.5,
                palette.tab_strip_bottom_border,
                1.0,
            );

            for (idx, slot) in self.layout.tabs.iter().enumerate() {
                let item = &self.items[idx];
                let tab_hovered = matches!(
                    self.hovered,
                    Some(HitTarget::Tab(id) | HitTarget::Close(id)) if id == slot.id
                );
                let close_hovered = self.hovered == Some(HitTarget::Close(slot.id));

                let inactive_bg = lerp_argb(
                    palette.tab_inactive,
                    palette.toolbar_gradient[0] & 0x00FF_FFFF,
                    0.20,
                );
                let bg = if slot.is_active {
                    palette.tab_active
                } else if tab_hovered {
                    palette.tab_hover
                } else if item.is_discarded {
                    scale_alpha(inactive_bg, 0.72)
                } else {
                    inactive_bg
                };
                canvas.rounded_rect_fill(slot.rect, tab_radius, &[bg]);

                let border = if slot.is_active {
                    palette.tab_active_border
                } else {
                    palette.tab_inactive_border
                };
                canvas.rounded_rect_stroke(slot.rect, tab_radius, border, 1.0);

                if slot.is_active {
                    let [tx, ty, tw, th] = slot.rect;
                    let inset = tab_radius.min(tw * 0.35);
                    if tw > inset * 2.0 {
                        canvas.draw_line(
                            tx + inset,
                            ty + th - 2.0,
                            tx + tw - inset,
                            ty + th - 2.0,
                            palette.tab_active_border,
                            2.0,
                        );
                    }
                }

                let show_close = slot.is_active || tab_hovered;
                if show_close {
                    let [cx, cy, cw, ch] = slot.close_rect;
                    if close_hovered {
                        canvas.rounded_rect_fill(
                            slot.close_rect,
                            cw * 0.5,
                            &[palette.tab_close_hover],
                        );
                    }
                    let icon_x = cx + (cw - close_icon_size) * 0.5;
                    let icon_y = cy + (ch - close_icon_size) * 0.5;
                    let close_color = if close_hovered || slot.is_active {
                        palette.address_text
                    } else {
                        palette.text_muted
                    };
                    canvas.draw_glyph(Glyph::Close, icon_x, icon_y, close_icon_size, close_color);
                }

                let [tx, ty, tw, th] = slot.rect;
                let mut text_left = tx + pad_left;
                if item.is_discarded {
                    let moon_size = 13.0 * dpi_scale;
                    let moon_y = ty + (th - moon_size) * 0.5;
                    canvas.draw_glyph(
                        Glyph::Moon,
                        text_left,
                        moon_y,
                        moon_size,
                        scale_alpha(palette.text_muted, 0.90),
                    );
                    text_left += moon_size + 5.0 * dpi_scale;
                }
                let text_right = if show_close {
                    (slot.close_rect[0] - close_gap).max(text_left)
                } else {
                    (tx + tw - pad_right).max(text_left)
                };
                let label = if item.title.trim().is_empty() {
                    "New Tab".to_string()
                } else {
                    item.title.clone()
                };
                let fg = if slot.is_active {
                    palette.address_text
                } else if item.is_discarded {
                    scale_alpha(palette.text_muted, 0.78)
                } else {
                    palette.text_muted
                };
                text_draws.push((
                    label,
                    RECT {
                        left: text_left.round() as i32,
                        top: ty.round() as i32,
                        right: text_right.round() as i32,
                        bottom: (ty + th).round() as i32,
                    },
                    fg,
                ));
            }

            // Plus button
            let [px, py, pw, ph] = self.layout.plus_rect;
            let plus_hovered = self.hovered == Some(HitTarget::Plus);
            let plus_pressed = self.pressed == Some(HitTarget::Plus) && plus_hovered;
            let plus_bg = if plus_pressed {
                palette.btn_pressed
            } else if plus_hovered {
                palette.hover_glow
            } else {
                palette.tab_inactive
            };
            canvas.rounded_rect_fill(self.layout.plus_rect, pw * 0.5, &[plus_bg]);
            if plus_hovered {
                canvas.rounded_rect_stroke(
                    [px + 0.5, py + 0.5, pw - 1.0, ph - 1.0],
                    pw * 0.5 - 0.5,
                    palette.hover_glow,
                    1.2 * dpi_scale,
                );
            } else {
                canvas.rounded_rect_stroke(
                    self.layout.plus_rect,
                    pw * 0.5,
                    palette.tab_inactive_border,
                    1.0,
                );
            }
            let plus_fg = if plus_hovered {
                palette.icon_on_accent
            } else {
                palette.icon_neutral
            };
            canvas.draw_glyph(
                Glyph::Plus,
                px + (pw - plus_icon_size) * 0.5,
                py + (ph - plus_icon_size) * 0.5,
                plus_icon_size,
                plus_fg,
            );

            // Top-right Memory usage pill (28px height, left of Shield; Activity glyph on hover/limit)
            if self.show_memory_indicator && self.layout.memory_rect[2] > 0.0 {
                let [mx, my, mw, mh] = self.layout.memory_rect;
                let mem_radius = mh * 0.5;
                let mem_hovered = self.hovered == Some(HitTarget::Memory);
                let mem_pressed = self.pressed == Some(HitTarget::Memory) && mem_hovered;
                let pill_gradient = if self.memory_over_limit {
                    &palette.warn_gradient
                } else {
                    &palette.accent_gradient
                };
                canvas.rounded_rect_fill(self.layout.memory_rect, mem_radius, pill_gradient);
                if mem_pressed {
                    canvas.rounded_rect_fill(
                        self.layout.memory_rect,
                        mem_radius,
                        &[palette.btn_pressed],
                    );
                } else if mem_hovered {
                    canvas.rounded_rect_fill(self.layout.memory_rect, mem_radius, &[0x36FF_FFFF]);
                    canvas.rounded_rect_stroke(
                        [mx + 1.0, my + 1.0, mw - 2.0, mh - 2.0],
                        mem_radius - 1.0,
                        0xCCFF_FFFF,
                        1.25 * dpi_scale,
                    );
                }
                let pad_x = 8.0 * dpi_scale;
                let mut text_x = mx + pad_x;
                let show_icon = mem_hovered || self.memory_limit_enabled || self.memory_over_limit;
                if show_icon {
                    let gsize = 13.0 * dpi_scale;
                    let gy = my + (mh - gsize) * 0.5;
                    canvas.draw_glyph(Glyph::Activity, text_x, gy, gsize, palette.icon_on_accent);
                    text_x += gsize + 5.0 * dpi_scale;
                }
                let text_w = (mx + mw - pad_x - text_x).max(0.0);
                canvas.draw_text_styled(
                    &self.memory_label,
                    [text_x, my, text_w, mh],
                    10.5 * dpi_scale,
                    palette.icon_on_accent,
                    true,
                    !show_icon,
                );
            }

            // Top-right Shield / Private button (34x28 pill)
            let [sx, sy, sw, sh] = self.layout.shield_rect;
            let shield_hovered = self.hovered == Some(HitTarget::Shield);
            let shield_pressed = self.pressed == Some(HitTarget::Shield) && shield_hovered;
            let shield_radius = sh * 0.5;
            canvas.rounded_rect_fill(
                self.layout.shield_rect,
                shield_radius,
                &palette.accent_gradient,
            );
            if shield_pressed {
                canvas.rounded_rect_fill(
                    self.layout.shield_rect,
                    shield_radius,
                    &[palette.btn_pressed],
                );
            } else if shield_hovered {
                canvas.rounded_rect_fill(self.layout.shield_rect, shield_radius, &[0x36FF_FFFF]);
                canvas.rounded_rect_stroke(
                    [sx + 1.0, sy + 1.0, sw - 2.0, sh - 2.0],
                    shield_radius - 1.0,
                    0xCCFF_FFFF,
                    1.25 * dpi_scale,
                );
            }
            let shield_size = 14.0 * dpi_scale;
            canvas.draw_glyph(
                Glyph::Shield,
                sx + (sw - shield_size) * 0.5,
                sy + (sh - shield_size) * 0.5,
                shield_size,
                palette.icon_on_accent,
            );

            // Window controls: Minimize, Maximize/Restore, Close (34x28, radius 8px)
            let win_radius = 8.0 * dpi_scale;
            let win_icon_size = 12.0 * dpi_scale;
            let win_fg = if self.effective.is_dark() {
                palette.icon_neutral
            } else {
                palette.address_text
            };
            let is_zoomed = unsafe { IsZoomed(self.parent) }.as_bool();
            let controls = [
                (
                    HitTarget::Minimize,
                    self.layout.minimize_rect,
                    Glyph::Minimize,
                    false,
                ),
                (
                    HitTarget::Maximize,
                    self.layout.maximize_rect,
                    if is_zoomed {
                        Glyph::Restore
                    } else {
                        Glyph::Maximize
                    },
                    false,
                ),
                (
                    HitTarget::WindowClose,
                    self.layout.window_close_rect,
                    Glyph::Close,
                    true,
                ),
            ];
            for (target, rect, glyph, is_close) in controls {
                let hovered = self.hovered == Some(target);
                let pressed = self.pressed == Some(target) && hovered;
                let bg = if pressed && is_close {
                    scale_alpha(palette.win_close_hover, 0.85)
                } else if hovered && is_close {
                    palette.win_close_hover
                } else if pressed {
                    palette.btn_pressed
                } else if hovered {
                    palette.win_btn_hover
                } else {
                    0
                };
                if (bg >> 24) > 0 {
                    canvas.rounded_rect_fill(rect, win_radius, &[bg]);
                }
                let fg = if is_close && hovered {
                    palette.icon_on_accent
                } else {
                    win_fg
                };
                let [rx, ry, rw, rh] = rect;
                canvas.draw_glyph(
                    glyph,
                    rx + (rw - win_icon_size) * 0.5,
                    ry + (rh - win_icon_size) * 0.5,
                    win_icon_size,
                    fg,
                );
            }
        }

        // Flush GDI+ before Win32 GDI DrawTextW renders ellipsized tab titles.
        let old_font = if !self.font.0.is_null() {
            unsafe { SelectObject(mem_dc, self.font.into()) }
        } else {
            Default::default()
        };
        unsafe { SetBkMode(mem_dc, TRANSPARENT) };
        for (title, mut rect, fg) in text_draws {
            if rect.right <= rect.left {
                continue;
            }
            let mut wide: Vec<u16> = title.encode_utf16().collect();
            if wide.is_empty() {
                continue;
            }
            unsafe {
                SetTextColor(mem_dc, argb_to_colorref(fg));
                DrawTextW(
                    mem_dc,
                    &mut wide,
                    &mut rect,
                    DT_END_ELLIPSIS | DT_SINGLELINE | DT_VCENTER,
                );
            }
        }
        if !self.font.0.is_null() {
            unsafe { SelectObject(mem_dc, old_font) };
        }
    }
}

impl Drop for TabBarState {
    fn drop(&mut self) {
        if !self.font.0.is_null() {
            let _ = unsafe { DeleteObject(self.font.into()) };
        }
    }
}

pub struct TabBar {
    pub hwnd: HWND,
    state: Rc<RefCell<TabBarState>>,
}

impl TabBar {
    pub fn create(parent: HWND, dpi: u32, effective: EffectiveTheme) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None) }.context("Failed to get module handle")?;
        let class_name = w!("MynaTabBar");
        REGISTER_TAB_BAR_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(tab_bar_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        });

        let height = scale(TAB_BAR_HEIGHT, dpi);
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                class_name,
                w!(""),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                100,
                height,
                Some(parent),
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .context("Failed to create tab bar window")?;

        let tooltip = create_shield_tooltip(hwnd, hinstance.into());
        let state = Rc::new(RefCell::new(TabBarState::new(
            parent, hwnd, tooltip, effective, dpi,
        )));
        let state_ptr = Box::into_raw(Box::new(Rc::clone(&state)));
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };

        Ok(Self { hwnd, state })
    }

    pub fn layout(&self, y: i32, client_width: i32, dpi: u32) -> i32 {
        let height = {
            let mut s = self.state.borrow_mut();
            s.width = client_width.max(0);
            s.update_dpi(dpi);
            s.recompute_layout();
            s.height
        };
        let _ = unsafe { MoveWindow(self.hwnd, 0, y, client_width.max(0), height, true) };
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        height
    }

    pub fn set_tabs(&self, items: Vec<TabBarItem>) {
        {
            let mut s = self.state.borrow_mut();
            s.items = items;
            s.recompute_layout();
            s.hovered = None;
            s.pressed = None;
        }
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub fn apply_theme(&self, effective: EffectiveTheme) {
        self.state.borrow_mut().effective = effective;
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub fn update_dpi(&self, dpi: u32) {
        self.state.borrow_mut().update_dpi(dpi);
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub fn memory_button_screen_rect(&self) -> RECT {
        let rect = self.state.borrow().layout.memory_rect;
        let hwnd = self.hwnd;
        let mut tl = POINT {
            x: rect[0].round() as i32,
            y: rect[1].round() as i32,
        };
        let mut br = POINT {
            x: (rect[0] + rect[2]).round() as i32,
            y: (rect[1] + rect[3]).round() as i32,
        };
        let _ = unsafe { ClientToScreen(hwnd, &mut tl) };
        let _ = unsafe { ClientToScreen(hwnd, &mut br) };
        RECT {
            left: tl.x,
            top: tl.y,
            right: br.x,
            bottom: br.y,
        }
    }

    pub fn set_memory_indicator(
        &self,
        visible: bool,
        label: Option<&str>,
        limit_enabled: bool,
        over_limit: bool,
    ) -> bool {
        let layout_changed = {
            let mut s = self.state.borrow_mut();
            let old_wide = s.memory_limit_enabled || s.memory_over_limit;
            let new_wide = limit_enabled || over_limit;
            let changed = s.show_memory_indicator != visible || (visible && old_wide != new_wide);
            s.show_memory_indicator = visible;
            s.memory_limit_enabled = limit_enabled;
            s.memory_over_limit = over_limit;
            if let Some(text) = label {
                s.memory_label = text.to_string();
            }
            if !visible {
                if s.hovered == Some(HitTarget::Memory) {
                    s.hovered = None;
                }
                if s.pressed == Some(HitTarget::Memory) {
                    s.pressed = None;
                }
            }
            if changed {
                s.recompute_layout();
            }
            changed
        };
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        layout_changed
    }
}

fn compute_tab_layout(
    items: &[TabBarItem],
    client_width: i32,
    dpi: u32,
    show_memory_indicator: bool,
    memory_limit_enabled: bool,
    memory_over_limit: bool,
) -> TabStripLayout {
    let w = client_width.max(0) as f32;
    let pad_x = scale_f(8, dpi);
    let right_margin = scale_f(8, dpi);
    let gap = scale_f(4, dpi);
    let plus_gap = scale_f(6, dpi);
    let bar_h = scale_f(TAB_BAR_HEIGHT, dpi);
    let tab_h = scale_f(30, dpi);
    let tab_y = (bar_h - tab_h) * 0.5;
    let plus_size = scale_f(30, dpi);
    let plus_y = (bar_h - plus_size) * 0.5;
    let close_size = scale_f(16, dpi);
    let close_pad_right = scale_f(8, dpi);
    let max_tab_w = scale_f(220, dpi);
    let min_tab_w = scale_f(120, dpi);

    // Top-right cluster: [Memory pill (28px H)?] [Shield (34x28)] [— (34x28)] [□ (34x28)] [× (34x28)]
    let win_w = scale_f(34, dpi);
    let win_h = scale_f(28, dpi);
    let win_y = (bar_h - win_h) * 0.5;
    let win_gap = scale_f(4, dpi);
    let shield_gap = scale_f(6, dpi);
    let mem_gap = scale_f(8, dpi);
    let cluster_gap = scale_f(10, dpi);

    let win_close_x = (w - right_margin - win_w).max(0.0);
    let win_max_x = (win_close_x - win_gap - win_w).max(0.0);
    let win_min_x = (win_max_x - win_gap - win_w).max(0.0);
    let shield_x = (win_min_x - shield_gap - win_w).max(0.0);

    let window_close_rect = [win_close_x, win_y, win_w, win_h];
    let maximize_rect = [win_max_x, win_y, win_w, win_h];
    let minimize_rect = [win_min_x, win_y, win_w, win_h];
    let shield_rect = [shield_x, win_y, win_w, win_h];

    let (memory_rect, right_limit) = if show_memory_indicator {
        let mem_w = if memory_limit_enabled || memory_over_limit {
            scale_f(126, dpi)
        } else {
            scale_f(108, dpi)
        };
        let mem_x = (shield_x - mem_gap - mem_w).max(0.0);
        (
            [mem_x, win_y, mem_w, win_h],
            (mem_x - cluster_gap).max(pad_x),
        )
    } else {
        ([0.0; 4], (shield_x - cluster_gap).max(pad_x))
    };

    let count = items.len();
    if count == 0 {
        return TabStripLayout {
            tabs: Vec::new(),
            plus_rect: [pad_x, plus_y, plus_size, plus_size],
            memory_rect,
            shield_rect,
            minimize_rect,
            maximize_rect,
            window_close_rect,
        };
    }

    let avail = (right_limit - pad_x - plus_size - plus_gap).max(0.0);
    let total_gaps = (count.saturating_sub(1) as f32) * gap;
    let raw_tab_w = (avail - total_gaps) / (count as f32);
    let tab_w = if raw_tab_w >= min_tab_w {
        raw_tab_w.min(max_tab_w)
    } else {
        raw_tab_w.max(scale_f(32, dpi))
    };

    let mut tabs = Vec::with_capacity(count);
    let mut x = pad_x;
    for item in items {
        let close_x = x + tab_w - close_pad_right - close_size;
        let close_y = tab_y + (tab_h - close_size) * 0.5;
        tabs.push(TabSlot {
            id: item.id,
            is_active: item.is_active,
            rect: [x, tab_y, tab_w, tab_h],
            close_rect: [close_x, close_y, close_size, close_size],
        });
        x += tab_w + gap;
    }

    let last_right = x - gap;
    let plus_x = (last_right + plus_gap).min((right_limit - plus_size).max(pad_x));
    let plus_rect = [plus_x, plus_y, plus_size, plus_size];

    TabStripLayout {
        tabs,
        plus_rect,
        memory_rect,
        shield_rect,
        minimize_rect,
        maximize_rect,
        window_close_rect,
    }
}

fn create_shield_tooltip(parent: HWND, hinstance: windows::Win32::Foundation::HINSTANCE) -> HWND {
    let Ok(tooltip) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            TOOLTIPS_CLASSW,
            w!(""),
            WS_POPUP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(TTS_NOPREFIX),
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(hinstance),
            None,
        )
    }) else {
        return HWND::default();
    };

    let tip = w!("New Private Window (Ctrl+Shift+N)");
    let ti = TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_SUBCLASS | TTF_TRANSPARENT,
        hwnd: parent,
        uId: 1,
        hinst: hinstance,
        lpszText: PWSTR(tip.as_ptr() as *mut u16),
        ..Default::default()
    };
    let mem_tip = w!("Memory usage — click for details");
    let mem_ti = TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_SUBCLASS | TTF_TRANSPARENT,
        hwnd: parent,
        uId: 2,
        hinst: hinstance,
        lpszText: PWSTR(mem_tip.as_ptr() as *mut u16),
        ..Default::default()
    };
    unsafe {
        SendMessageW(
            tooltip,
            TTM_ADDTOOLW,
            Some(WPARAM(0)),
            Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
        );
        SendMessageW(
            tooltip,
            TTM_ADDTOOLW,
            Some(WPARAM(0)),
            Some(LPARAM(&mem_ti as *const TTTOOLINFOW as isize)),
        );
    }
    tooltip
}

fn point_in_rect(x: f32, y: f32, rect: [f32; 4]) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

fn scale(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32) / 96
}

fn scale_f(px: i32, dpi: u32) -> f32 {
    ((px * dpi as i32) / 96) as f32
}

fn create_tab_font(dpi: u32) -> HFONT {
    // 10pt Segoe UI scaled by DPI.
    let height = -((10 * dpi as i32) / 72).max(1);
    let face = to_wide("Segoe UI");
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

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<TabBarState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<TabBarState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

fn post_tab_action(parent: HWND, target: HitTarget) {
    match target {
        HitTarget::Tab(id) => {
            let _ = unsafe {
                PostMessageW(
                    Some(parent),
                    WM_APP_TAB_SWITCH,
                    WPARAM(id as usize),
                    LPARAM(0),
                )
            };
        }
        HitTarget::Close(id) => {
            let _ = unsafe {
                PostMessageW(
                    Some(parent),
                    WM_APP_TAB_CLOSE,
                    WPARAM(id as usize),
                    LPARAM(0),
                )
            };
        }
        HitTarget::Plus => {
            let _ = unsafe { PostMessageW(Some(parent), WM_APP_TAB_NEW, WPARAM(0), LPARAM(0)) };
        }
        HitTarget::Memory => {
            let _ = unsafe {
                PostMessageW(
                    Some(parent),
                    WM_COMMAND,
                    WPARAM(usize::from(ID_BTN_MEMORY)),
                    LPARAM(0),
                )
            };
        }
        HitTarget::Shield => {
            let _ = unsafe {
                PostMessageW(
                    Some(parent),
                    WM_COMMAND,
                    WPARAM(ID_MENU_NEW_PRIVATE as usize),
                    LPARAM(0),
                )
            };
        }
        HitTarget::Minimize => {
            let _ = unsafe { ShowWindow(parent, SW_MINIMIZE) };
        }
        HitTarget::Maximize => {
            let cmd = if unsafe { IsZoomed(parent) }.as_bool() {
                SW_RESTORE
            } else {
                SW_MAXIMIZE
            };
            let _ = unsafe { ShowWindow(parent, cmd) };
        }
        HitTarget::WindowClose => {
            let _ = unsafe { PostMessageW(Some(parent), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }
}

unsafe extern "system" fn tab_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_NCHITTEST => {
            if let Some(state) = get_state(hwnd) {
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                if unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt) }.as_bool()
                {
                    let s = state.borrow();
                    let edge = scale(5, s.dpi);
                    let maximized = unsafe { IsZoomed(s.parent) }.as_bool();
                    if maximized {
                        // While maximized, claim empty drag area as HTCLIENT so we can detect a
                        // manual drag-to-restore gesture and double-click restore.
                        return LRESULT(HTCLIENT as isize);
                    }
                    if pt.y < edge || pt.x < edge || pt.x >= s.width - edge {
                        return LRESULT(HTTRANSPARENT as isize);
                    }
                    if s.hit_test(pt.x as f32, pt.y as f32).is_some() {
                        return LRESULT(HTCLIENT as isize);
                    }
                }
                return LRESULT(HTTRANSPARENT as isize);
            }
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if let Some(state) = get_state(hwnd) {
                state.borrow().paint(hdc);
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            return LRESULT(0);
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
            let drag_ctx = if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut s = state.borrow_mut();
                let hit = s.hit_test(x, y);
                s.pressed = hit;
                if hit.is_some() {
                    None
                } else if unsafe { IsZoomed(s.parent) }.as_bool() {
                    Some((s.parent, s.dpi))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((parent, dpi)) = drag_ctx {
                let mut start_cur = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                if unsafe { ClientToScreen(hwnd, &mut start_cur) }.as_bool() {
                    run_maximized_drag_loop(hwnd, parent, dpi, start_cur);
                }
            } else if let Some(state) = get_state(hwnd) {
                if state.borrow().pressed.is_some() {
                    unsafe { SetCapture(hwnd) };
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONDBLCLK => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let parent = {
                    let s = state.borrow();
                    if s.hit_test(x, y).is_none() && unsafe { IsZoomed(s.parent) }.as_bool() {
                        Some(s.parent)
                    } else {
                        None
                    }
                };
                if let Some(parent) = parent {
                    let _ = unsafe { ShowWindow(parent, SW_RESTORE) };
                    return LRESULT(0);
                }
            }
        }
        WM_LBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let (parent, fire) = {
                    let mut s = state.borrow_mut();
                    let pressed = s.pressed.take();
                    let hit = s.hit_test(x, y);
                    let fire = match (pressed, hit) {
                        (Some(a), Some(b)) if a == b => Some(a),
                        _ => None,
                    };
                    (s.parent, fire)
                };
                if unsafe { GetCapture() } == hwnd {
                    let _ = unsafe { ReleaseCapture() };
                }
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                if let Some(target) = fire {
                    post_tab_action(parent, target);
                }
            }
            return LRESULT(0);
        }
        WM_MBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let (parent, hit_tab) = {
                    let s = state.borrow();
                    (s.parent, s.hit_test_tab_for_middle_click(x, y))
                };
                if let Some(id) = hit_tab {
                    post_tab_action(parent, HitTarget::Close(id));
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<TabBarState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn exceeded_drag_threshold(start: POINT, current: POINT, threshold_px: i32) -> bool {
    let dx = (current.x - start.x).abs();
    let dy = (current.y - start.y).abs();
    dx.max(dy) >= threshold_px
}

fn cursor_monitor_work_area(pt: POINT) -> RECT {
    let monitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
        mi.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        }
    }
}

fn compute_restored_drag_origin(
    start_cur: POINT,
    cur: POINT,
    pre_zoom_rect: RECT,
    rest_w: i32,
    rest_h: i32,
    caption_h: i32,
    work: RECT,
) -> (i32, i32) {
    let zoom_w = (pre_zoom_rect.right - pre_zoom_rect.left).max(1) as f32;
    let frac_x = ((start_cur.x - pre_zoom_rect.left) as f32 / zoom_w).clamp(0.05, 0.95);
    let offset_x = (frac_x * (rest_w.max(1) as f32)).round() as i32;
    let offset_y = (start_cur.y - pre_zoom_rect.top).clamp(0, caption_h.max(8) - 4);

    let raw_x = cur.x - offset_x;
    let raw_y = cur.y - offset_y;

    let min_x = work.left;
    let max_x = (work.right - rest_w).max(min_x);
    let min_y = work.top;
    let max_y = (work.bottom - rest_h).max(min_y);

    (raw_x.clamp(min_x, max_x), raw_y.clamp(min_y, max_y))
}

fn run_maximized_drag_loop(tab_bar: HWND, parent: HWND, dpi: u32, start_cur: POINT) {
    let mut pre_zoom_rect = RECT::default();
    if unsafe { GetWindowRect(parent, &mut pre_zoom_rect) }.is_err() {
        return;
    }

    let threshold = scale(MAXIMIZED_DRAG_THRESHOLD_PX, dpi).max(MAXIMIZED_DRAG_THRESHOLD_PX);
    let caption_h = scale(TAB_BAR_HEIGHT, dpi);
    let mut restored = false;
    let mut anchor_cur = start_cur;
    let mut win_origin = (pre_zoom_rect.left, pre_zoom_rect.top);

    unsafe { SetCapture(tab_bar) };

    while unsafe { GetCapture() } == tab_bar {
        let mut msg = MSG::default();
        let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if res.0 <= 0 {
            if res.0 == 0 {
                unsafe { PostQuitMessage(msg.wParam.0 as i32) };
            }
            break;
        }

        match msg.message {
            WM_KEYDOWN | WM_SYSKEYDOWN if msg.wParam.0 == usize::from(VK_ESCAPE.0) => break,
            WM_LBUTTONUP | WM_RBUTTONDOWN | WM_CANCELMODE | WM_CAPTURECHANGED => break,
            WM_MOUSEMOVE => {
                let mut cur = POINT::default();
                if unsafe { GetCursorPos(&mut cur) }.is_ok() {
                    if !restored {
                        if exceeded_drag_threshold(start_cur, cur, threshold) {
                            let _ = unsafe { ShowWindow(parent, SW_RESTORE) };
                            let mut rest_rect = RECT::default();
                            if unsafe { GetWindowRect(parent, &mut rest_rect) }.is_ok() {
                                let rest_w = rest_rect.right - rest_rect.left;
                                let rest_h = rest_rect.bottom - rest_rect.top;
                                let work = cursor_monitor_work_area(cur);
                                let (nx, ny) = compute_restored_drag_origin(
                                    start_cur,
                                    cur,
                                    pre_zoom_rect,
                                    rest_w,
                                    rest_h,
                                    caption_h,
                                    work,
                                );
                                let _ = unsafe {
                                    SetWindowPos(
                                        parent,
                                        None,
                                        nx,
                                        ny,
                                        0,
                                        0,
                                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                                    )
                                };
                                restored = true;
                                anchor_cur = cur;
                                win_origin = (nx, ny);
                            } else {
                                break;
                            }
                        }
                    } else {
                        let nx = win_origin.0 + (cur.x - anchor_cur.x);
                        let ny = win_origin.1 + (cur.y - anchor_cur.y);
                        let _ = unsafe {
                            SetWindowPos(
                                parent,
                                None,
                                nx,
                                ny,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            )
                        };
                    }
                }
                continue;
            }
            _ => {}
        }

        let _ = unsafe { TranslateMessage(&msg) };
        unsafe { DispatchMessageW(&msg) };
    }

    if unsafe { GetCapture() } == tab_bar {
        let _ = unsafe { ReleaseCapture() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_tab_widths_and_places_plus_button() {
        let items = vec![
            TabBarItem {
                id: 1,
                title: "One".to_string(),
                is_active: true,
                is_discarded: false,
            },
            TabBarItem {
                id: 2,
                title: "Two".to_string(),
                is_active: false,
                is_discarded: true,
            },
        ];
        let layout = compute_tab_layout(&items, 1200, 96, true, false, false);
        assert_eq!(layout.tabs.len(), 2);
        assert!((layout.tabs[0].rect[2] - 220.0).abs() < f32::EPSILON);
        assert!((layout.tabs[0].rect[3] - 30.0).abs() < f32::EPSILON);
        assert!((layout.plus_rect[2] - 30.0).abs() < f32::EPSILON);
        assert!(layout.plus_rect[0] > layout.tabs[1].rect[0] + layout.tabs[1].rect[2]);
        assert!((layout.memory_rect[3] - 28.0).abs() < f32::EPSILON);
        assert!(layout.memory_rect[0] + layout.memory_rect[2] < layout.shield_rect[0]);
    }

    #[test]
    fn shrinks_tabs_cleanly_and_toggles_memory_pill_when_crowded() {
        let items: Vec<TabBarItem> = (1..=12)
            .map(|id| TabBarItem {
                id,
                title: format!("Tab {id}"),
                is_active: id == 1,
                is_discarded: false,
            })
            .collect();
        let layout = compute_tab_layout(&items, 900, 96, true, false, false);
        assert_eq!(layout.tabs.len(), 12);
        let last = layout.tabs.last().expect("last tab");
        assert!(last.rect[0] + last.rect[2] < layout.plus_rect[0]);
        assert!(layout.plus_rect[0] + layout.plus_rect[2] <= layout.memory_rect[0]);
        assert_eq!(layout.shield_rect[2], 34.0);
        assert_eq!(layout.window_close_rect[2], 34.0);
        assert_eq!(
            layout.window_close_rect[0] + layout.window_close_rect[2],
            892.0
        );

        let hidden = compute_tab_layout(&items, 900, 96, false, false, false);
        assert_eq!(hidden.memory_rect[2], 0.0);
        assert!(hidden.tabs[0].rect[2] > layout.tabs[0].rect[2]);
    }

    #[test]
    fn maximized_drag_threshold_ignores_clicks_under_four_pixels() {
        let start = POINT { x: 500, y: 15 };
        assert!(!exceeded_drag_threshold(start, POINT { x: 503, y: 18 }, 4));
        assert!(exceeded_drag_threshold(start, POINT { x: 504, y: 15 }, 4));
        assert!(exceeded_drag_threshold(start, POINT { x: 500, y: 19 }, 4));
    }

    #[test]
    fn restored_drag_origin_preserves_cursor_fraction_and_clamps_to_monitor() {
        let pre_zoom = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let (x, y) = compute_restored_drag_origin(
            POINT { x: 960, y: 12 },
            POINT { x: 966, y: 16 },
            pre_zoom,
            1200,
            800,
            36,
            work,
        );
        assert_eq!((x, y), (366, 4));

        // Secondary monitor offset work area.
        let sec_pre = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1032,
        };
        let sec_work = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1032,
        };
        let (sx, sy) = compute_restored_drag_origin(
            POINT { x: 2880, y: 10 },
            POINT { x: 2885, y: 14 },
            sec_pre,
            1200,
            800,
            36,
            sec_work,
        );
        assert_eq!((sx, sy), (2285, 4));
    }
}
