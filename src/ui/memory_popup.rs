use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, UpdateLayeredWindow, GWLP_USERDATA, IDC_ARROW, MSG, SW_SHOW,
    SW_SHOWNORMAL, ULW_ALPHA, WA_INACTIVE, WM_ACTIVATE, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::memory::{bytes_to_mb, MemorySnapshot};
use crate::ui::draw::GraphicsCanvas;
use crate::ui::popup_menu::{compute_popup_position, monitor_work_area};
use crate::ui::theme::EffectiveTheme;
use crate::ui::theme_palette::{palette_for, scale_alpha};

static REGISTER_MEMORY_POPUP_CLASS: Once = Once::new();

#[derive(Clone)]
pub struct MemoryTabInfo {
    pub title: String,
    pub is_active: bool,
    pub is_discarded: bool,
}

#[derive(Clone, Copy)]
pub struct MemorySaverPopupStatus {
    pub enabled: bool,
    pub can_discard_now: bool,
    pub limit_enabled: bool,
    pub limit_mb: u32,
    pub over_limit: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MemoryPopupAction {
    DiscardInactiveNow,
    OpenedTaskManager,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnHit {
    DiscardNow,
    TaskMgr,
}

struct MemoryPopupState {
    hwnd: HWND,
    owner: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    snapshot: MemorySnapshot,
    tabs: Vec<MemoryTabInfo>,
    memory_saver_enabled: bool,
    can_discard_now: bool,
    limit_enabled: bool,
    limit_mb: u32,
    over_limit: bool,
    first_visible_tab: usize,
    visible_tab_capacity: usize,
    card_w: i32,
    card_h: i32,
    shadow: i32,
    total_w: i32,
    total_h: i32,
    screen_x: i32,
    screen_y: i32,
    discard_rect: [f32; 4],
    taskmgr_rect: [f32; 4],
    hovered: Option<BtnHit>,
    pressed: Option<BtnHit>,
    tracking_mouse: bool,
    action: Option<MemoryPopupAction>,
    done: bool,
}

impl MemoryPopupState {
    fn render_layered(&self) {
        if self.hwnd.0.is_null() || self.total_w <= 0 || self.total_h <= 0 {
            return;
        }

        let screen_dc = unsafe { GetDC(None) };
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
            bmiColors: [Default::default()],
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
        let s = (self.dpi as f32 / 96.0).max(1.0);
        let cx = self.shadow as f32;
        let cy = self.shadow as f32;
        let cw = self.card_w as f32;
        let ch = self.card_h as f32;
        let radius = 12.0 * s;

        canvas.rounded_rect_fill(
            [cx - 3.0 * s, cy - 1.0 * s, cw + 6.0 * s, ch + 6.0 * s],
            radius + 3.0,
            &[0x1200_0000],
        );
        canvas.rounded_rect_fill(
            [cx - 1.5 * s, cy, cw + 3.0 * s, ch + 3.0 * s],
            radius + 1.5,
            &[0x1E00_0000],
        );
        canvas.rounded_rect_fill([cx + 1.0, cy + 1.0, cw, ch], radius, &[0x2800_0000]);

        let card_rect = [cx, cy, cw, ch];
        canvas.rounded_rect_fill_vertical(card_rect, radius, &palette.popup_gradient);
        canvas.rounded_rect_stroke(card_rect, radius, palette.popup_border, 1.0 * s);

        let pad = 12.0 * s;
        let mut y = cy + 10.0 * s;

        if self.over_limit {
            let banner_h = 28.0 * s;
            let banner_rect = [cx + pad, y, cw - pad * 2.0, banner_h];
            canvas.rounded_rect_fill(banner_rect, 8.0 * s, &[palette.warn_banner_bg]);
            canvas.rounded_rect_stroke(banner_rect, 8.0 * s, palette.warn_banner_border, 1.0 * s);
            canvas.draw_text_styled(
                &format!(
                    "\u{26A0} Over memory limit ({} / {} MB)",
                    self.snapshot.total_mb(),
                    self.limit_mb
                ),
                banner_rect,
                9.5 * s,
                palette.warn_text,
                true,
                true,
            );
            y += banner_h + 8.0 * s;
        }

        let header_h = 24.0 * s;

        canvas.draw_text_styled(
            "Memory Usage",
            [cx + pad, y, cw - pad * 2.0, header_h],
            12.0 * s,
            palette.popup_text,
            true,
            false,
        );
        let total_badge = format!("{} MB", self.snapshot.total_mb());
        let badge_w = 72.0 * s;
        let badge_rect = [cx + cw - pad - badge_w, y + 1.0 * s, badge_w, 22.0 * s];
        let badge_gradient = if self.over_limit {
            &palette.warn_gradient
        } else {
            &palette.accent_gradient
        };
        canvas.rounded_rect_fill(badge_rect, 11.0 * s, badge_gradient);
        canvas.draw_text_styled(
            &total_badge,
            badge_rect,
            10.5 * s,
            palette.icon_on_accent,
            true,
            true,
        );

        y += header_h + 2.0 * s;
        let sleeping_count = self.tabs.iter().filter(|t| t.is_discarded).count();
        let saver_subtitle = if self.memory_saver_enabled {
            let suffix = if sleeping_count == 1 { "tab" } else { "tabs" };
            format!("Memory Saver: ON · {sleeping_count} {suffix} sleeping")
        } else {
            "Memory Saver: OFF".to_string()
        };
        canvas.draw_text_styled(
            &saver_subtitle,
            [cx + pad, y, cw - pad * 2.0, 16.0 * s],
            9.5 * s,
            palette.text_muted,
            false,
            false,
        );

        if self.limit_enabled {
            y += 17.0 * s;
            let limit_line = format!("Limit: {} MB (enabled)", self.limit_mb);
            canvas.draw_text_styled(
                &limit_line,
                [cx + pad, y, cw - pad * 2.0, 16.0 * s],
                9.5 * s,
                if self.over_limit {
                    palette.warn_text
                } else {
                    palette.text_muted
                },
                self.over_limit,
                false,
            );
        }

        y += 20.0 * s;
        canvas.draw_line(cx + pad, y, cx + cw - pad, y, palette.popup_divider, 1.0);
        y += 8.0 * s;

        let active_tab_count = self.tabs.iter().filter(|t| !t.is_discarded).count().max(1);
        let base_mb = self.snapshot.main_mb() + self.snapshot.host_mb();
        let per_tab_bytes = self.snapshot.webview_other_bytes / (active_tab_count as u64);
        let per_tab_mb = bytes_to_mb(per_tab_bytes);

        let row_h = 22.0 * s;
        let val_w = 72.0 * s;
        let label_w = cw - pad * 2.0 - val_w;
        let rows = [
            (
                "Chromium base (browser + GPU)",
                format!("~{base_mb} MB"),
                false,
            ),
            ("Per tab (estimated)", format!("~{per_tab_mb} MB"), false),
            (
                "Renderers & children",
                format!(
                    "{} MB ({})",
                    self.snapshot.renderer_mb(),
                    self.snapshot.child_count()
                ),
                false,
            ),
            ("Total", format!("{} MB", self.snapshot.total_mb()), true),
        ];

        for (label, val, bold) in rows {
            canvas.draw_text_styled(
                label,
                [cx + pad, y, label_w, row_h],
                10.0 * s,
                if bold {
                    palette.popup_text
                } else {
                    palette.text_muted
                },
                bold,
                false,
            );
            canvas.draw_text_styled(
                &val,
                [cx + cw - pad - val_w, y, val_w, row_h],
                10.0 * s,
                palette.popup_text,
                bold,
                false,
            );
            y += row_h + 2.0 * s;
        }

        if !self.tabs.is_empty() {
            y += 4.0 * s;
            canvas.draw_line(cx + pad, y, cx + cw - pad, y, palette.popup_divider, 1.0);
            y += 6.0 * s;
            canvas.draw_text_styled(
                &format!("Open Tabs ({})", self.tabs.len()),
                [cx + pad, y, cw - pad * 2.0, 18.0 * s],
                9.5 * s,
                palette.text_muted,
                true,
                false,
            );
            y += 20.0 * s;

            let end = (self.first_visible_tab + self.visible_tab_capacity).min(self.tabs.len());
            for tab in &self.tabs[self.first_visible_tab..end] {
                let prefix = if tab.is_active {
                    "• "
                } else if tab.is_discarded {
                    "☽ "
                } else {
                    ""
                };
                let title = format!("{prefix}{}", tab.title.trim());
                let cost = if tab.is_discarded {
                    "Sleeping".to_string()
                } else {
                    format!("~{per_tab_mb} MB")
                };
                canvas.draw_text_styled(
                    &title,
                    [cx + pad, y, cw - pad * 2.0 - 62.0 * s, row_h],
                    10.0 * s,
                    if tab.is_active {
                        palette.popup_text
                    } else if tab.is_discarded {
                        scale_alpha(palette.text_muted, 0.72)
                    } else {
                        palette.text_muted
                    },
                    tab.is_active,
                    false,
                );
                canvas.draw_text_styled(
                    &cost,
                    [cx + cw - pad - 60.0 * s, y, 60.0 * s, row_h],
                    9.5 * s,
                    palette.text_muted,
                    false,
                    false,
                );
                y += row_h;
            }
        }

        // Action buttons: [Discard inactive tabs now] and [Open Task Manager]
        self.paint_button(
            canvas,
            self.discard_rect,
            "Discard inactive tabs now",
            BtnHit::DiscardNow,
            true,
            self.can_discard_now,
            s,
        );
        self.paint_button(
            canvas,
            self.taskmgr_rect,
            "Open Task Manager",
            BtnHit::TaskMgr,
            false,
            true,
            s,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_button(
        &self,
        canvas: &GraphicsCanvas,
        rect: [f32; 4],
        label: &str,
        id: BtnHit,
        is_accent: bool,
        enabled: bool,
        s: f32,
    ) {
        let palette = palette_for(self.effective);
        let radius = rect[3] * 0.5;
        let hovered = enabled && self.hovered == Some(id);
        let pressed = enabled && self.pressed == Some(id) && hovered;

        if !enabled {
            canvas.rounded_rect_fill(rect, radius, &[scale_alpha(palette.pill_bg, 0.45)]);
            canvas.rounded_rect_stroke(
                rect,
                radius,
                scale_alpha(palette.popup_border, 0.45),
                1.0 * s,
            );
            canvas.draw_text_styled(
                label,
                rect,
                10.0 * s,
                scale_alpha(palette.text_muted, 0.65),
                true,
                true,
            );
            return;
        }

        if pressed {
            canvas.rounded_rect_fill(rect, radius, &[palette.btn_pressed]);
        } else if is_accent || hovered {
            canvas.rounded_rect_fill(rect, radius, &palette.accent_gradient);
            if hovered {
                canvas.rounded_rect_stroke(
                    rect,
                    radius,
                    scale_alpha(palette.hover_glow, 0.9),
                    1.25 * s,
                );
            }
        } else {
            canvas.rounded_rect_fill(rect, radius, &[palette.pill_bg]);
            canvas.rounded_rect_stroke(rect, radius, palette.popup_border, 1.0 * s);
        }

        let fg = if is_accent || hovered {
            palette.icon_on_accent
        } else {
            palette.popup_text
        };
        canvas.draw_text_styled(label, rect, 10.0 * s, fg, true, true);
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<BtnHit> {
        if self.can_discard_now && point_in(x, y, self.discard_rect) {
            return Some(BtnHit::DiscardNow);
        }
        if point_in(x, y, self.taskmgr_rect) {
            return Some(BtnHit::TaskMgr);
        }
        None
    }
}

pub struct MemoryPopup;

impl MemoryPopup {
    pub fn show(
        parent: HWND,
        anchor_rect: RECT,
        snapshot: &MemorySnapshot,
        tabs: &[MemoryTabInfo],
        saver_status: MemorySaverPopupStatus,
        effective: EffectiveTheme,
        dpi: u32,
    ) -> Option<MemoryPopupAction> {
        let hinstance = unsafe { GetModuleHandleW(None) }.ok()?;

        let class_name = w!("MynaMemoryPopup");
        REGISTER_MEMORY_POPUP_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(memory_popup_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        });

        let visible_cap = 5usize;
        let shown_tabs = tabs.len().min(visible_cap) as i32;
        let card_w = scale(288, dpi);
        let tabs_block_h = if tabs.is_empty() {
            0
        } else {
            scale(30, dpi) + shown_tabs * scale(22, dpi)
        };
        let footer_h = scale(82, dpi);
        let banner_h = if saver_status.over_limit {
            scale(36, dpi)
        } else {
            0
        };
        let limit_h = if saver_status.limit_enabled {
            scale(17, dpi)
        } else {
            0
        };
        let card_h = scale(168, dpi) + tabs_block_h + footer_h + banner_h + limit_h;
        let shadow = scale(8, dpi);

        let work = monitor_work_area(parent);
        let (card_x, card_y) = compute_popup_position(anchor_rect, card_w, card_h, work, dpi);
        let screen_x = card_x - shadow;
        let screen_y = card_y - shadow;
        let total_w = card_w + shadow * 2;
        let total_h = card_h + shadow * 2;

        let Ok(popup) = (unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class_name,
                w!(""),
                WS_POPUP,
                screen_x,
                screen_y,
                total_w,
                total_h,
                Some(parent),
                None,
                Some(hinstance.into()),
                None,
            )
        }) else {
            return None;
        };

        let btn_h = scale(30, dpi) as f32;
        let btn_gap = scale(8, dpi) as f32;
        let pad = scale(12, dpi) as f32;
        let taskmgr_y = shadow as f32 + card_h as f32 - btn_h - scale(10, dpi) as f32;
        let discard_y = taskmgr_y - btn_gap - btn_h;
        let btn_w = card_w as f32 - pad * 2.0;

        let state = Rc::new(RefCell::new(MemoryPopupState {
            hwnd: popup,
            owner: parent,
            effective,
            dpi,
            snapshot: snapshot.clone(),
            tabs: tabs.to_vec(),
            memory_saver_enabled: saver_status.enabled,
            can_discard_now: saver_status.can_discard_now,
            limit_enabled: saver_status.limit_enabled,
            limit_mb: saver_status.limit_mb,
            over_limit: saver_status.over_limit,
            first_visible_tab: 0,
            visible_tab_capacity: visible_cap,
            card_w,
            card_h,
            shadow,
            total_w,
            total_h,
            screen_x,
            screen_y,
            discard_rect: [shadow as f32 + pad, discard_y, btn_w, btn_h],
            taskmgr_rect: [shadow as f32 + pad, taskmgr_y, btn_w, btn_h],
            hovered: None,
            pressed: None,
            tracking_mouse: false,
            action: None,
            done: false,
        }));

        let ptr = Box::into_raw(Box::new(Rc::clone(&state)));
        unsafe { SetWindowLongPtrW(popup, GWLP_USERDATA, ptr as isize) };

        state.borrow().render_layered();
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

        let action = state.borrow().action;
        let _ = unsafe { DestroyWindow(popup) };
        action
    }
}

fn point_in(x: f32, y: f32, r: [f32; 4]) -> bool {
    x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3]
}

fn scale(px: i32, dpi: u32) -> i32 {
    ((px as f32) * (dpi as f32 / 96.0)).round() as i32
}

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<MemoryPopupState>>> {
    let ptr =
        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<MemoryPopupState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn memory_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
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
            if wparam.0 == usize::from(VK_ESCAPE.0) {
                if let Some(state) = get_state(hwnd) {
                    state.borrow_mut().done = true;
                }
                return LRESULT(0);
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
                    state.borrow().render_layered();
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
                state.borrow().render_layered();
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            if let Some(state) = get_state(hwnd) {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let mut s = state.borrow_mut();
                let max_first = s.tabs.len().saturating_sub(s.visible_tab_capacity);
                if max_first > 0 {
                    if delta < 0 {
                        s.first_visible_tab = (s.first_visible_tab + 1).min(max_first);
                    } else if delta > 0 {
                        s.first_visible_tab = s.first_visible_tab.saturating_sub(1);
                    }
                    s.render_layered();
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut s = state.borrow_mut();
                s.pressed = s.hit_test(x, y);
                s.render_layered();
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let launch_owner = {
                    let mut s = state.borrow_mut();
                    let pressed = s.pressed.take();
                    let hit = s.hit_test(x, y);
                    match (pressed, hit) {
                        (Some(BtnHit::DiscardNow), Some(BtnHit::DiscardNow)) => {
                            s.action = Some(MemoryPopupAction::DiscardInactiveNow);
                            s.done = true;
                            None
                        }
                        (Some(BtnHit::TaskMgr), Some(BtnHit::TaskMgr)) => {
                            s.action = Some(MemoryPopupAction::OpenedTaskManager);
                            s.done = true;
                            Some(s.owner)
                        }
                        _ => None,
                    }
                };
                if let Some(owner) = launch_owner {
                    unsafe {
                        ShellExecuteW(
                            Some(owner),
                            w!("open"),
                            w!("taskmgr.exe"),
                            None,
                            None,
                            SW_SHOWNORMAL,
                        );
                    }
                } else {
                    state.borrow().render_layered();
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<MemoryPopupState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
