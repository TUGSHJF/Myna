use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Once;

use shipup::UpdateEvent;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EndPaint, InvalidateRect, ScreenToClient, SelectObject, HDC, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, LoadCursorW, PostMessageW, RegisterClassExW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage, GWLP_USERDATA, HTCAPTION,
    HTCLIENT, IDC_ARROW, MSG, SW_SHOW, WM_APP, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WNDCLASSEXW, WS_CLIPCHILDREN,
    WS_POPUP,
};

use crate::ui::apply_owner_window_icons;
use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::popup_menu::monitor_work_area;
use crate::ui::theme::{apply_title_bar_dark_mode, apply_window_dwm_frame, EffectiveTheme};
use crate::ui::theme_palette::{palette_for, scale_alpha};
use crate::ui::window_dpi;
use crate::updater::AvailableUpdate;
use crate::util::to_wide;

const WM_APP_DL_PROGRESS: u32 = WM_APP + 50;
const WM_APP_DL_SUCCESS: u32 = WM_APP + 51;
const WM_APP_DL_ERROR: u32 = WM_APP + 52;

const STAGE_DOWNLOADING: isize = 0;
const STAGE_VERIFYING: isize = 1;
const STAGE_INSTALLING: isize = 2;

static REGISTER_UPDATE_DLG_CLASS: Once = Once::new();

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UpdateDialogAction {
    Restart,
    Later,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitTarget {
    Close,
    LaterBtn,
    UpdateBtn,
}

struct DialogLayout {
    width: i32,
    height: i32,
    header_h: i32,
    close_rect: [f32; 4],
    headline_rect: [f32; 4],
    subline_rect: [f32; 4],
    notes_rect: Option<[f32; 4]>,
    progress_rect: [f32; 4],
    status_rect: [f32; 4],
    later_rect: [f32; 4],
    update_rect: [f32; 4],
}

struct UpdateDialogState {
    dlg: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    update: AvailableUpdate,
    layout: DialogLayout,
    hovered: Option<HitTarget>,
    pressed: Option<HitTarget>,
    tracking_mouse: bool,
    busy: bool,
    progress_pct: Option<u32>,
    status_text: Option<String>,
    error_text: Option<String>,
    action: UpdateDialogAction,
    done: bool,
}

impl UpdateDialogState {
    fn hit_test(&self, x: f32, y: f32) -> Option<HitTarget> {
        if point_in_rect(x, y, self.layout.close_rect) {
            return Some(HitTarget::Close);
        }
        if point_in_rect(x, y, self.layout.later_rect) {
            return Some(HitTarget::LaterBtn);
        }
        if point_in_rect(x, y, self.layout.update_rect) {
            return Some(HitTarget::UpdateBtn);
        }
        None
    }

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
        let margin = 16.0 * dpi_scale;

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

        // Header
        canvas.draw_text_styled(
            "Update Available",
            [
                margin,
                0.0,
                self.layout.close_rect[0] - margin - 8.0 * dpi_scale,
                self.layout.header_h as f32,
            ],
            16.0 * dpi_scale,
            palette.address_text,
            true,
            false,
        );

        let close_hov = !self.busy && self.hovered == Some(HitTarget::Close);
        let close_press = !self.busy && self.pressed == Some(HitTarget::Close) && close_hov;
        let [cx, cy, cw, ch] = self.layout.close_rect;
        if close_press {
            canvas.rounded_rect_fill(self.layout.close_rect, cw * 0.5, &[0xCCFF_4DA6]);
        } else if close_hov {
            canvas.rounded_rect_fill(self.layout.close_rect, cw * 0.5, &[palette.win_close_hover]);
        }
        let x_size = 11.0 * dpi_scale;
        let close_fg = if close_hov {
            palette.icon_on_accent
        } else if self.busy {
            palette.icon_disabled
        } else {
            palette.text_muted
        };
        canvas.draw_glyph(
            Glyph::Close,
            cx + (cw - x_size) * 0.5,
            cy + (ch - x_size) * 0.5,
            x_size,
            close_fg,
        );

        // Version summary
        canvas.draw_text_styled(
            &format!("Myna {} is available.", self.update.info.version),
            self.layout.headline_rect,
            15.0 * dpi_scale,
            palette.address_text,
            true,
            false,
        );
        canvas.draw_text(
            &format!("You have {}.", self.update.info.current_version),
            self.layout.subline_rect,
            12.5 * dpi_scale,
            palette.text_muted,
        );

        // Release notes card
        if let (Some(notes_rect), Some(notes)) =
            (self.layout.notes_rect, self.update.info.notes.as_deref())
        {
            canvas.rounded_rect_fill(notes_rect, 10.0 * dpi_scale, &[palette.tab_inactive]);
            canvas.rounded_rect_stroke(
                notes_rect,
                10.0 * dpi_scale,
                palette.pill_border,
                1.0 * dpi_scale,
            );
            let pad = 10.0 * dpi_scale;
            canvas.draw_text(
                notes,
                [
                    notes_rect[0] + pad,
                    notes_rect[1] + 8.0 * dpi_scale,
                    (notes_rect[2] - pad * 2.0).max(40.0),
                    (notes_rect[3] - 16.0 * dpi_scale).max(20.0),
                ],
                12.0 * dpi_scale,
                palette.address_text,
            );
        }

        // Progress bar (visible while downloading/installing)
        if self.busy || self.progress_pct.is_some() {
            let [px, py, pw, ph] = self.layout.progress_rect;
            let track_r = ph * 0.5;
            canvas.rounded_rect_fill(self.layout.progress_rect, track_r, &[palette.address_bg]);
            canvas.rounded_rect_stroke(
                self.layout.progress_rect,
                track_r,
                palette.pill_border,
                1.0 * dpi_scale,
            );
            let pct = self.progress_pct.unwrap_or(100).min(100) as f32;
            let fill_w = ((pw * (pct / 100.0)).max(ph)).min(pw);
            canvas.rounded_rect_fill([px, py, fill_w, ph], track_r, &palette.accent_gradient);
        }

        if let Some(err) = self.error_text.as_deref() {
            canvas.draw_text(err, self.layout.status_rect, 11.5 * dpi_scale, 0xFFFF_4DA6);
        } else if let Some(status) = self.status_text.as_deref() {
            canvas.draw_text(
                status,
                self.layout.status_rect,
                12.0 * dpi_scale,
                palette.text_muted,
            );
        }

        // Footer buttons
        let btn_radius = self.layout.later_rect[3] * 0.5;
        let later_hov = !self.busy && self.hovered == Some(HitTarget::LaterBtn);
        let later_press = !self.busy && self.pressed == Some(HitTarget::LaterBtn) && later_hov;
        if later_press {
            canvas.rounded_rect_fill(self.layout.later_rect, btn_radius, &[palette.btn_pressed]);
        } else if later_hov {
            canvas.rounded_rect_fill(self.layout.later_rect, btn_radius, &[palette.tab_hover]);
        }
        canvas.rounded_rect_stroke(
            self.layout.later_rect,
            btn_radius,
            palette.pill_border,
            1.0 * dpi_scale,
        );
        canvas.draw_text_styled(
            "Later",
            self.layout.later_rect,
            13.0 * dpi_scale,
            if self.busy {
                palette.icon_disabled
            } else if later_hov {
                palette.address_text
            } else {
                palette.text_muted
            },
            false,
            true,
        );

        let update_label = if self.busy {
            "Updating..."
        } else if self.error_text.is_some() {
            "Retry"
        } else {
            "Update Now"
        };
        let [ux, uy, uw, uh] = self.layout.update_rect;
        let update_hov = !self.busy && self.hovered == Some(HitTarget::UpdateBtn);
        let update_press = !self.busy && self.pressed == Some(HitTarget::UpdateBtn) && update_hov;
        let grad = if self.busy {
            [
                scale_alpha(palette.accent_gradient[0], 0.55),
                scale_alpha(palette.accent_gradient[1], 0.55),
                scale_alpha(palette.accent_gradient[2], 0.55),
            ]
        } else {
            palette.accent_gradient
        };
        canvas.rounded_rect_fill(self.layout.update_rect, btn_radius, &grad);
        if update_press {
            canvas.rounded_rect_fill(self.layout.update_rect, btn_radius, &[palette.btn_pressed]);
        } else if update_hov {
            canvas.rounded_rect_fill(self.layout.update_rect, btn_radius, &[0x30FF_FFFF]);
            canvas.rounded_rect_stroke(
                [ux + 1.0, uy + 1.0, uw - 2.0, uh - 2.0],
                btn_radius - 1.0,
                0xCCFF_FFFF,
                1.25 * dpi_scale,
            );
        }
        canvas.draw_text_styled(
            update_label,
            self.layout.update_rect,
            13.0 * dpi_scale,
            palette.icon_on_accent,
            true,
            true,
        );
    }
}

