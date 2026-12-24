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
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, IsWindowVisible,
    LoadCursorW, PostMessageW, RegisterClassExW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, ULW_ALPHA, WM_APP, WM_CHAR, WM_ERASEBKGND,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_NCDESTROY, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};

use crate::config::QuickLink;
use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::popup_menu::monitor_work_area;
use crate::ui::theme::EffectiveTheme;
use crate::ui::theme_palette::{palette_for, scale_alpha};
use crate::util::build_search_url;

pub const WM_APP_AUTOCOMPLETE_SELECT: u32 = WM_APP + 21;

const AUTOCOMPLETE_SUBCLASS_ID: usize = 2;
const MAX_SUGGESTIONS: usize = 8;
const MAX_AUTOCOMPLETE_INPUT_CHARS: usize = 200;

static REGISTER_AUTOCOMPLETE_CLASS: Once = Once::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestionKind {
    Url,
    Search,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutocompleteItem {
    pub kind: SuggestionKind,
    pub label: String,
    pub subtitle: Option<String>,
    pub target: String,
}

/// Filters quick links + builds search suggestion for the address bar autocomplete popup.
pub fn build_suggestions(
    raw_input: &str,
    quick_links: &[QuickLink],
    search_engine: &str,
) -> Vec<AutocompleteItem> {
    let trimmed = raw_input.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_AUTOCOMPLETE_INPUT_CHARS {
        return Vec::new();
    }
    if starts_with_explicit_scheme(trimmed) {
        return Vec::new();
    }

    let query_lower = trimmed.to_ascii_lowercase();
    let mut prefix_matches: Vec<AutocompleteItem> = Vec::new();
    let mut substring_matches: Vec<AutocompleteItem> = Vec::new();

    for link in quick_links {
        let title_lower = link.title.to_ascii_lowercase();
        let display_host = strip_scheme_for_display(&link.url);
        let host_lower = display_host.to_ascii_lowercase();
        let url_lower = link.url.to_ascii_lowercase();

        let is_prefix =
            title_lower.starts_with(&query_lower) || host_lower.starts_with(&query_lower);
        let is_substring = !is_prefix
            && (title_lower.contains(&query_lower)
                || host_lower.contains(&query_lower)
                || url_lower.contains(&query_lower));

        if is_prefix || is_substring {
            let item = AutocompleteItem {
                kind: SuggestionKind::Url,
                label: link.title.clone(),
                subtitle: Some(display_host),
                target: link.url.clone(),
            };
            if is_prefix {
                prefix_matches.push(item);
            } else {
                substring_matches.push(item);
            }
        }
    }

    let mut out: Vec<AutocompleteItem> = Vec::with_capacity(MAX_SUGGESTIONS);
    for item in prefix_matches.into_iter().chain(substring_matches) {
        if out.len() >= MAX_SUGGESTIONS - 1 {
            break;
        }
        out.push(item);
    }

    let engine_name = search_engine_display_name(search_engine);
    out.push(AutocompleteItem {
        kind: SuggestionKind::Search,
        label: format!("{trimmed} — Search with {engine_name}"),
        subtitle: None,
        target: build_search_url(trimmed, search_engine),
    });

    out
}

fn starts_with_explicit_scheme(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    lower.contains("://")
        || lower.starts_with("http:")
        || lower.starts_with("https:")
        || lower.starts_with("about:")
        || lower.starts_with("file:")
        || lower.starts_with("data:")
        || lower.starts_with("myna:")
        || lower.starts_with("edge:")
        || lower.starts_with("chrome-extension:")
}

fn strip_scheme_for_display(url: &str) -> String {
    let stripped = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    stripped.trim_end_matches('/').to_string()
}

fn search_engine_display_name(search_engine: &str) -> &'static str {
    match search_engine.trim().to_ascii_lowercase().as_str() {
        "" | "duckduckgo" | "ddg" => "DuckDuckGo",
        "google" => "Google",
        "bing" => "Bing",
        "brave" => "Brave",
        "startpage" => "Startpage",
        _ => "Custom Search",
    }
}

