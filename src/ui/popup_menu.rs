use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, GetMonitorInfoW,
    MonitorFromWindow, ReleaseDC, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, KillTimer, LoadCursorW, RegisterClassExW, SetForegroundWindow, SetTimer,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, UpdateLayeredWindow, GWLP_USERDATA, IDC_ARROW,
    MSG, SW_SHOW, ULW_ALPHA, WA_INACTIVE, WM_ACTIVATE, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::theme::EffectiveTheme;
use crate::ui::theme_palette::{palette_for, scale_alpha};
use crate::ui::{
    ID_MENU_ABOUT, ID_MENU_BOOKMARKS, ID_MENU_DOWNLOADS, ID_MENU_EXIT, ID_MENU_EXTENSIONS,
    ID_MENU_HISTORY, ID_MENU_NEW_PRIVATE, ID_MENU_NEW_TAB, ID_MENU_SETTINGS,
};

const TIMER_HOVER_ANIM: usize = 1;
const HOVER_FRAME_MS: u32 = 16;
const HOVER_STEP: f32 = 16.0 / 100.0;

static REGISTER_POPUP_CLASS: Once = Once::new();

#[derive(Clone, Copy)]
pub struct PopupOption<'a> {
    pub id: u32,
    pub label: &'a str,
    pub selected: bool,
}

#[derive(Clone)]
struct PopupRow {
    id: u32,
    glyph: Option<Glyph>,
    label: String,
    shortcut: &'static str,
    divider_after: bool,
    selected_mark: bool,
}

fn main_menu_rows() -> Vec<PopupRow> {
    vec![
        PopupRow {
            id: ID_MENU_NEW_TAB,
            glyph: Some(Glyph::Plus),
            label: "New Tab".to_string(),
            shortcut: "Ctrl+T",
            divider_after: false,
            selected_mark: false,
        },
        PopupRow {
            id: ID_MENU_NEW_PRIVATE,
            glyph: Some(Glyph::Shield),
            label: "New Private Window".to_string(),
            shortcut: "Ctrl+Shift+N",
            divider_after: true,
            selected_mark: false,
        },
        PopupRow {
            id: ID_MENU_BOOKMARKS,
            glyph: Some(Glyph::Pin),
            label: "Bookmarks \u{25B6}".to_string(),
            shortcut: "Ctrl+D",
            divider_after: false,
            selected_mark: false,
        },
        PopupRow {
            id: ID_MENU_HISTORY,
            glyph: Some(Glyph::Search),
            label: "History".to_string(),
            shortcut: "Ctrl+H",
            divider_after: false,
            selected_mark: false,
        },
        PopupRow {
            id: ID_MENU_DOWNLOADS,
            glyph: Some(Glyph::Activity),
            label: "Downloads".to_string(),
            shortcut: "Ctrl+J",
            divider_after: true,
            selected_mark: false,
        },
        PopupRow {
            id: ID_MENU_SETTINGS,
            glyph: Some(Glyph::Gear),
            label: "Settings...".to_string(),
            shortcut: "Ctrl+,",
            divider_after: false,
            selected_mark: false,
        },
        PopupRow {
            id: ID_MENU_EXTENSIONS,
            glyph: Some(Glyph::Puzzle),
            label: "Extensions".to_string(),
            shortcut: "Ctrl+Shift+E",
            divider_after: true,
            selected_mark: false,
        },
        PopupRow {
            id: ID_MENU_ABOUT,
            glyph: Some(Glyph::Info),
            label: "About Myna".to_string(),
            shortcut: "",
            divider_after: true,
            selected_mark: false,
        },
        PopupRow {
            id: ID_MENU_EXIT,
            glyph: Some(Glyph::Power),
            label: "Exit".to_string(),
            shortcut: "",
            divider_after: false,
            selected_mark: false,
        },
    ]
}

struct PopupState {
    hwnd: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    card_x: i32,
    card_y: i32,
    card_w: i32,
    card_h: i32,
    total_w: i32,
    total_h: i32,
    screen_x: i32,
    screen_y: i32,
    item_h: i32,
    rows: Vec<PopupRow>,
    item_rects: Vec<[f32; 4]>,
    divider_ys: Vec<f32>,
    hovered: Option<usize>,
    hover_alpha: Vec<f32>,
    tracking_mouse: bool,
    selected: Option<u32>,
    done: bool,
}