/// Shows the Candy modal "Update Available" dialog and returns whether to restart immediately.
pub fn show_update_dialog(
    owner: HWND,
    update: &AvailableUpdate,
    effective: EffectiveTheme,
) -> UpdateDialogAction {
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        return UpdateDialogAction::Later;
    };

    let class_name = w!("MynaUpdateDialog");
    REGISTER_UPDATE_DLG_CLASS.call_once(|| {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(update_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc) };
    });

    let dpi = window_dpi(owner);
    let has_notes = update.info.notes.is_some();
    let layout = compute_layout(dpi, has_notes);

    let mut owner_rect = RECT::default();
    let _ = unsafe { GetWindowRect(owner, &mut owner_rect) };
    let work = monitor_work_area(owner);
    let (x, y) = center_on_owner(owner_rect, layout.width, layout.height, work, dpi);

    let title = to_wide("Update Available");
    let Ok(dlg) = (unsafe {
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
    }) else {
        return UpdateDialogAction::Later;
    };

    apply_title_bar_dark_mode(dlg, effective.is_dark());
    apply_window_dwm_frame(dlg, true);
    apply_owner_window_icons(owner, dlg);

    let state = Rc::new(RefCell::new(UpdateDialogState {
        dlg,
        effective,
        dpi,
        update: update.clone(),
        layout,
        hovered: None,
        pressed: None,
        tracking_mouse: false,
        busy: false,
        progress_pct: None,
        status_text: None,
        error_text: None,
        action: UpdateDialogAction::Later,
        done: false,
    }));
    let ptr = Box::into_raw(Box::new(Rc::clone(&state)));
    unsafe { SetWindowLongPtrW(dlg, GWLP_USERDATA, ptr as isize) };

    let _ = unsafe { EnableWindow(owner, false) };
    let _ = unsafe { ShowWindow(dlg, SW_SHOW) };
    let _ = unsafe { SetForegroundWindow(dlg) };
    let _ = unsafe { SetFocus(Some(dlg)) };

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
    let _ = unsafe { EnableWindow(owner, true) };
    let _ = unsafe { SetForegroundWindow(owner) };
    let _ = unsafe { DestroyWindow(dlg) };
    action
}