struct PopupState {
    main_hwnd: HWND,
    hwnd: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    items: Vec<AutocompleteItem>,
    selected: Option<usize>,
    hovered: Option<usize>,
    pressed: Option<usize>,
    tracking_mouse: bool,
    shadow: i32,
    card_w: i32,
    card_h: i32,
    total_w: i32,
    total_h: i32,
    screen_x: i32,
    screen_y: i32,
    row_rects: Vec<[f32; 4]>,
    suppress_esc_char: bool,
}

impl PopupState {
    fn row_at(&self, _x: f32, y: f32) -> Option<usize> {
        let cx = self.shadow as f32;
        if _x < cx || _x > cx + self.card_w as f32 {
            return None;
        }
        self.row_rects
            .iter()
            .position(|r| y >= r[1] && y <= r[1] + r[3])
    }

    fn move_selection(&mut self, delta: isize) {
        if self.items.is_empty() {
            self.selected = None;
            return;
        }
        let len = self.items.len();
        self.selected = match (self.selected, delta > 0) {
            (None, true) => Some(0),
            (None, false) => Some(len - 1),
            (Some(idx), true) => {
                if idx + 1 >= len {
                    None
                } else {
                    Some(idx + 1)
                }
            }
            (Some(idx), false) => {
                if idx == 0 {
                    None
                } else {
                    Some(idx - 1)
                }
            }
        };
    }

    fn recompute_geometry(&mut self, anchor_rect: RECT) {
        let dpi = self.dpi;
        let pad_x = scale(6, dpi);
        let pad_y = scale(6, dpi);
        let row_h = scale(32, dpi);
        let row_gap = scale(2, dpi);
        let shadow = scale(8, dpi);

        let anchor_w = (anchor_rect.right - anchor_rect.left).max(scale(220, dpi));
        let card_w = anchor_w;
        let count = self.items.len() as i32;
        let card_h = if count > 0 {
            pad_y * 2 + count * row_h + (count - 1).max(0) * row_gap
        } else {
            pad_y * 2
        };

        let work = monitor_work_area(self.main_hwnd);
        let gap = scale(4, dpi);
        let min_x = work.left + scale(4, dpi);
        let max_x = (work.right - card_w - scale(4, dpi)).max(min_x);
        let card_x = anchor_rect.left.clamp(min_x, max_x);

        let below_y = anchor_rect.bottom + gap;
        let min_y = work.top + scale(4, dpi);
        let max_y = (work.bottom - card_h - scale(4, dpi)).max(min_y);
        let card_y = if below_y + card_h <= work.bottom - scale(4, dpi) {
            below_y
        } else {
            (anchor_rect.top - gap - card_h).clamp(min_y, max_y)
        };

        self.shadow = shadow;
        self.card_w = card_w;
        self.card_h = card_h;
        self.total_w = card_w + shadow * 2;
        self.total_h = card_h + shadow * 2;
        self.screen_x = card_x - shadow;
        self.screen_y = card_y - shadow;

        self.row_rects.clear();
        let rx = (shadow + pad_x) as f32;
        let rw = (card_w - pad_x * 2) as f32;
        for idx in 0..self.items.len() {
            let ry = (shadow + pad_y + (idx as i32) * (row_h + row_gap)) as f32;
            self.row_rects.push([rx, ry, rw, row_h as f32]);
        }
    }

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
        let dpi_scale = (self.dpi as f32 / 96.0).max(1.0);
        let cx = self.shadow as f32;
        let cy = self.shadow as f32;
        let cw = self.card_w as f32;
        let ch = self.card_h as f32;
        let radius = 12.0 * dpi_scale;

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

        let icon_size = 16.0 * dpi_scale;
        let pad_x = 12.0 * dpi_scale;
        let icon_gap = 10.0 * dpi_scale;
        let item_radius = 8.0 * dpi_scale;