impl PopupState {
    #[allow(clippy::too_many_arguments)]
    fn new(
        hwnd: HWND,
        effective: EffectiveTheme,
        dpi: u32,
        shadow: i32,
        card_w: i32,
        card_h: i32,
        item_h: i32,
        screen_x: i32,
        screen_y: i32,
        rows: Vec<PopupRow>,
    ) -> Self {
        let pad = scale(8, dpi);
        let div_h = scale(9, dpi);

        let mut item_rects = Vec::with_capacity(rows.len());
        let mut divider_ys = Vec::new();
        let item_w = (card_w - pad * 2) as f32;
        let mut y = shadow + pad;
        for row in &rows {
            item_rects.push([(shadow + pad) as f32, y as f32, item_w, item_h as f32]);
            y += item_h;
            if row.divider_after {
                divider_ys.push((y + div_h / 2) as f32);
                y += div_h;
            }
        }
        let hovered = rows.iter().position(|r| r.selected_mark);
        let hover_alpha = rows
            .iter()
            .map(|r| if r.selected_mark { 0.45 } else { 0.0 })
            .collect();

        Self {
            hwnd,
            effective,
            dpi,
            card_x: shadow,
            card_y: shadow,
            card_w,
            card_h,
            total_w: card_w + shadow * 2,
            total_h: card_h + shadow * 2,
            screen_x,
            screen_y,
            item_h,
            rows,
            item_rects,
            divider_ys,
            hovered,
            hover_alpha,
            tracking_mouse: false,
            selected: None,
            done: false,
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<usize> {
        for (i, [ix, iy, iw, ih]) in self.item_rects.iter().enumerate() {
            if x >= *ix && x <= *ix + *iw && y >= *iy && y <= *iy + *ih {
                return Some(i);
            }
        }
        None
    }

    fn step_animation(&mut self) -> bool {
        let mut animating = false;
        for i in 0..self.rows.len() {
            let target = if self.hovered == Some(i) { 1.0 } else { 0.0 };
            let current = self.hover_alpha[i];
            if (current - target).abs() <= HOVER_STEP {
                self.hover_alpha[i] = target;
            } else if current < target {
                self.hover_alpha[i] = (current + HOVER_STEP).min(1.0);
                animating = true;
            } else {
                self.hover_alpha[i] = (current - HOVER_STEP).max(0.0);
                animating = true;
            }
        }
        animating
    }

    fn render(&self) {
        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.0.is_null() {
            return;
        }
        let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        if mem_dc.0.is_null() {
            unsafe { ReleaseDC(None, screen_dc) };
            return;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: self.total_w,
                biHeight: -self.total_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(dib) =
            (unsafe { CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) })
        else {
            let _ = unsafe { DeleteDC(mem_dc) };
            unsafe { ReleaseDC(None, screen_dc) };
            return;
        };

        if !bits.is_null() {
            let byte_len = (self.total_w * self.total_h * 4) as usize;
            unsafe { std::ptr::write_bytes(bits as *mut u8, 0, byte_len) };
            let old_obj = unsafe { SelectObject(mem_dc, dib.into()) };

            if let Some(canvas) = unsafe {
                GraphicsCanvas::from_pargb_bits(self.total_w, self.total_h, bits as *mut u8)
            } {
                self.paint_card(&canvas);
            }

            let pt_dst = POINT {
                x: self.screen_x,
                y: self.screen_y,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: self.total_w,
                cy: self.total_h,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = unsafe {
                UpdateLayeredWindow(
                    self.hwnd,
                    Some(screen_dc),
                    Some(&pt_dst),
                    Some(&sz),
                    Some(mem_dc),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
            };

            unsafe { SelectObject(mem_dc, old_obj) };
        }

        let _ = unsafe { DeleteObject(dib.into()) };
        let _ = unsafe { DeleteDC(mem_dc) };
        unsafe { ReleaseDC(None, screen_dc) };
    }

    fn paint_card(&self, canvas: &GraphicsCanvas) {
        let palette = palette_for(self.effective);
        let dpi_scale = (self.dpi as f32 / 96.0).max(1.0);
        let cx = self.card_x as f32;
        let cy = self.card_y as f32;
        let cw = self.card_w as f32;
        let ch = self.card_h as f32;
        let radius = 12.0 * dpi_scale;

        // Soft layered drop shadow + subtle 1px offset shadow.
        canvas.rounded_rect_fill(
            [
                cx - 3.0 * dpi_scale,
                cy - 1.0 * dpi_scale,
                cw + 6.0 * dpi_scale,
                ch + 6.0 * dpi_scale,
            ],
            radius + 3.0,
            &[0x1200_0000],
        );
        canvas.rounded_rect_fill(
            [
                cx - 1.5 * dpi_scale,
                cy,
                cw + 3.0 * dpi_scale,
                ch + 3.0 * dpi_scale,
            ],
            radius + 1.5,
            &[0x1E00_0000],
        );
        canvas.rounded_rect_fill([cx + 1.0, cy + 1.0, cw, ch], radius, &[0x2800_0000]);

        let card_rect = [cx, cy, cw, ch];
        canvas.rounded_rect_fill_vertical(card_rect, radius, &palette.popup_gradient);
        canvas.rounded_rect_stroke(card_rect, radius, palette.popup_border, 1.0 * dpi_scale);

        let item_pad_x = 12.0 * dpi_scale;
        let icon_size = 18.0 * dpi_scale;
        let icon_gap = 10.0 * dpi_scale;
        let item_radius = 8.0 * dpi_scale;
        let font_px = if self.item_h < scale(38, self.dpi) {
            13.0 * dpi_scale
        } else {
            13.5 * dpi_scale
        };

        for (i, item) in self.rows.iter().enumerate() {
            let [ix, iy, iw, ih] = self.item_rects[i];
            let alpha = self.hover_alpha[i];

            if alpha > 0.01 {
                let fill_stops = [
                    scale_alpha(
                        palette.accent_gradient[0],
                        palette.popup_hover_alpha * alpha,
                    ),
                    scale_alpha(
                        palette.accent_gradient[1],
                        palette.popup_hover_alpha * alpha,
                    ),
                    scale_alpha(
                        palette.accent_gradient[2],
                        palette.popup_hover_alpha * alpha,
                    ),
                ];
                canvas.rounded_rect_fill([ix, iy, iw, ih], item_radius, &fill_stops);
            }

            let fg = if alpha > 0.45 {
                palette.popup_hover_text
            } else {
                palette.popup_text
            };

            let text_x = if let Some(glyph) = item.glyph {
                let icon_x = ix + item_pad_x;
                let icon_y = iy + (ih - icon_size) * 0.5;
                canvas.draw_glyph(glyph, icon_x, icon_y, icon_size, fg);
                icon_x + icon_size + icon_gap
            } else {
                ix + item_pad_x
            };

            let shortcut_w = if item.shortcut.is_empty() {
                0.0
            } else if item.shortcut.len() > 6 {
                86.0 * dpi_scale
            } else {
                50.0 * dpi_scale
            };
            let dot_w = if item.selected_mark {
                14.0 * dpi_scale
            } else {
                0.0
            };
            let text_w = (iw - (text_x - ix) - item_pad_x - shortcut_w - dot_w).max(20.0);
            canvas.draw_text(&item.label, [text_x, iy, text_w, ih], font_px, fg);
            if !item.shortcut.is_empty() {
                let sc_fg = if alpha > 0.45 { fg } else { palette.text_muted };
                canvas.draw_text(
                    item.shortcut,
                    [
                        ix + iw - item_pad_x - shortcut_w + 4.0 * dpi_scale,
                        iy,
                        shortcut_w,
                        ih,
                    ],
                    font_px * 0.85,
                    sc_fg,
                );
            } else if item.selected_mark {
                let dot = 6.0 * dpi_scale;
                let dx = ix + iw - item_pad_x - dot;
                let dy = iy + (ih - dot) * 0.5;
                canvas.rounded_rect_fill(
                    [dx, dy, dot, dot],
                    dot * 0.5,
                    &[palette.tab_active_border],
                );
            }
        }

        let div_pad = 12.0 * dpi_scale;
        for &div_y in &self.divider_ys {
            canvas.draw_line(
                cx + div_pad,
                div_y,
                cx + cw - div_pad,
                div_y,
                palette.popup_divider,
                1.0,
            );
        }
    }
}

pub struct PopupMenu;

impl PopupMenu {
    /// Shows the custom candy popup menu anchored to `anchor_rect` and invokes `on_select`
    /// with the chosen command ID after the popup closes.
    pub fn show<F: FnOnce(u32)>(
        parent: HWND,
        anchor_rect: RECT,
        effective: EffectiveTheme,
        dpi: u32,
        on_select: F,
    ) {
        let rows = main_menu_rows();
        let card_w = scale(256, dpi);
        let item_h = scale(40, dpi);
        if let Some(id) = Self::show_rows(parent, anchor_rect, card_w, item_h, effective, dpi, rows)
        {
            on_select(id);
        }
    }

    /// Shows a candy picker dropdown anchored below `anchor_rect` and returns the selected option ID.
    pub fn show_picker(
        parent: HWND,
        anchor_rect: RECT,
        card_w: i32,
        effective: EffectiveTheme,
        dpi: u32,
        options: &[PopupOption<'_>],
    ) -> Option<u32> {
        let rows: Vec<PopupRow> = options
            .iter()
            .map(|opt| PopupRow {
                id: opt.id,
                glyph: None,
                label: opt.label.to_string(),
                shortcut: "",
                divider_after: false,
                selected_mark: opt.selected,
            })
            .collect();
        let item_h = scale(34, dpi);
        Self::show_rows(parent, anchor_rect, card_w, item_h, effective, dpi, rows)
    }

    fn show_rows(
        parent: HWND,
        anchor_rect: RECT,
        card_w: i32,
        item_h: i32,
        effective: EffectiveTheme,
        dpi: u32,
        rows: Vec<PopupRow>,
    ) -> Option<u32> {
        let hinstance = unsafe { GetModuleHandleW(None) }.ok()?;

        let class_name = w!("MynaCandyPopupMenu");
        REGISTER_POPUP_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(popup_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        });

        let pad = scale(8, dpi);
        let div_h = scale(9, dpi);
        let div_count = rows.iter().filter(|r| r.divider_after).count() as i32;
        let card_h = pad * 2 + item_h * (rows.len() as i32) + div_h * div_count;
        let shadow = scale(8, dpi);

        let work = monitor_work_area(parent);
        let (card_x, card_y) = compute_popup_position(anchor_rect, card_w, card_h, work, dpi);
        let screen_x = card_x - shadow;
        let screen_y = card_y - shadow;

        let Ok(popup) = (unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class_name,
                w!(""),
                WS_POPUP,
                screen_x,
                screen_y,
                card_w + shadow * 2,
                card_h + shadow * 2,
                Some(parent),
                None,
                Some(hinstance.into()),
                None,
            )
        }) else {
            return None;
        };

        let state = Rc::new(RefCell::new(PopupState::new(
            popup, effective, dpi, shadow, card_w, card_h, item_h, screen_x, screen_y, rows,
        )));
        let state_ptr = Box::into_raw(Box::new(Rc::clone(&state)));
        unsafe { SetWindowLongPtrW(popup, GWLP_USERDATA, state_ptr as isize) };

        state.borrow().render();
        let _ = unsafe { ShowWindow(popup, SW_SHOW) };
        let _ = unsafe { SetForegroundWindow(popup) };
        let _ = unsafe { SetFocus(Some(popup)) };

        let mut msg = MSG::default();
        while !state.borrow().done {
            let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if res.0 <= 0 {
                break;
            }
            let _ = unsafe { TranslateMessage(&msg) };
            unsafe { DispatchMessageW(&msg) };
        }

        let chosen = state.borrow().selected;
        let _ = unsafe { DestroyWindow(popup) };
        chosen
    }
}

pub fn monitor_work_area(parent: HWND) -> RECT {
    let monitor = unsafe { MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        info.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        }
    }
}

/// Computes right-aligned popup card position below `anchor`, clamped inside `work`.
pub fn compute_popup_position(
    anchor: RECT,
    card_w: i32,
    card_h: i32,
    work: RECT,
    dpi: u32,
) -> (i32, i32) {
    let margin = scale(8, dpi);
    let gap = scale(4, dpi);

    let min_x = work.left + margin;
    let max_x = (work.right - card_w - margin).max(min_x);
    let x = (anchor.right - card_w).clamp(min_x, max_x);

    let mut y = anchor.bottom + gap;
    if y + card_h > work.bottom - margin {
        let above = anchor.top - card_h - gap;
        if above >= work.top + margin {
            y = above;
        }
    }
    let min_y = work.top + margin;
    let max_y = (work.bottom - card_h - margin).max(min_y);
    y = y.clamp(min_y, max_y);

    (x, y)
}

fn scale(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32) / 96
}

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<PopupState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<PopupState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) == WA_INACTIVE as usize {
                if let Some(state) = get_state(hwnd) {
                    state.borrow_mut().done = true;
                }
            }
            return LRESULT(0);
        }
        WM_KILLFOCUS => {
            if let Some(state) = get_state(hwnd) {
                state.borrow_mut().done = true;
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if let Some(state) = get_state(hwnd) {
                let vk = wparam.0 as u16;
                if vk == VK_ESCAPE.0 {
                    let mut s = state.borrow_mut();
                    s.selected = None;
                    s.done = true;
                    return LRESULT(0);
                }
                if vk == VK_DOWN.0 {
                    {
                        let mut s = state.borrow_mut();
                        let len = s.rows.len();
                        if len > 0 {
                            s.hovered = Some(match s.hovered {
                                None => 0,
                                Some(i) => (i + 1) % len,
                            });
                        }
                    }
                    unsafe { SetTimer(Some(hwnd), TIMER_HOVER_ANIM, HOVER_FRAME_MS, None) };
                    return LRESULT(0);
                }
                if vk == VK_UP.0 {
                    {
                        let mut s = state.borrow_mut();
                        let len = s.rows.len();
                        if len > 0 {
                            s.hovered = Some(match s.hovered {
                                None => len - 1,
                                Some(i) => (i + len - 1) % len,
                            });
                        }
                    }
                    unsafe { SetTimer(Some(hwnd), TIMER_HOVER_ANIM, HOVER_FRAME_MS, None) };
                    return LRESULT(0);
                }
                if vk == VK_RETURN.0 {
                    let mut s = state.borrow_mut();
                    if let Some(idx) = s.hovered {
                        s.selected = Some(s.rows[idx].id);
                        s.done = true;
                    }
                    return LRESULT(0);
                }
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
                    unsafe { SetTimer(Some(hwnd), TIMER_HOVER_ANIM, HOVER_FRAME_MS, None) };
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
                unsafe { SetTimer(Some(hwnd), TIMER_HOVER_ANIM, HOVER_FRAME_MS, None) };
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            if wparam.0 == TIMER_HOVER_ANIM {
                if let Some(state) = get_state(hwnd) {
                    let keep_going = state.borrow_mut().step_animation();
                    state.borrow().render();
                    if !keep_going {
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_HOVER_ANIM) };
                    }
                }
                return LRESULT(0);
            }
        }
        WM_LBUTTONDOWN => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let hit = state.borrow().hit_test(x, y);
                if let Some(idx) = hit {
                    let mut s = state.borrow_mut();
                    s.hovered = Some(idx);
                    s.hover_alpha[idx] = 1.0;
                    s.render();
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut s = state.borrow_mut();
                if let Some(idx) = s.hit_test(x, y) {
                    s.selected = Some(s.rows[idx].id);
                }
                s.done = true;
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_HOVER_ANIM) };
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<PopupState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_popup_to_monitor_work_area() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        let near_right_bottom = RECT {
            left: 1240,
            top: 690,
            right: 1276,
            bottom: 718,
        };
        let (x, y) = compute_popup_position(near_right_bottom, 224, 185, work, 96);
        assert!(x >= work.left + 8 && x + 224 <= work.right - 8);
        assert!(y >= work.top + 8 && y + 185 <= work.bottom - 8);
        assert!(y < near_right_bottom.top);
    }
}
