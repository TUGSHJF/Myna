use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Once;

use anyhow::{Context, Result};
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
    SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, MoveWindow, PostMessageW, RegisterClassExW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage, UpdateLayeredWindow,
    GWLP_USERDATA, IDC_ARROW, MSG, SW_HIDE, SW_SHOW, SW_SHOWNA, ULW_ALPHA, WA_INACTIVE,
    WM_ACTIVATE, WM_APP, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::downloads::{DownloadItem, DownloadState};
use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::popup_menu::{compute_popup_position, monitor_work_area};
use crate::ui::theme::EffectiveTheme;
use crate::ui::theme_palette::{palette_for, scale_alpha};

pub const DOWNLOADS_BAR_HEIGHT: i32 = 44;

pub const WM_APP_DOWNLOADS_OPEN_FOLDER: u32 = WM_APP + 30;
pub const WM_APP_DOWNLOADS_CLEAR: u32 = WM_APP + 31;
pub const WM_APP_DOWNLOAD_OPEN_ITEM: u32 = WM_APP + 32;
pub const WM_APP_DOWNLOAD_REVEAL_ITEM: u32 = WM_APP + 33;
pub const WM_APP_DOWNLOAD_CANCEL_ITEM: u32 = WM_APP + 34;

static REGISTER_DOWNLOADS_BAR_CLASS: Once = Once::new();
static REGISTER_DOWNLOADS_POPUP_CLASS: Once = Once::new();

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarHit {
    Row(u64),
    Reveal(u64),
    Cancel(u64),
    OpenFolder,
    Clear,
}

struct DownloadsBarState {
    main_hwnd: HWND,
    hwnd: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    width: i32,
    height: i32,
    visible: bool,
    items: Vec<DownloadItem>,
    summary_rect: [f32; 4],
    item_rect: [f32; 4],
    item_id: Option<u64>,
    item_can_open: bool,
    item_is_active: bool,
    item_progress: Option<f32>,
    item_action_rect: [f32; 4],
    open_folder_rect: [f32; 4],
    clear_rect: [f32; 4],
    hovered: Option<BarHit>,
    pressed: Option<BarHit>,
    tracking_mouse: bool,
}

impl DownloadsBarState {
    fn new(main_hwnd: HWND, hwnd: HWND, effective: EffectiveTheme, dpi: u32) -> Self {
        Self {
            main_hwnd,
            hwnd,
            effective,
            dpi,
            width: 0,
            height: scale(DOWNLOADS_BAR_HEIGHT, dpi),
            visible: false,
            items: Vec::new(),
            summary_rect: [0.0; 4],
            item_rect: [0.0; 4],
            item_id: None,
            item_can_open: false,
            item_is_active: false,
            item_progress: None,
            item_action_rect: [0.0; 4],
            open_folder_rect: [0.0; 4],
            clear_rect: [0.0; 4],
            hovered: None,
            pressed: None,
            tracking_mouse: false,
        }
    }

