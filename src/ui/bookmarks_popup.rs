use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC,
    DeleteObject, EndPaint, GetDC, InvalidateRect, ReleaseDC, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HDC,
    PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, ReleaseCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, RegisterClassExW, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, UpdateLayeredWindow, GWLP_USERDATA, HTCAPTION,
    IDC_ARROW, MSG, SW_SHOW, ULW_ALPHA, WA_INACTIVE, WM_ACTIVATE, WM_ERASEBKGND, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY,
    WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP, WNDCLASSEXW, WS_CLIPCHILDREN, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU,
};

use crate::bookmarks::{remove_bookmark_by_url, save_bookmarks, BookmarkEntry};
use crate::ui::apply_owner_window_icons;
use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::popup_menu::{compute_popup_position, monitor_work_area};
use crate::ui::theme::{apply_rounded_window_corners, apply_title_bar_dark_mode, EffectiveTheme};
use crate::ui::theme_palette::{palette_for, scale_alpha};

static REGISTER_BOOKMARKS_POPUP_CLASS: Once = Once::new();
static REGISTER_BOOKMARKS_DIALOG_CLASS: Once = Once::new();

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookmarksPopupAction {
    OpenUrl(String),
    ToggleCurrent,
    ManageAll,
    ModifiedList,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BmHit {
    ToggleCurrent,
    Manage,
    Row(usize),
    Delete(usize),
}

struct BookmarksPopupState {
    hwnd: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    entries: Vec<BookmarkEntry>,
    current_bookmarked: bool,
    first_idx: usize,
    visible_rows: usize,
    card_w: i32,
    card_h: i32,
    shadow: i32,
    total_w: i32,
    total_h: i32,
    screen_x: i32,
    screen_y: i32,
    toggle_rect: [f32; 4],
    manage_rect: [f32; 4],
    row_rects: Vec<[f32; 4]>,
    del_rects: Vec<[f32; 4]>,
    hovered: Option<BmHit>,
    pressed: Option<BmHit>,
    tracking_mouse: bool,
    action: Option<BookmarksPopupAction>,
    done: bool,
}

impl BookmarksPopupState {
    fn render_layered(&self) {
        if self.hwnd.0.is_null() || self.total_w <= 0 || self.total_h <= 0 {
            return;
        }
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
            unsafe {
                std::ptr::write_bytes(
                    bits as *mut u8,
                    0,
                    (self.total_w * self.total_h * 4) as usize,
                )
            };
            let old = unsafe { SelectObject(mem_dc, dib.into()) };
            if let Some(canvas) = unsafe {
                GraphicsCanvas::from_pargb_bits(self.total_w, self.total_h, bits as *mut u8)
            } {
                self.paint(&canvas);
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
            unsafe { SelectObject(mem_dc, old) };
        }
        let _ = unsafe { DeleteObject(dib.into()) };
        let _ = unsafe { DeleteDC(mem_dc) };
        unsafe { ReleaseDC(None, screen_dc) };
    }

    fn paint(&self, canvas: &GraphicsCanvas) {
        let palette = palette_for(self.effective);
        let s = (self.dpi as f32 / 96.0).max(1.0);
        let cx = self.shadow as f32;
        let cy = self.shadow as f32;
        let cw = self.card_w as f32;
        let ch = self.card_h as f32;
        let radius = 12.0 * s;

        canvas.rounded_rect_fill([cx + 1.0, cy + 1.0, cw, ch], radius, &[0x2800_0000]);
        canvas.rounded_rect_fill_vertical([cx, cy, cw, ch], radius, &palette.popup_gradient);
        canvas.rounded_rect_stroke([cx, cy, cw, ch], radius, palette.popup_border, 1.0 * s);

        let toggle_label = if self.current_bookmarked {
            "\u{2605} Remove bookmark (Ctrl+D)"
        } else {
            "\u{2606} Bookmark this page (Ctrl+D)"
        };
        let t_hover = self.hovered == Some(BmHit::ToggleCurrent);
        if t_hover {
            canvas.rounded_rect_fill(self.toggle_rect, 8.0 * s, &palette.accent_gradient);
        }
        canvas.draw_text_styled(
            toggle_label,
            [
                self.toggle_rect[0] + 10.0 * s,
                self.toggle_rect[1],
                self.toggle_rect[2] - 20.0 * s,
                self.toggle_rect[3],
            ],
            10.5 * s,
            if t_hover {
                palette.popup_hover_text
            } else {
                palette.popup_text
            },
            true,
            false,
        );

        let m_hover = self.hovered == Some(BmHit::Manage);
        if m_hover {
            canvas.rounded_rect_fill(self.manage_rect, 8.0 * s, &palette.accent_gradient);
        }
        canvas.draw_text_styled(
            "Manage bookmarks... (Ctrl+B)",
            [
                self.manage_rect[0] + 10.0 * s,
                self.manage_rect[1],
                self.manage_rect[2] - 20.0 * s,
                self.manage_rect[3],
            ],
            10.5 * s,
            if m_hover {
                palette.popup_hover_text
            } else {
                palette.popup_text
            },
            false,
            false,
        );

        let div_y = self.manage_rect[1] + self.manage_rect[3] + 4.0 * s;
        let pad = 10.0 * s;
        canvas.draw_line(
            cx + pad,
            div_y,
            cx + cw - pad,
            div_y,
            palette.popup_divider,
            1.0,
        );

        if self.entries.is_empty() {
            canvas.draw_text_styled(
                "No bookmarks saved yet",
                [cx + pad, div_y + 10.0 * s, cw - pad * 2.0, 32.0 * s],
                10.0 * s,
                palette.text_muted,
                false,
                true,
            );
            return;
        }

        let end = (self.first_idx + self.visible_rows).min(self.entries.len());
        for (slot, entry) in self.entries[self.first_idx..end].iter().enumerate() {
            let rect = self.row_rects[slot];
            let del = self.del_rects[slot];
            let row_hover =
                self.hovered == Some(BmHit::Row(slot)) || self.hovered == Some(BmHit::Delete(slot));
            if row_hover {
                canvas.rounded_rect_fill(rect, 8.0 * s, &[palette.tab_hover]);
            }
            let text_w = (del[0] - rect[0] - 12.0 * s).max(40.0);
            canvas.draw_text_styled(
                &entry.title,
                [rect[0] + 8.0 * s, rect[1] + 2.0 * s, text_w, 18.0 * s],
                10.5 * s,
                palette.popup_text,
                true,
                false,
            );
            canvas.draw_text_styled(
                &entry.url,
                [rect[0] + 8.0 * s, rect[1] + 20.0 * s, text_w, 16.0 * s],
                9.0 * s,
                palette.text_muted,
                false,
                false,
            );

            let del_hover = self.hovered == Some(BmHit::Delete(slot));
            if del_hover {
                canvas.rounded_rect_fill(del, del[3] * 0.5, &[palette.win_close_hover]);
            }
            let g = 10.0 * s;
            canvas.draw_glyph(
                Glyph::Close,
                del[0] + (del[2] - g) * 0.5,
                del[1] + (del[3] - g) * 0.5,
                g,
                if del_hover {
                    palette.icon_on_accent
                } else {
                    palette.text_muted
                },
            );
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<BmHit> {
        if point_in(x, y, self.toggle_rect) {
            return Some(BmHit::ToggleCurrent);
        }
        if point_in(x, y, self.manage_rect) {
            return Some(BmHit::Manage);
        }
        let shown = self
            .entries
            .len()
            .saturating_sub(self.first_idx)
            .min(self.visible_rows);
        for slot in 0..shown {
            if point_in(x, y, self.del_rects[slot]) {
                return Some(BmHit::Delete(slot));
            }
            if point_in(x, y, self.row_rects[slot]) {
                return Some(BmHit::Row(slot));
            }
        }
        None
    }
}

pub struct BookmarksPopup;

impl BookmarksPopup {
    pub fn show(
        parent: HWND,
        anchor_rect: RECT,
        entries: &mut Vec<BookmarkEntry>,
        current_bookmarked: bool,
        effective: EffectiveTheme,
        dpi: u32,
    ) -> Option<BookmarksPopupAction> {
        let hinstance = unsafe { GetModuleHandleW(None) }.ok()?;
        let class_name = w!("MynaBookmarksPopup");
        REGISTER_BOOKMARKS_POPUP_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(bookmarks_popup_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        });

        let visible_rows = 7usize;
        let top_item_h = scale(34, dpi);
        let row_h = scale(40, dpi);
        let card_w = scale(310, dpi);
        let list_h = if entries.is_empty() {
            scale(44, dpi)
        } else {
            (entries.len().min(visible_rows) as i32) * row_h + scale(6, dpi)
        };
        let card_h = scale(18, dpi) + top_item_h * 2 + scale(10, dpi) + list_h;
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

        let pad = scale(8, dpi) as f32;
        let item_w = card_w as f32 - pad * 2.0;
        let toggle_rect = [
            shadow as f32 + pad,
            shadow as f32 + pad,
            item_w,
            top_item_h as f32,
        ];
        let manage_rect = [
            shadow as f32 + pad,
            shadow as f32 + pad + top_item_h as f32,
            item_w,
            top_item_h as f32,
        ];
        let mut ry = shadow as f32 + pad + top_item_h as f32 * 2.0 + scale(10, dpi) as f32;
        let del_sz = scale(22, dpi) as f32;
        let mut row_rects = Vec::with_capacity(visible_rows);
        let mut del_rects = Vec::with_capacity(visible_rows);
        for _ in 0..visible_rows {
            row_rects.push([shadow as f32 + pad, ry, item_w, row_h as f32 - 2.0]);
            del_rects.push([
                shadow as f32 + card_w as f32 - pad - del_sz - 6.0,
                ry + (row_h as f32 - del_sz) * 0.5,
                del_sz,
                del_sz,
            ]);
            ry += row_h as f32;
        }

        let state = Rc::new(RefCell::new(BookmarksPopupState {
            hwnd: popup,
            effective,
            dpi,
            entries: entries.clone(),
            current_bookmarked,
            first_idx: 0,
            visible_rows,
            card_w,
            card_h,
            shadow,
            total_w,
            total_h,
            screen_x,
            screen_y,
            toggle_rect,
            manage_rect,
            row_rects,
            del_rects,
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
        let updated = state.borrow().entries.clone();
        if updated != *entries {
            *entries = updated;
            let _ = save_bookmarks(entries);
        }
        let action = state.borrow().action.clone();
        let _ = unsafe { DestroyWindow(popup) };
        action
    }
}

fn bm_popup_state(hwnd: HWND) -> Option<Rc<RefCell<BookmarksPopupState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
        as *const Rc<RefCell<BookmarksPopupState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn bookmarks_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_KILLFOCUS => {
            if let Some(s) = bm_popup_state(hwnd) {
                s.borrow_mut().done = true;
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                if let Some(s) = bm_popup_state(hwnd) {
                    s.borrow_mut().done = true;
                }
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                if let Some(s) = bm_popup_state(hwnd) {
                    s.borrow_mut().done = true;
                }
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            if let Some(s) = bm_popup_state(hwnd) {
                let delta = ((wparam.0 >> 16) as i16) as i32;
                let mut st = s.borrow_mut();
                let max_first = st.entries.len().saturating_sub(st.visible_rows);
                if delta < 0 && st.first_idx < max_first {
                    st.first_idx += 1;
                    st.render_layered();
                } else if delta > 0 && st.first_idx > 0 {
                    st.first_idx -= 1;
                    st.render_layered();
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if let Some(s) = bm_popup_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut st = s.borrow_mut();
                if !st.tracking_mouse {
                    st.tracking_mouse = true;
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = unsafe { TrackMouseEvent(&mut tme) };
                }
                let hit = st.hit_test(x, y);
                if st.hovered != hit {
                    st.hovered = hit;
                    st.render_layered();
                }
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            if let Some(s) = bm_popup_state(hwnd) {
                let mut st = s.borrow_mut();
                st.tracking_mouse = false;
                st.hovered = None;
                st.render_layered();
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if let Some(s) = bm_popup_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut st = s.borrow_mut();
                st.pressed = st.hit_test(x, y);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(s) = bm_popup_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut st = s.borrow_mut();
                let up = st.hit_test(x, y);
                let down = st.pressed.take();
                if up == down {
                    match up {
                        Some(BmHit::ToggleCurrent) => {
                            st.action = Some(BookmarksPopupAction::ToggleCurrent);
                            st.done = true;
                        }
                        Some(BmHit::Manage) => {
                            st.action = Some(BookmarksPopupAction::ManageAll);
                            st.done = true;
                        }
                        Some(BmHit::Row(slot)) => {
                            let idx = st.first_idx + slot;
                            if let Some(entry) = st.entries.get(idx) {
                                st.action = Some(BookmarksPopupAction::OpenUrl(entry.url.clone()));
                                st.done = true;
                            }
                        }
                        Some(BmHit::Delete(slot)) => {
                            let idx = st.first_idx + slot;
                            if idx < st.entries.len() {
                                let url = st.entries[idx].url.clone();
                                remove_bookmark_by_url(&mut st.entries, &url);
                                st.action = Some(BookmarksPopupAction::ModifiedList);
                                let max_first = st.entries.len().saturating_sub(st.visible_rows);
                                st.first_idx = st.first_idx.min(max_first);
                                st.render_layered();
                            }
                        }
                        None => {}
                    }
                }
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            if let Some(s) = bm_popup_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut st = s.borrow_mut();
                if let Some(BmHit::Row(slot) | BmHit::Delete(slot)) = st.hit_test(x, y) {
                    let idx = st.first_idx + slot;
                    if idx < st.entries.len() {
                        let url = st.entries[idx].url.clone();
                        remove_bookmark_by_url(&mut st.entries, &url);
                        st.action = Some(BookmarksPopupAction::ModifiedList);
                        let max_first = st.entries.len().saturating_sub(st.visible_rows);
                        st.first_idx = st.first_idx.min(max_first);
                        st.render_layered();
                    }
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<BookmarksPopupState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

// ---------------------------------------------------------------------------
// Modal Bookmarks Manager dialog (bulk delete + open)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum MgrHit {
    Close,
    Done,
    DeleteSelected,
    Check(usize),
    Open(usize),
}

struct BmMgrState {
    hwnd: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    entries: Vec<BookmarkEntry>,
    checked: Vec<bool>,
    first_idx: usize,
    visible_rows: usize,
    header_h: i32,
    close_rect: [f32; 4],
    done_rect: [f32; 4],
    del_sel_rect: [f32; 4],
    check_rects: Vec<[f32; 4]>,
    row_rects: Vec<[f32; 4]>,
    hovered: Option<MgrHit>,
    pressed: Option<MgrHit>,
    tracking_mouse: bool,
    open_url: Option<String>,
    changed: bool,
    done: bool,
}

impl BmMgrState {
    fn hit_test(&self, x: f32, y: f32) -> Option<MgrHit> {
        if point_in(x, y, self.close_rect) {
            return Some(MgrHit::Close);
        }
        if point_in(x, y, self.done_rect) {
            return Some(MgrHit::Done);
        }
        if self.checked.iter().any(|&c| c) && point_in(x, y, self.del_sel_rect) {
            return Some(MgrHit::DeleteSelected);
        }
        let shown = self
            .entries
            .len()
            .saturating_sub(self.first_idx)
            .min(self.visible_rows);
        for slot in 0..shown {
            if point_in(x, y, self.check_rects[slot]) {
                return Some(MgrHit::Check(slot));
            }
            if point_in(x, y, self.row_rects[slot]) {
                return Some(MgrHit::Open(slot));
            }
        }
        None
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
        let old = unsafe { SelectObject(mem_dc, bmp.into()) };
        if let Some(canvas) = GraphicsCanvas::from_hdc(mem_dc) {
            self.paint_canvas(&canvas, w as f32, h as f32);
        }
        let _ = unsafe { BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY) };
        unsafe { SelectObject(mem_dc, old) };
        let _ = unsafe { DeleteObject(bmp.into()) };
        let _ = unsafe { DeleteDC(mem_dc) };
    }

    fn paint_canvas(&self, canvas: &GraphicsCanvas, w: f32, h: f32) {
        let palette = palette_for(self.effective);
        let s = (self.dpi as f32 / 96.0).max(1.0);
        canvas.fill_rect_gradient([0.0, 0.0, w, h], &palette.toolbar_gradient);
        canvas.rounded_rect_stroke(
            [0.5, 0.5, w - 1.0, h - 1.0],
            12.0 * s,
            palette.pill_border,
            1.0 * s,
        );

        let pad = 16.0 * s;
        canvas.draw_text_styled(
            &format!("Bookmarks ({})", self.entries.len()),
            [pad, 10.0 * s, w - pad * 3.0, 26.0 * s],
            12.5 * s,
            palette.popup_text,
            true,
            false,
        );
        let close_hover = self.hovered == Some(MgrHit::Close);
        if close_hover {
            canvas.rounded_rect_fill(
                self.close_rect,
                self.close_rect[3] * 0.5,
                &[palette.win_close_hover],
            );
        }
        let g = 11.0 * s;
        canvas.draw_glyph(
            Glyph::Close,
            self.close_rect[0] + (self.close_rect[2] - g) * 0.5,
            self.close_rect[1] + (self.close_rect[3] - g) * 0.5,
            g,
            if close_hover {
                palette.icon_on_accent
            } else {
                palette.popup_text
            },
        );

        let card_rect = [pad, 48.0 * s, w - pad * 2.0, h - 110.0 * s];
        canvas.rounded_rect_fill(
            card_rect,
            12.0 * s,
            &[scale_alpha(palette.address_bg, 0.85)],
        );
        canvas.rounded_rect_stroke(card_rect, 12.0 * s, palette.pill_border, 1.0 * s);

        if self.entries.is_empty() {
            canvas.draw_text_styled(
                "No bookmarks saved.",
                card_rect,
                11.0 * s,
                palette.text_muted,
                false,
                true,
            );
        } else {
            let end = (self.first_idx + self.visible_rows).min(self.entries.len());
            for (slot, entry) in self.entries[self.first_idx..end].iter().enumerate() {
                let idx = self.first_idx + slot;
                let row = self.row_rects[slot];
                let chk = self.check_rects[slot];
                if self.hovered == Some(MgrHit::Open(slot)) {
                    canvas.rounded_rect_fill(row, 8.0 * s, &[palette.tab_hover]);
                }
                let is_chk = self.checked.get(idx).copied().unwrap_or(false);
                if is_chk {
                    canvas.rounded_rect_fill(chk, 5.0 * s, &palette.accent_gradient);
                    canvas.draw_glyph(
                        Glyph::Check,
                        chk[0] + 3.0 * s,
                        chk[1] + 3.0 * s,
                        chk[2] - 6.0 * s,
                        palette.icon_on_accent,
                    );
                } else {
                    canvas.rounded_rect_stroke(chk, 5.0 * s, palette.pill_border, 1.2 * s);
                }
                let text_x = chk[0] + chk[2] + 10.0 * s;
                let text_w = (row[0] + row[2] - text_x - 8.0 * s).max(40.0);
                canvas.draw_text_styled(
                    &entry.title,
                    [text_x, row[1] + 2.0 * s, text_w, 18.0 * s],
                    10.5 * s,
                    palette.popup_text,
                    true,
                    false,
                );
                canvas.draw_text_styled(
                    &entry.url,
                    [text_x, row[1] + 20.0 * s, text_w, 16.0 * s],
                    9.0 * s,
                    palette.text_muted,
                    false,
                    false,
                );
            }
        }

        let any_chk = self.checked.iter().any(|&c| c);
        if any_chk {
            let hov = self.hovered == Some(MgrHit::DeleteSelected);
            canvas.rounded_rect_fill(
                self.del_sel_rect,
                self.del_sel_rect[3] * 0.5,
                &[if hov {
                    palette.win_close_hover
                } else {
                    palette.warn_gradient[1]
                }],
            );
            canvas.draw_text_styled(
                "Delete selected",
                self.del_sel_rect,
                10.0 * s,
                palette.icon_on_accent,
                true,
                true,
            );
        }
        let d_hov = self.hovered == Some(MgrHit::Done);
        if d_hov {
            canvas.rounded_rect_fill(
                self.done_rect,
                self.done_rect[3] * 0.5,
                &palette.accent_gradient,
            );
        } else {
            canvas.rounded_rect_fill(self.done_rect, self.done_rect[3] * 0.5, &[palette.pill_bg]);
            canvas.rounded_rect_stroke(
                self.done_rect,
                self.done_rect[3] * 0.5,
                palette.pill_border,
                1.0 * s,
            );
        }
        canvas.draw_text_styled(
            "Close",
            self.done_rect,
            10.0 * s,
            if d_hov {
                palette.icon_on_accent
            } else {
                palette.popup_text
            },
            true,
            true,
        );
    }
}

/// Opens a Candy modal window for bulk bookmark deletion or opening bookmarks.
/// Returns `(changed, optional_url_to_open)`.
pub fn show_bookmarks_manager_dialog(
    owner: HWND,
    entries: &mut Vec<BookmarkEntry>,
    effective: EffectiveTheme,
    dpi: u32,
) -> (bool, Option<String>) {
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        return (false, None);
    };
    let class_name = w!("MynaBookmarksManagerDialog");
    REGISTER_BOOKMARKS_DIALOG_CLASS.call_once(|| {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(bm_mgr_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc) };
    });

    let dlg_w = scale(500, dpi);
    let dlg_h = scale(420, dpi);
    let work = monitor_work_area(owner);
    let x = work.left + ((work.right - work.left) - dlg_w) / 2;
    let y = work.top + ((work.bottom - work.top) - dlg_h) / 2;

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name,
            w!("Bookmarks"),
            WS_POPUP | WS_SYSMENU | WS_CLIPCHILDREN,
            x,
            y,
            dlg_w,
            dlg_h,
            Some(owner),
            None,
            Some(hinstance.into()),
            None,
        )
    }) else {
        return (false, None);
    };

    apply_owner_window_icons(owner, hwnd);
    apply_title_bar_dark_mode(hwnd, effective.is_dark());
    apply_rounded_window_corners(hwnd);

    let visible_rows = 6usize;
    let row_h = scale(44, dpi) as f32;
    let pad = scale(16, dpi) as f32;
    let mut ry = scale(56, dpi) as f32;
    let row_w = dlg_w as f32 - pad * 2.0 - scale(16, dpi) as f32;
    let chk_sz = scale(18, dpi) as f32;
    let mut row_rects = Vec::with_capacity(visible_rows);
    let mut check_rects = Vec::with_capacity(visible_rows);
    for _ in 0..visible_rows {
        let rx = pad + scale(8, dpi) as f32;
        row_rects.push([rx, ry, row_w, row_h - 4.0]);
        check_rects.push([
            rx + scale(8, dpi) as f32,
            ry + (row_h - chk_sz) * 0.5,
            chk_sz,
            chk_sz,
        ]);
        ry += row_h;
    }

    let state = Rc::new(RefCell::new(BmMgrState {
        hwnd,
        effective,
        dpi,
        entries: entries.clone(),
        checked: vec![false; entries.len()],
        first_idx: 0,
        visible_rows,
        header_h: scale(44, dpi),
        close_rect: [
            dlg_w as f32 - scale(38, dpi) as f32,
            scale(8, dpi) as f32,
            scale(28, dpi) as f32,
            scale(28, dpi) as f32,
        ],
        done_rect: [
            dlg_w as f32 - pad - scale(92, dpi) as f32,
            dlg_h as f32 - scale(48, dpi) as f32,
            scale(92, dpi) as f32,
            scale(32, dpi) as f32,
        ],
        del_sel_rect: [
            pad,
            dlg_h as f32 - scale(48, dpi) as f32,
            scale(132, dpi) as f32,
            scale(32, dpi) as f32,
        ],
        check_rects,
        row_rects,
        hovered: None,
        pressed: None,
        tracking_mouse: false,
        open_url: None,
        changed: false,
        done: false,
    }));
    let ptr = Box::into_raw(Box::new(Rc::clone(&state)));
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize) };

    let _ = unsafe { EnableWindow(owner, false) };
    let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
    let _ = unsafe { SetForegroundWindow(hwnd) };
    let _ = unsafe { SetFocus(Some(hwnd)) };

    let mut msg = MSG::default();
    while !state.borrow().done {
        let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if res.0 <= 0 {
            break;
        }
        let _ = unsafe { TranslateMessage(&msg) };
        unsafe { DispatchMessageW(&msg) };
    }

    let (changed, open_url, new_entries) = {
        let st = state.borrow();
        (st.changed, st.open_url.clone(), st.entries.clone())
    };
    if changed {
        *entries = new_entries;
        let _ = save_bookmarks(entries);
    }
    let _ = unsafe { EnableWindow(owner, true) };
    let _ = unsafe { SetForegroundWindow(owner) };
    let _ = unsafe { DestroyWindow(hwnd) };
    (changed, open_url)
}

fn bm_mgr_state(hwnd: HWND) -> Option<Rc<RefCell<BmMgrState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<BmMgrState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn bm_mgr_wnd_proc(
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
            if let Some(s) = bm_mgr_state(hwnd) {
                s.borrow().paint(hdc);
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                if let Some(s) = bm_mgr_state(hwnd) {
                    s.borrow_mut().done = true;
                }
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            if let Some(s) = bm_mgr_state(hwnd) {
                let delta = ((wparam.0 >> 16) as i16) as i32;
                let mut st = s.borrow_mut();
                let max_first = st.entries.len().saturating_sub(st.visible_rows);
                if delta < 0 && st.first_idx < max_first {
                    st.first_idx += 1;
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                } else if delta > 0 && st.first_idx > 0 {
                    st.first_idx -= 1;
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if let Some(s) = bm_mgr_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut st = s.borrow_mut();
                if !st.tracking_mouse {
                    st.tracking_mouse = true;
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = unsafe { TrackMouseEvent(&mut tme) };
                }
                let hit = st.hit_test(x, y);
                if st.hovered != hit {
                    st.hovered = hit;
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            if let Some(s) = bm_mgr_state(hwnd) {
                let mut st = s.borrow_mut();
                st.tracking_mouse = false;
                st.hovered = None;
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if let Some(s) = bm_mgr_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let drag = {
                    let mut st = s.borrow_mut();
                    let hit = st.hit_test(x, y);
                    st.pressed = hit;
                    hit.is_none() && y < st.header_h as f32
                };
                if drag {
                    let _ = unsafe { ReleaseCapture() };
                    unsafe {
                        SendMessageW(
                            hwnd,
                            WM_NCLBUTTONDOWN,
                            Some(WPARAM(HTCAPTION as usize)),
                            None,
                        )
                    };
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(s) = bm_mgr_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut st = s.borrow_mut();
                let up = st.hit_test(x, y);
                let down = st.pressed.take();
                if up == down {
                    match up {
                        Some(MgrHit::Close | MgrHit::Done) => st.done = true,
                        Some(MgrHit::Check(slot)) => {
                            let idx = st.first_idx + slot;
                            if let Some(c) = st.checked.get_mut(idx) {
                                *c = !*c;
                                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                            }
                        }
                        Some(MgrHit::Open(slot)) => {
                            let idx = st.first_idx + slot;
                            if let Some(entry) = st.entries.get(idx) {
                                st.open_url = Some(entry.url.clone());
                                st.done = true;
                            }
                        }
                        Some(MgrHit::DeleteSelected) => {
                            let mut next_entries = Vec::new();
                            for (i, e) in st.entries.iter().enumerate() {
                                if !st.checked.get(i).copied().unwrap_or(false) {
                                    next_entries.push(e.clone());
                                }
                            }
                            st.entries = next_entries;
                            st.checked = vec![false; st.entries.len()];
                            st.changed = true;
                            let max_first = st.entries.len().saturating_sub(st.visible_rows);
                            st.first_idx = st.first_idx.min(max_first);
                            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                        }
                        None => {}
                    }
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<BmMgrState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn point_in(x: f32, y: f32, r: [f32; 4]) -> bool {
    x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3]
}

fn scale(px: i32, dpi: u32) -> i32 {
    ((px as f32) * (dpi as f32 / 96.0)).round() as i32
}