fn start_update_worker(state: &Rc<RefCell<UpdateDialogState>>) {
    let (dlg, update) = {
        let mut s = state.borrow_mut();
        if s.busy {
            return;
        }
        s.busy = true;
        s.error_text = None;
        s.progress_pct = Some(0);
        s.status_text = Some("Downloading... 0%".to_string());
        (s.dlg, s.update.clone())
    };
    let _ = unsafe { InvalidateRect(Some(dlg), None, false) };

    let raw_hwnd = dlg.0 as usize;
    std::thread::spawn(move || {
        let target = HWND(raw_hwnd as *mut core::ffi::c_void);
        let dl_res = update.download_with_progress(|ev| match ev {
            UpdateEvent::DownloadStarted { .. } => {
                let _ = unsafe {
                    PostMessageW(
                        Some(target),
                        WM_APP_DL_PROGRESS,
                        WPARAM(0),
                        LPARAM(STAGE_DOWNLOADING),
                    )
                };
            }
            UpdateEvent::DownloadProgress { percent, .. } => {
                let pct = percent.map(|p| p.round().clamp(0.0, 100.0) as usize);
                let _ = unsafe {
                    PostMessageW(
                        Some(target),
                        WM_APP_DL_PROGRESS,
                        WPARAM(pct.unwrap_or(usize::MAX)),
                        LPARAM(STAGE_DOWNLOADING),
                    )
                };
            }
            UpdateEvent::VerifyingChecksum | UpdateEvent::VerifyingSignature => {
                let _ = unsafe {
                    PostMessageW(
                        Some(target),
                        WM_APP_DL_PROGRESS,
                        WPARAM(100),
                        LPARAM(STAGE_VERIFYING),
                    )
                };
            }
            _ => {}
        });

        let downloaded = match dl_res {
            Ok(d) => d,
            Err(err) => {
                let boxed = Box::into_raw(Box::new(format!("{err}"))) as isize;
                let _ = unsafe {
                    PostMessageW(Some(target), WM_APP_DL_ERROR, WPARAM(0), LPARAM(boxed))
                };
                return;
            }
        };

        let _ = unsafe {
            PostMessageW(
                Some(target),
                WM_APP_DL_PROGRESS,
                WPARAM(100),
                LPARAM(STAGE_INSTALLING),
            )
        };
        if let Err(err) = AvailableUpdate::install_with_progress(&downloaded, |_| {}) {
            let boxed = Box::into_raw(Box::new(format!("{err}"))) as isize;
            let _ =
                unsafe { PostMessageW(Some(target), WM_APP_DL_ERROR, WPARAM(0), LPARAM(boxed)) };
            return;
        }

        let _ = unsafe { PostMessageW(Some(target), WM_APP_DL_SUCCESS, WPARAM(0), LPARAM(0)) };
    });
}