        for (idx, (item, &row)) in self.items.iter().zip(self.row_rects.iter()).enumerate() {
            let is_active = self.selected == Some(idx) || self.hovered == Some(idx);
            if is_active {
                canvas.rounded_rect_fill(row, item_radius, &[palette.tab_hover]);
                canvas.rounded_rect_stroke(
                    row,
                    item_radius,
                    scale_alpha(palette.address_focus_border, 0.55),
                    1.0 * dpi_scale,
                );
            }

            let icon_x = row[0] + pad_x;
            let icon_y = row[1] + (row[3] - icon_size) * 0.5;
            let glyph = match item.kind {
                SuggestionKind::Url => Glyph::Globe,
                SuggestionKind::Search => Glyph::Search,
            };
            let icon_color = if is_active {
                palette.address_focus_border
            } else {
                palette.icon_neutral
            };
            canvas.draw_glyph(glyph, icon_x, icon_y, icon_size, icon_color);

            let text_x = icon_x + icon_size + icon_gap;
            let right_edge = row[0] + row[2] - pad_x;

            if let Some(sub) = item.subtitle.as_deref() {
                let title_w = ((right_edge - text_x) * 0.45).max(80.0 * dpi_scale);
                canvas.draw_text_styled(
                    &item.label,
                    [text_x, row[1], title_w, row[3]],
                    11.0 * dpi_scale,
                    palette.popup_text,
                    true,
                    false,
                );
                let sub_x = text_x + title_w + 8.0 * dpi_scale;
                let sub_w = (right_edge - sub_x).max(0.0);
                if sub_w > 24.0 * dpi_scale {
                    canvas.draw_text(
                        sub,
                        [sub_x, row[1], sub_w, row[3]],
                        10.0 * dpi_scale,
                        palette.text_muted,
                    );
                }
            } else {
                canvas.draw_text(
                    &item.label,
                    [text_x, row[1], (right_edge - text_x).max(0.0), row[3]],
                    11.0 * dpi_scale,
                    palette.popup_text,
                );
            }
        }
    }
}

pub struct AutocompletePopup {
    popup_hwnd: HWND,
    address_bar: HWND,
    state: Rc<RefCell<PopupState>>,
}

impl AutocompletePopup {
    pub fn create(
        main_hwnd: HWND,
        address_bar: HWND,
        effective: EffectiveTheme,
        dpi: u32,
    ) -> Option<Self> {
        let hinstance = unsafe { GetModuleHandleW(None) }.ok()?;
        let class_name = w!("MynaAutocompletePopup");
        REGISTER_AUTOCOMPLETE_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(autocomplete_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        });

        let popup_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class_name,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                Some(main_hwnd),
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .ok()?;

        let state = Rc::new(RefCell::new(PopupState {
            main_hwnd,
            hwnd: popup_hwnd,
            effective,
            dpi,
            items: Vec::new(),
            selected: None,
            hovered: None,
            pressed: None,
            tracking_mouse: false,
            shadow: 0,
            card_w: 0,
            card_h: 0,
            total_w: 0,
            total_h: 0,
            screen_x: 0,
            screen_y: 0,
            row_rects: Vec::new(),
            suppress_esc_char: false,
        }));

        let ptr = Box::into_raw(Box::new(Rc::clone(&state)));
        unsafe { SetWindowLongPtrW(popup_hwnd, GWLP_USERDATA, ptr as isize) };

        let _ = unsafe {
            SetWindowSubclass(
                address_bar,
                Some(autocomplete_edit_subclass_proc),
                AUTOCOMPLETE_SUBCLASS_ID,
                popup_hwnd.0 as usize,
            )
        };