    fn recalc_layout(&mut self, width: i32, dpi: u32) {
        self.dpi = dpi;
        self.width = width.max(0);
        self.height = scale(DOWNLOADS_BAR_HEIGHT, dpi);
        let pad_x = scale(12, dpi) as f32;
        let gap = scale(8, dpi) as f32;
        let h = self.height as f32;

        let clear_w = scale(60, dpi) as f32;
        let folder_w = scale(104, dpi) as f32;
        let btn_h = scale(28, dpi) as f32;
        let btn_y = (h - btn_h) * 0.5;

        let clear_x = (self.width as f32 - pad_x - clear_w).max(pad_x);
        let folder_x = (clear_x - gap - folder_w).max(pad_x);
        self.clear_rect = [clear_x, btn_y, clear_w, btn_h];
        self.open_folder_rect = [folder_x, btn_y, folder_w, btn_h];

        let summary_w = scale(170, dpi) as f32;
        self.summary_rect = [pad_x, 0.0, summary_w, h];

        let row_x = pad_x + summary_w + gap;
        let row_w = (folder_x - gap - row_x).max(0.0);
        let row_h = scale(32, dpi) as f32;
        let row_y = (h - row_h) * 0.5;
        self.item_rect = [row_x, row_y, row_w, row_h];

        if let Some(latest) = self.items.first() {
            self.item_id = Some(latest.id);
            self.item_is_active = latest.is_active();
            self.item_can_open = latest.state == DownloadState::Completed;
            self.item_progress = latest.progress_fraction();

            let action_w = if self.item_is_active {
                scale(24, dpi) as f32
            } else if self.item_can_open {
                scale(108, dpi) as f32
            } else {
                0.0
            };
            if action_w > 0.0 && row_w > action_w + scale(120, dpi) as f32 {
                let ah = scale(24, dpi) as f32;
                let ay = row_y + (row_h - ah) * 0.5;
                self.item_action_rect = [
                    row_x + row_w - action_w - scale(6, dpi) as f32,
                    ay,
                    action_w,
                    ah,
                ];
            } else {
                self.item_action_rect = [0.0; 4];
            }
        } else {
            self.item_id = None;
            self.item_is_active = false;
            self.item_can_open = false;
            self.item_progress = None;
            self.item_action_rect = [0.0; 4];
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<BarHit> {
        if point_in(x, y, self.clear_rect) {
            return Some(BarHit::Clear);
        }
        if point_in(x, y, self.open_folder_rect) {
            return Some(BarHit::OpenFolder);
        }
        if let Some(id) = self.item_id {
            if self.item_action_rect[2] > 0.0 && point_in(x, y, self.item_action_rect) {
                if self.item_is_active {
                    return Some(BarHit::Cancel(id));
                }
                if self.item_can_open {
                    return Some(BarHit::Reveal(id));
                }
            }
            if self.item_can_open && point_in(x, y, self.item_rect) {
                return Some(BarHit::Row(id));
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
            self.paint_canvas(hdc, w, h);
            return;
        }
        let bmp = unsafe { CreateCompatibleBitmap(hdc, w, h) };
        if bmp.0.is_null() {
            let _ = unsafe { DeleteDC(mem_dc) };
            self.paint_canvas(hdc, w, h);
            return;
        }
        let old = unsafe { SelectObject(mem_dc, bmp.into()) };
        self.paint_canvas(mem_dc, w, h);
        let _ = unsafe { BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY) };
        unsafe { SelectObject(mem_dc, old) };
        let _ = unsafe { DeleteObject(bmp.into()) };
        let _ = unsafe { DeleteDC(mem_dc) };
    }

    fn paint_canvas(&self, hdc: HDC, w: i32, h: i32) {
        let Some(canvas) = GraphicsCanvas::from_hdc(hdc) else {
            return;
        };
        let palette = palette_for(self.effective);
        let s = (self.dpi as f32 / 96.0).max(1.0);

        canvas.fill_rect_gradient([0.0, 0.0, w as f32, h as f32], &palette.toolbar_gradient);
        canvas.rounded_rect_fill([0.0, 0.0, w as f32, h as f32], 0.0, &[palette.pill_bg]);
        canvas.draw_line(0.0, 0.5, w as f32, 0.5, palette.pill_border, 1.0 * s);

        let summary_text = format_summary_text(&self.items);
        canvas.draw_text_styled(
            &summary_text,
            self.summary_rect,
            10.5 * s,
            palette.popup_text,
            true,
            false,
        );

        if let Some(latest) = self.items.first() {
            let [rx, ry, rw, rh] = self.item_rect;
            if rw > 40.0 {
                let row_hovered = matches!(
                    self.hovered,
                    Some(BarHit::Row(_)) | Some(BarHit::Reveal(_)) | Some(BarHit::Cancel(_))
                );
                let row_bg = if row_hovered {
                    palette.tab_hover
                } else {
                    scale_alpha(palette.address_bg, 0.72)
                };
                canvas.rounded_rect_fill(self.item_rect, 10.0 * s, &[row_bg]);
                canvas.rounded_rect_stroke(self.item_rect, 10.0 * s, palette.pill_border, 1.0 * s);

                let text_right = if self.item_action_rect[2] > 0.0 {
                    self.item_action_rect[0] - 8.0 * s
                } else {
                    rx + rw - 10.0 * s
                };
                let name_w = ((text_right - (rx + 10.0 * s)) * 0.55).max(40.0);
                let status_x = rx + 10.0 * s + name_w + 8.0 * s;
                let status_w = (text_right - status_x).max(20.0);
                canvas.draw_text_styled(
                    &latest.file_name,
                    [rx + 10.0 * s, ry, name_w, rh - 5.0 * s],
                    10.5 * s,
                    palette.popup_text,
                    true,
                    false,
                );
                canvas.draw_text_styled(
                    &latest.progress_text(),
                    [status_x, ry, status_w, rh - 5.0 * s],
                    9.5 * s,
                    palette.text_muted,
                    false,
                    false,
                );

                if let Some(frac) = self.item_progress {
                    if latest.is_active() {
                        let bar_rect = [
                            rx + 10.0 * s,
                            ry + rh - 5.0 * s,
                            (rw - 20.0 * s).max(0.0),
                            3.0 * s,
                        ];
                        canvas.rounded_rect_fill(
                            bar_rect,
                            1.5 * s,
                            &[scale_alpha(palette.pill_border, 0.45)],
                        );
                        let fill_w = (bar_rect[2] * frac).max(3.0 * s).min(bar_rect[2]);
                        canvas.rounded_rect_fill(
                            [bar_rect[0], bar_rect[1], fill_w, bar_rect[3]],
                            1.5 * s,
                            &palette.accent_gradient,
                        );
                    }
                }

                if self.item_action_rect[2] > 0.0 {
                    if self.item_is_active {
                        let hovered = matches!(self.hovered, Some(BarHit::Cancel(_)));
                        if hovered {
                            canvas.rounded_rect_fill(
                                self.item_action_rect,
                                self.item_action_rect[3] * 0.5,
                                &[palette.win_close_hover],
                            );
                        }
                        let g = 10.0 * s;
                        canvas.draw_glyph(
                            Glyph::Close,
                            self.item_action_rect[0] + (self.item_action_rect[2] - g) * 0.5,
                            self.item_action_rect[1] + (self.item_action_rect[3] - g) * 0.5,
                            g,
                            if hovered {
                                palette.icon_on_accent
                            } else {
                                palette.text_muted
                            },
                        );
                    } else if self.item_can_open {
                        let hovered = matches!(self.hovered, Some(BarHit::Reveal(_)));
                        self.paint_pill_btn(
                            &canvas,
                            self.item_action_rect,
                            "Show in folder",
                            hovered,
                            false,
                            s,
                        );
                    }
                }
            }
        }

        self.paint_pill_btn(
            &canvas,
            self.open_folder_rect,
            "Open Folder",
            self.hovered == Some(BarHit::OpenFolder),
            false,
            s,
        );
        self.paint_pill_btn(
            &canvas,
            self.clear_rect,
            "Clear \u{00D7}",
            self.hovered == Some(BarHit::Clear),
            false,
            s,
        );
    }

    fn paint_pill_btn(
        &self,
        canvas: &GraphicsCanvas,
        rect: [f32; 4],
        label: &str,
        hovered: bool,
        accent: bool,
        s: f32,
    ) {
        let palette = palette_for(self.effective);
        let r = rect[3] * 0.5;
        if accent || hovered {
            canvas.rounded_rect_fill(rect, r, &palette.accent_gradient);
        } else {
            canvas.rounded_rect_fill(rect, r, &[scale_alpha(palette.address_bg, 0.85)]);
            canvas.rounded_rect_stroke(rect, r, palette.pill_border, 1.0 * s);
        }
        let fg = if accent || hovered {
            palette.icon_on_accent
        } else {
            palette.popup_text
        };
        canvas.draw_text_styled(label, rect, 9.5 * s, fg, true, true);
    }
}

pub struct DownloadsBar {
    pub hwnd: HWND,
    state: Rc<RefCell<DownloadsBarState>>,
}

impl DownloadsBar {
    pub fn create(parent: HWND, dpi: u32, effective: EffectiveTheme) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None) }.context("Failed to get module handle")?;
        let class_name = w!("MynaDownloadsBar");
        REGISTER_DOWNLOADS_BAR_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(downloads_bar_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        });

        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                class_name,
                w!(""),
                WS_CHILD | WS_CLIPCHILDREN,
                0,
                0,
                100,
                scale(DOWNLOADS_BAR_HEIGHT, dpi),
                Some(parent),
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .context("Failed to create downloads bar")?;

        let state = Rc::new(RefCell::new(DownloadsBarState::new(
            parent, hwnd, effective, dpi,
        )));
        let ptr = Box::into_raw(Box::new(Rc::clone(&state)));
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize) };

        Ok(Self { hwnd, state })
    }

    pub fn is_visible(&self) -> bool {
        self.state.borrow().visible
    }

    pub fn set_visible(&self, visible: bool) -> bool {
        let changed = {
            let mut s = self.state.borrow_mut();
            let c = s.visible != visible;
            s.visible = visible;
            c
        };
        if changed {
            let _ = unsafe { ShowWindow(self.hwnd, if visible { SW_SHOWNA } else { SW_HIDE }) };
        }
        changed
    }

    pub fn set_items(&self, items: &[DownloadItem]) {
        {
            let mut s = self.state.borrow_mut();
            s.items = items.to_vec();
            let w = s.width;
            let dpi = s.dpi;
            s.recalc_layout(w, dpi);
        }
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub fn apply_theme(&self, effective: EffectiveTheme) {
        self.state.borrow_mut().effective = effective;
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub fn layout_bottom(&self, client_width: i32, client_height: i32, dpi: u32) -> i32 {
        let visible = self.state.borrow().visible;
        if !visible {
            return 0;
        }
        let h = scale(DOWNLOADS_BAR_HEIGHT, dpi);
        let y = (client_height - h).max(0);
        self.state.borrow_mut().recalc_layout(client_width, dpi);
        let _ = unsafe { MoveWindow(self.hwnd, 0, y, client_width.max(0), h, true) };
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        h
    }
}

pub fn format_summary_text(items: &[DownloadItem]) -> String {
    if items.is_empty() {
        return "0 downloads".to_string();
    }
    let active: Vec<&DownloadItem> = items.iter().filter(|d| d.is_active()).collect();
    let noun = if items.len() == 1 {
        "download"
    } else {
        "downloads"
    };
    if !active.is_empty() {
        let mut received = 0i64;
        let mut total = 0i64;
        for d in &active {
            if d.total_bytes > 0 {
                received += d.bytes_received.max(0);
                total += d.total_bytes;
            }
        }
        if total > 0 {
            let pct = ((received as f64 / total as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u32;
            return format!("{} {noun} \u{00B7} {pct}%", items.len());
        }
        return format!("{} active {noun}", active.len());
    }
    format!("{} {noun} \u{00B7} Done", items.len())
}

fn bar_state(hwnd: HWND) -> Option<Rc<RefCell<DownloadsBarState>>> {
    let ptr =
        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<DownloadsBarState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn downloads_bar_wnd_proc(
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
            if let Some(s) = bar_state(hwnd) {
                s.borrow().paint(hdc);
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if let Some(s) = bar_state(hwnd) {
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
            if let Some(s) = bar_state(hwnd) {
                let mut st = s.borrow_mut();
                st.tracking_mouse = false;
                st.hovered = None;
                st.pressed = None;
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if let Some(s) = bar_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut st = s.borrow_mut();
                st.pressed = st.hit_test(x, y);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(s) = bar_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let action = {
                    let mut st = s.borrow_mut();
                    let up = st.hit_test(x, y);
                    let down = st.pressed.take();
                    if up == down {
                        up.map(|h| (st.main_hwnd, h))
                    } else {
                        None
                    }
                };
                if let Some((owner, hit)) = action {
                    let (post_msg, id_arg) = match hit {
                        BarHit::OpenFolder => (WM_APP_DOWNLOADS_OPEN_FOLDER, 0),
                        BarHit::Clear => (WM_APP_DOWNLOADS_CLEAR, 0),
                        BarHit::Row(id) => (WM_APP_DOWNLOAD_OPEN_ITEM, id as usize),
                        BarHit::Reveal(id) => (WM_APP_DOWNLOAD_REVEAL_ITEM, id as usize),
                        BarHit::Cancel(id) => (WM_APP_DOWNLOAD_CANCEL_ITEM, id as usize),
                    };
                    let _ =
                        unsafe { PostMessageW(Some(owner), post_msg, WPARAM(id_arg), LPARAM(0)) };
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<DownloadsBarState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadsPopupAction {
    OpenItem(PathBuf),
    RevealItem(PathBuf),
    CancelItem(u64),
    OpenFolder,
    ClearCompleted,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PopupHit {
    Row(usize),
    Action(usize),
    OpenFolder,
    Clear,
}

struct DownloadsPopupState {
    hwnd: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    items: Vec<DownloadItem>,
    first_idx: usize,
    visible_rows: usize,
    card_w: i32,
    card_h: i32,
    shadow: i32,
    total_w: i32,
    total_h: i32,
    screen_x: i32,
    screen_y: i32,
    row_rects: Vec<[f32; 4]>,
    action_rects: Vec<[f32; 4]>,
    open_folder_rect: [f32; 4],
    clear_rect: [f32; 4],
    hovered: Option<PopupHit>,
    pressed: Option<PopupHit>,
    tracking_mouse: bool,
    result: Option<DownloadsPopupAction>,
    done: bool,
}

impl DownloadsPopupState {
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

        let pad = 12.0 * s;
        canvas.draw_text_styled(
            "Downloads",
            [cx + pad, cy + 10.0 * s, cw - pad * 2.0, 24.0 * s],
            12.0 * s,
            palette.popup_text,
            true,
            false,
        );
        canvas.draw_line(
            cx + pad,
            cy + 38.0 * s,
            cx + cw - pad,
            cy + 38.0 * s,
            palette.popup_divider,
            1.0,
        );

        if self.items.is_empty() {
            canvas.draw_text_styled(
                "No downloads yet",
                [cx + pad, cy + 48.0 * s, cw - pad * 2.0, 36.0 * s],
                10.5 * s,
                palette.text_muted,
                false,
                true,
            );
        } else {
            let end = (self.first_idx + self.visible_rows).min(self.items.len());
            for (slot, item) in self.items[self.first_idx..end].iter().enumerate() {
                let rect = self.row_rects[slot];
                let action_rect = self.action_rects[slot];
                let row_hover = self.hovered == Some(PopupHit::Row(slot));
                if row_hover {
                    canvas.rounded_rect_fill(rect, 8.0 * s, &[palette.tab_hover]);
                }
                let text_w = (action_rect[0] - rect[0] - 12.0 * s).max(40.0);
                canvas.draw_text_styled(
                    &item.file_name,
                    [rect[0] + 8.0 * s, rect[1] + 2.0 * s, text_w, 18.0 * s],
                    10.5 * s,
                    palette.popup_text,
                    true,
                    false,
                );
                canvas.draw_text_styled(
                    &item.progress_text(),
                    [rect[0] + 8.0 * s, rect[1] + 21.0 * s, text_w, 16.0 * s],
                    9.0 * s,
                    palette.text_muted,
                    false,
                    false,
                );

                let act_hover = self.hovered == Some(PopupHit::Action(slot));
                if item.is_active() {
                    if act_hover {
                        canvas.rounded_rect_fill(
                            action_rect,
                            action_rect[3] * 0.5,
                            &[palette.win_close_hover],
                        );
                    }
                    let g = 10.0 * s;
                    canvas.draw_glyph(
                        Glyph::Close,
                        action_rect[0] + (action_rect[2] - g) * 0.5,
                        action_rect[1] + (action_rect[3] - g) * 0.5,
                        g,
                        if act_hover {
                            palette.icon_on_accent
                        } else {
                            palette.text_muted
                        },
                    );
                } else if item.state == DownloadState::Completed {
                    canvas.rounded_rect_fill(
                        action_rect,
                        action_rect[3] * 0.5,
                        &[if act_hover {
                            palette.accent_gradient[1]
                        } else {
                            palette.pill_bg
                        }],
                    );
                    canvas.draw_text_styled(
                        "Folder",
                        action_rect,
                        9.0 * s,
                        if act_hover {
                            palette.icon_on_accent
                        } else {
                            palette.popup_text
                        },
                        true,
                        true,
                    );
                }
            }
        }

        for (rect, label, hit) in [
            (self.open_folder_rect, "Open Folder", PopupHit::OpenFolder),
            (self.clear_rect, "Clear", PopupHit::Clear),
        ] {
            let hovered = self.hovered == Some(hit);
            if hovered {
                canvas.rounded_rect_fill(rect, rect[3] * 0.5, &palette.accent_gradient);
            } else {
                canvas.rounded_rect_fill(rect, rect[3] * 0.5, &[palette.pill_bg]);
                canvas.rounded_rect_stroke(rect, rect[3] * 0.5, palette.popup_border, 1.0 * s);
            }
            canvas.draw_text_styled(
                label,
                rect,
                9.5 * s,
                if hovered {
                    palette.icon_on_accent
                } else {
                    palette.popup_text
                },
                true,
                true,
            );
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<PopupHit> {
        if point_in(x, y, self.open_folder_rect) {
            return Some(PopupHit::OpenFolder);
        }
        if point_in(x, y, self.clear_rect) {
            return Some(PopupHit::Clear);
        }
        let shown = self
            .items
            .len()
            .saturating_sub(self.first_idx)
            .min(self.visible_rows);
        for slot in 0..shown {
            if point_in(x, y, self.action_rects[slot]) {
                return Some(PopupHit::Action(slot));
            }
            if point_in(x, y, self.row_rects[slot]) {
                return Some(PopupHit::Row(slot));
            }
        }
        None
    }
}

pub struct DownloadsPopup;

impl DownloadsPopup {
    pub fn show(
        parent: HWND,
        anchor_rect: RECT,
        items: &[DownloadItem],
        effective: EffectiveTheme,
        dpi: u32,
    ) -> Option<DownloadsPopupAction> {
        let hinstance = unsafe { GetModuleHandleW(None) }.ok()?;
        let class_name = w!("MynaDownloadsPopup");
        REGISTER_DOWNLOADS_POPUP_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(downloads_popup_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        });

        let visible_rows = 6usize;
        let row_h = scale(42, dpi);
        let card_w = scale(316, dpi);
        let body_h = if items.is_empty() {
            scale(48, dpi)
        } else {
            (items.len().min(visible_rows) as i32) * row_h + scale(8, dpi)
        };
        let footer_h = scale(46, dpi);
        let card_h = scale(44, dpi) + body_h + footer_h;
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

        let pad = scale(12, dpi) as f32;
        let mut row_rects = Vec::with_capacity(visible_rows);
        let mut action_rects = Vec::with_capacity(visible_rows);
        let mut ry = shadow as f32 + scale(46, dpi) as f32;
        let rw = card_w as f32 - pad * 2.0;
        let act_w = scale(56, dpi) as f32;
        let act_h = scale(24, dpi) as f32;
        for _ in 0..visible_rows {
            row_rects.push([shadow as f32 + pad, ry, rw, row_h as f32 - 2.0]);
            action_rects.push([
                shadow as f32 + card_w as f32 - pad - act_w - 6.0,
                ry + (row_h as f32 - act_h) * 0.5,
                act_w,
                act_h,
            ]);
            ry += row_h as f32;
        }
        let btn_y = shadow as f32 + card_h as f32 - scale(38, dpi) as f32;
        let btn_h = scale(28, dpi) as f32;
        let half_w = (rw - scale(8, dpi) as f32) * 0.5;
        let open_folder_rect = [shadow as f32 + pad, btn_y, half_w, btn_h];
        let clear_rect = [
            shadow as f32 + pad + half_w + scale(8, dpi) as f32,
            btn_y,
            half_w,
            btn_h,
        ];

        let state = Rc::new(RefCell::new(DownloadsPopupState {
            hwnd: popup,
            effective,
            dpi,
            items: items.to_vec(),
            first_idx: 0,
            visible_rows,
            card_w,
            card_h,
            shadow,
            total_w,
            total_h,
            screen_x,
            screen_y,
            row_rects,
            action_rects,
            open_folder_rect,
            clear_rect,
            hovered: None,
            pressed: None,
            tracking_mouse: false,
            result: None,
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
        let result = state.borrow().result.clone();
        let _ = unsafe { DestroyWindow(popup) };
        result
    }
}

fn popup_state(hwnd: HWND) -> Option<Rc<RefCell<DownloadsPopupState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
        as *const Rc<RefCell<DownloadsPopupState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn downloads_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_KILLFOCUS => {
            if let Some(s) = popup_state(hwnd) {
                s.borrow_mut().done = true;
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                if let Some(s) = popup_state(hwnd) {
                    s.borrow_mut().done = true;
                }
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                if let Some(s) = popup_state(hwnd) {
                    s.borrow_mut().done = true;
                }
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            if let Some(s) = popup_state(hwnd) {
                let delta = ((wparam.0 >> 16) as i16) as i32;
                let mut st = s.borrow_mut();
                let max_first = st.items.len().saturating_sub(st.visible_rows);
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
            if let Some(s) = popup_state(hwnd) {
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
            if let Some(s) = popup_state(hwnd) {
                let mut st = s.borrow_mut();
                st.tracking_mouse = false;
                st.hovered = None;
                st.render_layered();
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if let Some(s) = popup_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut st = s.borrow_mut();
                st.pressed = st.hit_test(x, y);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(s) = popup_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut st = s.borrow_mut();
                let up = st.hit_test(x, y);
                let down = st.pressed.take();
                if up == down {
                    match up {
                        Some(PopupHit::OpenFolder) => {
                            st.result = Some(DownloadsPopupAction::OpenFolder);
                            st.done = true;
                        }
                        Some(PopupHit::Clear) => {
                            st.result = Some(DownloadsPopupAction::ClearCompleted);
                            st.done = true;
                        }
                        Some(PopupHit::Row(slot)) => {
                            if let Some(item) = st.items.get(st.first_idx + slot) {
                                if item.state == DownloadState::Completed {
                                    st.result = Some(DownloadsPopupAction::OpenItem(
                                        item.target_path.clone(),
                                    ));
                                    st.done = true;
                                }
                            }
                        }
                        Some(PopupHit::Action(slot)) => {
                            if let Some(item) = st.items.get(st.first_idx + slot) {
                                if item.is_active() {
                                    st.result = Some(DownloadsPopupAction::CancelItem(item.id));
                                    st.done = true;
                                } else if item.state == DownloadState::Completed {
                                    st.result = Some(DownloadsPopupAction::RevealItem(
                                        item.target_path.clone(),
                                    ));
                                    st.done = true;
                                }
                            }
                        }
                        None => {}
                    }
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<DownloadsPopupState>>;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_text_formats_active_percentage_and_done_states() {
        let active = vec![DownloadItem {
            id: 1,
            url: "https://example.com/a.zip".to_string(),
            file_name: "a.zip".to_string(),
            target_path: PathBuf::from("a.zip"),
            bytes_received: 45,
            total_bytes: 100,
            state: DownloadState::InProgress,
            completed_at: None,
            is_private: false,
            operation: None,
        }];
        assert_eq!(format_summary_text(&active), "1 download · 45%");

        let done = vec![DownloadItem {
            state: DownloadState::Completed,
            ..active[0].clone()
        }];
        assert_eq!(format_summary_text(&done), "1 download · Done");
        assert_eq!(format_summary_text(&[]), "0 downloads");
    }
}