fn compute_layout(dpi: u32, has_notes: bool) -> DialogLayout {
    let width = scale(440, dpi);
    let height = if has_notes {
        scale(308, dpi)
    } else {
        scale(236, dpi)
    };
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

    let mut y = header_h as f32 + scale(8, dpi) as f32;
    let headline_rect = [margin, y, content_w, scale(22, dpi) as f32];
    y += scale(24, dpi) as f32;
    let subline_rect = [margin, y, content_w, scale(18, dpi) as f32];
    y += scale(24, dpi) as f32;

    let notes_rect = if has_notes {
        let r = [margin, y, content_w, scale(72, dpi) as f32];
        y += scale(82, dpi) as f32;
        Some(r)
    } else {
        None
    };

    let progress_rect = [margin, y, content_w, scale(10, dpi) as f32];
    y += scale(14, dpi) as f32;
    let status_rect = [margin, y, content_w, scale(32, dpi) as f32];

    let footer_h = scale(56, dpi) as f32;
    let btn_h = scale(36, dpi) as f32;
    let later_w = scale(90, dpi) as f32;
    let update_w = scale(122, dpi) as f32;
    let gap = scale(10, dpi) as f32;
    let btn_y = height as f32 - footer_h + (footer_h - btn_h) * 0.5 - scale(2, dpi) as f32;
    let update_x = width as f32 - margin - update_w;
    let later_x = update_x - gap - later_w;

    DialogLayout {
        width,
        height,
        header_h,
        close_rect,
        headline_rect,
        subline_rect,
        notes_rect,
        progress_rect,
        status_rect,
        later_rect: [later_x, btn_y, later_w, btn_h],
        update_rect: [update_x, btn_y, update_w, btn_h],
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

fn point_in_rect(x: f32, y: f32, rect: [f32; 4]) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

fn scale(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32) / 96
}

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<UpdateDialogState>>> {
    let ptr =
        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<UpdateDialogState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn update_wnd_proc(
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
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                if let Some(state) = get_state(hwnd) {
                    let mut s = state.borrow_mut();
                    if !s.busy {
                        s.done = true;
                    }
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
                let mut s = state.borrow_mut();
                if !s.busy {
                    let hit = s.hit_test(x, y);
                    s.pressed = hit;
                    if hit.is_some() {
                        unsafe { SetCapture(hwnd) };
                        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                    }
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
                        (Some(a), Some(b)) if a == b && !s.busy => Some(a),
                        _ => None,
                    }
                };
                let _ = unsafe { ReleaseCapture() };
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };

                if let Some(target) = fire {
                    match target {
                        HitTarget::Close | HitTarget::LaterBtn => state.borrow_mut().done = true,
                        HitTarget::UpdateBtn => start_update_worker(&state),
                    }
                }
            }
            return LRESULT(0);
        }
        WM_APP_DL_PROGRESS => {
            if let Some(state) = get_state(hwnd) {
                {
                    let mut s = state.borrow_mut();
                    match lparam.0 {
                        STAGE_DOWNLOADING => {
                            if wparam.0 == usize::MAX {
                                s.progress_pct = Some(50);
                                s.status_text = Some("Downloading...".to_string());
                            } else {
                                let pct = wparam.0.min(100) as u32;
                                s.progress_pct = Some(pct);
                                s.status_text = Some(format!("Downloading... {pct}%"));
                            }
                        }
                        STAGE_VERIFYING => {
                            s.progress_pct = Some(100);
                            s.status_text = Some("Verifying download...".to_string());
                        }
                        STAGE_INSTALLING => {
                            s.progress_pct = Some(100);
                            s.status_text = Some("Installing...".to_string());
                        }
                        _ => {}
                    }
                }
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            return LRESULT(0);
        }
        WM_APP_DL_SUCCESS => {
            if let Some(state) = get_state(hwnd) {
                let mut s = state.borrow_mut();
                s.busy = false;
                s.action = UpdateDialogAction::Restart;
                s.done = true;
            }
            return LRESULT(0);
        }
        WM_APP_DL_ERROR => {
            let err_msg = if lparam.0 != 0 {
                *unsafe { Box::from_raw(lparam.0 as *mut String) }
            } else {
                "Update failed".to_string()
            };
            if let Some(state) = get_state(hwnd) {
                {
                    let mut s = state.borrow_mut();
                    s.busy = false;
                    s.progress_pct = None;
                    s.status_text = None;
                    s.error_text = Some(err_msg);
                }
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            if let Some(state) = get_state(hwnd) {
                let mut s = state.borrow_mut();
                if !s.busy {
                    s.done = true;
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<UpdateDialogState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