        Some(Self {
            popup_hwnd,
            address_bar,
            state,
        })
    }

    pub fn update_suggestions(
        &self,
        raw_input: &str,
        quick_links: &[QuickLink],
        search_engine: &str,
        anchor_rect: RECT,
        effective: EffectiveTheme,
        dpi: u32,
    ) {
        let items = build_suggestions(raw_input, quick_links, search_engine);
        if items.is_empty() {
            self.hide();
            return;
        }

        let (sx, sy, tw, th) = {
            let mut s = self.state.borrow_mut();
            s.effective = effective;
            s.dpi = dpi;
            s.items = items;
            s.selected = None;
            s.hovered = None;
            s.pressed = None;
            s.recompute_geometry(anchor_rect);
            s.render_layered();
            (s.screen_x, s.screen_y, s.total_w, s.total_h)
        };

        let _ = unsafe {
            SetWindowPos(
                self.popup_hwnd,
                Some(HWND_TOPMOST),
                sx,
                sy,
                tw,
                th,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
    }

    pub fn hide(&self) {
        if !self.popup_hwnd.0.is_null() {
            {
                let mut s = self.state.borrow_mut();
                s.items.clear();
                s.selected = None;
                s.hovered = None;
                s.pressed = None;
            }
            let _ = unsafe { ShowWindow(self.popup_hwnd, SW_HIDE) };
        }
    }

    pub fn item_target(&self, index: usize) -> Option<String> {
        self.state
            .borrow()
            .items
            .get(index)
            .map(|item| item.target.clone())
    }

    pub fn set_theme(&self, effective: EffectiveTheme, dpi: u32) {
        let visible =
            !self.popup_hwnd.0.is_null() && unsafe { IsWindowVisible(self.popup_hwnd) }.as_bool();
        let mut s = self.state.borrow_mut();
        s.effective = effective;
        s.dpi = dpi;
        if visible {
            s.render_layered();
        }
    }

    pub fn close(&self) {
        if !self.address_bar.0.is_null() {
            let _ = unsafe {
                RemoveWindowSubclass(
                    self.address_bar,
                    Some(autocomplete_edit_subclass_proc),
                    AUTOCOMPLETE_SUBCLASS_ID,
                )
            };
        }
        if !self.popup_hwnd.0.is_null() {
            let _ = unsafe { DestroyWindow(self.popup_hwnd) };
        }
    }
}

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<PopupState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<PopupState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

fn scale(px: i32, dpi: u32) -> i32 {
    ((px as f32) * (dpi as f32 / 96.0)).round() as i32
}

unsafe extern "system" fn autocomplete_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let (changed, need_track) = {
                    let mut s = state.borrow_mut();
                    let hit = s.row_at(x, y);
                    let changed = hit != s.hovered;
                    s.hovered = hit;
                    if hit.is_some() {
                        s.selected = hit;
                    }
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
        WM_LBUTTONDOWN => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut s = state.borrow_mut();
                s.pressed = s.row_at(x, y);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let selection = {
                    let mut s = state.borrow_mut();
                    let pressed = s.pressed.take();
                    match (pressed, s.row_at(x, y)) {
                        (Some(a), Some(b)) if a == b => Some((s.main_hwnd, a)),
                        _ => None,
                    }
                };
                if let Some((main_hwnd, idx)) = selection {
                    let _ = unsafe {
                        PostMessageW(
                            Some(main_hwnd),
                            WM_APP_AUTOCOMPLETE_SELECT,
                            WPARAM(idx),
                            LPARAM(0),
                        )
                    };
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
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

unsafe extern "system" fn autocomplete_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    dw_ref_data: usize,
) -> LRESULT {
    let popup_hwnd = HWND(dw_ref_data as *mut c_void);

    match msg {
        WM_CHAR => {
            if wparam.0 == 0x1B {
                if let Some(state) = get_state(popup_hwnd) {
                    let mut s = state.borrow_mut();
                    if s.suppress_esc_char {
                        s.suppress_esc_char = false;
                        return LRESULT(0);
                    }
                }
            }
        }
        WM_KEYDOWN => {
            let visible =
                !popup_hwnd.0.is_null() && unsafe { IsWindowVisible(popup_hwnd) }.as_bool();
            if visible {
                if let Some(state) = get_state(popup_hwnd) {
                    if wparam.0 == usize::from(VK_DOWN.0) {
                        {
                            let mut s = state.borrow_mut();
                            s.move_selection(1);
                            s.render_layered();
                        }
                        let _ = unsafe {
                            SetWindowPos(
                                popup_hwnd,
                                Some(HWND_TOPMOST),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                            )
                        };
                        return LRESULT(0);
                    }
                    if wparam.0 == usize::from(VK_UP.0) {
                        {
                            let mut s = state.borrow_mut();
                            s.move_selection(-1);
                            s.render_layered();
                        }
                        return LRESULT(0);
                    }
                    if wparam.0 == usize::from(VK_ESCAPE.0) {
                        {
                            let mut s = state.borrow_mut();
                            s.suppress_esc_char = true;
                            s.items.clear();
                            s.selected = None;
                            s.hovered = None;
                            s.pressed = None;
                        }
                        let _ = unsafe { ShowWindow(popup_hwnd, SW_HIDE) };
                        return LRESULT(0);
                    }
                    if wparam.0 == usize::from(VK_RETURN.0) {
                        let selected = {
                            let s = state.borrow();
                            s.selected.map(|idx| (s.main_hwnd, idx))
                        };
                        if let Some((main_hwnd, idx)) = selected {
                            let _ = unsafe {
                                PostMessageW(
                                    Some(main_hwnd),
                                    WM_APP_AUTOCOMPLETE_SELECT,
                                    WPARAM(idx),
                                    LPARAM(0),
                                )
                            };
                            return LRESULT(0);
                        }
                        {
                            let mut s = state.borrow_mut();
                            s.items.clear();
                            s.selected = None;
                            s.hovered = None;
                            s.pressed = None;
                        }
                        let _ = unsafe { ShowWindow(popup_hwnd, SW_HIDE) };
                    }
                }
            }
        }
        WM_KILLFOCUS => {
            if let Some(state) = get_state(popup_hwnd) {
                let mut s = state.borrow_mut();
                s.items.clear();
                s.selected = None;
                s.hovered = None;
                s.pressed = None;
            }
            if !popup_hwnd.0.is_null() {
                let _ = unsafe { ShowWindow(popup_hwnd, SW_HIDE) };
            }
        }
        WM_NCDESTROY => {
            let _ = unsafe {
                RemoveWindowSubclass(hwnd, Some(autocomplete_edit_subclass_proc), uid_subclass)
            };
        }
        _ => {}
    }

    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_newtab_links;

    #[test]
    fn filters_quick_links_and_appends_search_suggestion() {
        let links = default_newtab_links();
        let items = build_suggestions("git", &links, "duckduckgo");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].kind, SuggestionKind::Url);
        assert_eq!(items[0].label, "GitHub");
        assert_eq!(items[0].target, "https://github.com");
        assert_eq!(items[1].kind, SuggestionKind::Search);
        assert_eq!(items[1].label, "git — Search with DuckDuckGo");
        assert_eq!(items[1].target, "https://duckduckgo.com/?q=git");
    }

    #[test]
    fn query_with_no_link_match_returns_search_suggestion_only() {
        let links = default_newtab_links();
        let items = build_suggestions("hello world", &links, "duckduckgo");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, SuggestionKind::Search);
        assert_eq!(items[0].label, "hello world — Search with DuckDuckGo");
        assert_eq!(items[0].target, "https://duckduckgo.com/?q=hello+world");
    }

    #[test]
    fn suppresses_empty_scheme_and_overlong_inputs() {
        let links = default_newtab_links();
        assert!(build_suggestions("", &links, "duckduckgo").is_empty());
        assert!(build_suggestions("   ", &links, "duckduckgo").is_empty());
        assert!(build_suggestions("https://github.com", &links, "duckduckgo").is_empty());
        assert!(build_suggestions("http://example.com", &links, "duckduckgo").is_empty());
        assert!(build_suggestions("myna://settings", &links, "duckduckgo").is_empty());
        let long_url = "a".repeat(201);
        assert!(build_suggestions(&long_url, &links, "duckduckgo").is_empty());
    }

    #[test]
    fn caps_total_suggestions_at_eight() {
        let links: Vec<QuickLink> = (0..12)
            .map(|i| QuickLink {
                title: format!("Site {i}"),
                url: format!("https://site{i}.example.com"),
            })
            .collect();
        let items = build_suggestions("site", &links, "google");
        assert_eq!(items.len(), 8);
        assert_eq!(items[7].kind, SuggestionKind::Search);
        assert_eq!(items[7].label, "site — Search with Google");
    }
}
