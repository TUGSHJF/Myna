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
    GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_CONTROL, VK_DOWN,
    VK_ESCAPE, VK_MENU, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, IsWindowVisible, KillTimer,
    LoadCursorW, PostMessageW, RegisterClassExW, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, UpdateLayeredWindow, GWLP_USERDATA, HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, ULW_ALPHA, WM_APP, WM_CHAR,
    WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::config::OmniboxFiltersConfig;
use crate::omnibox::{
    build_omnibox_suggestions, fetch_ddg_suggestions, should_show_omnibox, DdgSuggestionCache,
    OmniboxFilter, OmniboxQueryContext, OmniboxSection, OmniboxSuggestion, DDG_DEBOUNCE_MS,
};
use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::popup_menu::monitor_work_area;
use crate::ui::theme::EffectiveTheme;
use crate::ui::theme_palette::{palette_for, scale_alpha};

pub const WM_APP_AUTOCOMPLETE_SELECT: u32 = WM_APP + 21;
const WM_APP_DDG_FETCH_DONE: u32 = WM_APP + 41;
const TIMER_DDG_DEBOUNCE: usize = 1;

const AUTOCOMPLETE_SUBCLASS_ID: usize = 2;
const MAX_CARD_HEIGHT_PX: i32 = 420;

static REGISTER_AUTOCOMPLETE_CLASS: Once = Once::new();

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutocompleteAction {
    ActivateRow(usize),
    DeleteHistory(i64),
    ToggleFilter(OmniboxFilter),
    OpenSearchSettings,
    RefreshDdg,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitTarget {
    Row(usize),
    DeleteHistory(usize),
    Chip(OmniboxFilter),
    Gear,
}

#[derive(Clone, Copy)]
struct SectionHeaderLayout {
    top_y: f32,
    height: f32,
    label: &'static str,
}

#[derive(Clone, Copy)]
struct RowLayout {
    rect: [f32; 4],
    delete_rect: Option<[f32; 4]>,
}

struct DdgFetchResult {
    generation: u64,
    query: String,
    suggestions: Vec<String>,
}

struct PopupState {
    main_hwnd: HWND,
    hwnd: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    raw_query: String,
    filters: OmniboxFiltersConfig,
    items: Vec<OmniboxSuggestion>,
    selected: Option<usize>,
    focused_chip: Option<OmniboxFilter>,
    hovered: Option<HitTarget>,
    pressed: Option<HitTarget>,
    tracking_mouse: bool,
    shadow: i32,
    card_w: i32,
    card_h: i32,
    total_w: i32,
    total_h: i32,
    screen_x: i32,
    screen_y: i32,
    body_top: f32,
    body_h: f32,
    content_h: f32,
    scroll_y: f32,
    footer_rect: [f32; 4],
    chip_rects: [(OmniboxFilter, [f32; 4]); 3],
    gear_rect: [f32; 4],
    headers: Vec<SectionHeaderLayout>,
    rows: Vec<RowLayout>,
    pending_action: Option<AutocompleteAction>,
    suppress_char_mask: u8, // bit 0 = ESC, bit 1 = TAB
    empty_from_backspace: bool,
    ddg_cache: DdgSuggestionCache,
    ddg_generation: u64,
    pending_ddg_query: Option<String>,
    ddg_enabled: bool,
}

impl PopupState {
    fn max_scroll(&self) -> f32 {
        (self.content_h - self.body_h).max(0.0)
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<HitTarget> {
        let cx = self.shadow as f32;
        if x < cx || x > cx + self.card_w as f32 {
            return None;
        }
        if point_in_rect(x, y, self.gear_rect) {
            return Some(HitTarget::Gear);
        }
        for &(filter, rect) in &self.chip_rects {
            if point_in_rect(x, y, rect) {
                return Some(HitTarget::Chip(filter));
            }
        }
        if y < self.body_top || y > self.body_top + self.body_h {
            return None;
        }
        let vy = y + self.scroll_y;
        for (idx, row) in self.rows.iter().enumerate() {
            if let Some(del) = row.delete_rect {
                if point_in_rect(x, vy, del) {
                    return Some(HitTarget::DeleteHistory(idx));
                }
            }
            if point_in_rect(x, vy, row.rect) {
                return Some(HitTarget::Row(idx));
            }
        }
        None
    }

    fn ensure_selected_visible(&mut self) {
        let Some(idx) = self.selected else {
            return;
        };
        let Some(row) = self.rows.get(idx) else {
            return;
        };
        let top = row.rect[1];
        let bottom = top + row.rect[3];
        let vis_top = self.body_top + self.scroll_y;
        let vis_bot = vis_top + self.body_h;
        if top < vis_top {
            self.scroll_y = (top - self.body_top).clamp(0.0, self.max_scroll());
        } else if bottom > vis_bot {
            self.scroll_y = (bottom - self.body_h - self.body_top).clamp(0.0, self.max_scroll());
        }
    }

    fn move_selection(&mut self, delta: isize) {
        self.focused_chip = None;
        if self.items.is_empty() {
            self.selected = None;
            return;
        }
        let len = self.items.len();
        self.selected = match (self.selected, delta > 0) {
            (None, true) => Some(0),
            (None, false) => Some(len - 1),
            (Some(idx), true) => Some((idx + 1) % len),
            (Some(idx), false) => Some(if idx == 0 { len - 1 } else { idx - 1 }),
        };
        self.ensure_selected_visible();
    }

    fn cycle_chip(&mut self, backwards: bool) {
        const ORDER: [OmniboxFilter; 3] = [
            OmniboxFilter::History,
            OmniboxFilter::Bookmarks,
            OmniboxFilter::Tabs,
        ];
        self.focused_chip = match self.focused_chip {
            None => Some(if backwards { ORDER[2] } else { ORDER[0] }),
            Some(cur) => {
                let pos = ORDER.iter().position(|&f| f == cur).unwrap_or(0);
                if backwards {
                    if pos == 0 {
                        None
                    } else {
                        Some(ORDER[pos - 1])
                    }
                } else if pos + 1 >= ORDER.len() {
                    None
                } else {
                    Some(ORDER[pos + 1])
                }
            }
        };
    }

    fn recompute_geometry(&mut self, anchor_rect: RECT) {
        let dpi = self.dpi;
        let pad_x = scale(6, dpi);
        let pad_y = scale(6, dpi);
        let row_h = scale(40, dpi);
        let header_h = scale(28, dpi);
        let footer_h = scale(28, dpi);
        let divider_h = scale(1, dpi);
        let shadow = scale(8, dpi);

        let anchor_w = (anchor_rect.right - anchor_rect.left).max(scale(320, dpi));
        let card_w = anchor_w;

        self.headers.clear();
        self.rows.clear();

        let rx = (shadow + pad_x) as f32;
        let rw = (card_w - pad_x * 2) as f32;
        let del_size = scale(20, dpi) as f32;
        let del_pad = scale(8, dpi) as f32;

        let body_top = (shadow + pad_y) as f32;
        let mut cur_y = body_top;
        let mut last_section: Option<OmniboxSection> = None;

        for item in &self.items {
            if last_section != Some(item.section) {
                last_section = Some(item.section);
                if let Some(label) = item.section.header_label() {
                    self.headers.push(SectionHeaderLayout {
                        top_y: cur_y,
                        height: header_h as f32,
                        label,
                    });
                    cur_y += header_h as f32;
                }
            }
            let delete_rect =
                if item.section == OmniboxSection::History && item.history_id.is_some() {
                    Some([
                        rx + rw - del_pad - del_size,
                        cur_y + (row_h as f32 - del_size) * 0.5,
                        del_size,
                        del_size,
                    ])
                } else {
                    None
                };
            self.rows.push(RowLayout {
                rect: [rx, cur_y, rw, row_h as f32],
                delete_rect,
            });
            cur_y += row_h as f32;
        }

        let content_h = (cur_y - body_top).max(row_h as f32);
        let max_card_h = scale(MAX_CARD_HEIGHT_PX, dpi);
        let chrome_h = pad_y * 2 + divider_h + footer_h;
        let max_body_h = (max_card_h - chrome_h).max(row_h);
        let body_h_i32 = (content_h.round() as i32).min(max_body_h);
        let card_h = chrome_h + body_h_i32;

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
        self.body_top = body_top;
        self.body_h = body_h_i32 as f32;
        self.content_h = content_h;
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());

        let fy = (shadow + pad_y + body_h_i32 + divider_h) as f32;
        let fh = footer_h as f32;
        self.footer_rect = [rx, fy, rw, fh];

        let gear_size = scale(22, dpi) as f32;
        self.gear_rect = [
            rx + rw - scale(4, dpi) as f32 - gear_size,
            fy + (fh - gear_size) * 0.5,
            gear_size,
            gear_size,
        ];

        let label_reserve = scale(112, dpi) as f32;
        let chip_h = scale(20, dpi) as f32;
        let chip_y = fy + (fh - chip_h) * 0.5;
        let chip_gap = scale(6, dpi) as f32;
        let mut cx = rx + scale(8, dpi) as f32 + label_reserve;
        let specs = [
            (OmniboxFilter::History, scale(74, dpi) as f32),
            (OmniboxFilter::Bookmarks, scale(82, dpi) as f32),
            (OmniboxFilter::Tabs, scale(62, dpi) as f32),
        ];
        for (i, (kind, w)) in specs.into_iter().enumerate() {
            let max_w = (self.gear_rect[0] - chip_gap - cx).max(0.0);
            let actual_w = w.min(max_w);
            self.chip_rects[i] = (kind, [cx, chip_y, actual_w, chip_h]);
            cx += actual_w + chip_gap;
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

        let body_bot = self.body_top + self.body_h;

        // Section headers
        for hdr in &self.headers {
            let hy = hdr.top_y - self.scroll_y;
            if hy + hdr.height <= self.body_top || hy >= body_bot {
                continue;
            }
            canvas.draw_text_ellipsized(
                hdr.label,
                [cx + 16.0 * dpi_scale, hy, cw - 32.0 * dpi_scale, hdr.height],
                12.0 * dpi_scale,
                palette.text_muted,
                true,
            );
        }

        // Suggestion rows (40px height, 20x20 icon, bold 10pt title + 9pt muted subtitle)
        let icon_size = 20.0 * dpi_scale;
        let pad_x = 12.0 * dpi_scale;
        let icon_gap = 10.0 * dpi_scale;
        let item_radius = 8.0 * dpi_scale;
        let query = self.raw_query.trim();

        for (idx, (item, layout)) in self.items.iter().zip(self.rows.iter()).enumerate() {
            let ry = layout.rect[1] - self.scroll_y;
            if ry + layout.rect[3] <= self.body_top || ry >= body_bot {
                continue;
            }
            let row = [layout.rect[0], ry, layout.rect[2], layout.rect[3]];
            let is_top_match = item.section == OmniboxSection::TopMatch;
            let is_active = self.selected == Some(idx)
                || self.hovered == Some(HitTarget::Row(idx))
                || self.hovered == Some(HitTarget::DeleteHistory(idx));

            if is_active {
                let fill = if is_top_match {
                    palette.top_match_bg
                } else {
                    palette.tab_hover
                };
                canvas.rounded_rect_fill(row, item_radius, &[fill]);
                canvas.rounded_rect_stroke(
                    row,
                    item_radius,
                    scale_alpha(
                        palette.address_focus_border,
                        if is_top_match { 0.80 } else { 0.55 },
                    ),
                    1.0 * dpi_scale,
                );
            } else if is_top_match {
                canvas.rounded_rect_fill(
                    row,
                    item_radius,
                    &[scale_alpha(palette.top_match_bg, 0.72)],
                );
            }

            let icon_x = row[0] + pad_x;
            let icon_y = row[1] + (row[3] - icon_size) * 0.5;
            let glyph = match item.section {
                OmniboxSection::TopMatch | OmniboxSection::Tabs | OmniboxSection::QuickLinks => {
                    Glyph::Globe
                }
                OmniboxSection::Typed => match item.subtitle {
                    Some(_) => Glyph::Globe,
                    None => Glyph::Search,
                },
                OmniboxSection::Bookmarks => Glyph::Star,
                OmniboxSection::History => Glyph::Clock,
                OmniboxSection::SearchSuggestions => Glyph::Search,
            };
            let icon_color =
                if is_top_match || item.section == OmniboxSection::Bookmarks || is_active {
                    palette.address_focus_border
                } else {
                    palette.icon_neutral
                };
            canvas.draw_glyph(glyph, icon_x, icon_y, icon_size, icon_color);

            let text_x = icon_x + icon_size + icon_gap;
            let mut right_edge = row[0] + row[2] - pad_x;
            if is_top_match {
                let badge_w = 68.0 * dpi_scale;
                let badge_x = right_edge - badge_w;
                canvas.draw_text_styled(
                    "Top Match",
                    [badge_x, row[1], badge_w, row[3]],
                    11.5 * dpi_scale,
                    palette.text_muted,
                    false,
                    false,
                );
                right_edge = badge_x - 8.0 * dpi_scale;
            } else if let Some(del_rect) = layout.delete_rect {
                let dr = [
                    del_rect[0],
                    del_rect[1] - self.scroll_y,
                    del_rect[2],
                    del_rect[3],
                ];
                let del_hovered = self.hovered == Some(HitTarget::DeleteHistory(idx));
                if del_hovered {
                    canvas.rounded_rect_fill(dr, dr[2] * 0.5, &[palette.win_close_hover]);
                }
                let x_size = 11.0 * dpi_scale;
                canvas.draw_glyph(
                    Glyph::Close,
                    dr[0] + (dr[2] - x_size) * 0.5,
                    dr[1] + (dr[3] - x_size) * 0.5,
                    x_size,
                    if del_hovered {
                        palette.icon_on_accent
                    } else {
                        palette.text_muted
                    },
                );
                right_edge = dr[0] - 6.0 * dpi_scale;
            }

            let text_w = (right_edge - text_x).max(0.0);
            if text_w > 12.0 {
                if let Some(sub) = item.subtitle.as_deref() {
                    let top_h = row[3] * 0.54;
                    let bot_h = row[3] - top_h;
                    canvas.draw_text_highlighted(
                        &item.title,
                        [text_x, row[1] + 2.0 * dpi_scale, text_w, top_h],
                        13.0 * dpi_scale,
                        palette.popup_text,
                        palette.popup_text,
                        true,
                        query,
                    );
                    canvas.draw_text_highlighted(
                        sub,
                        [text_x, row[1] + top_h - 1.0 * dpi_scale, text_w, bot_h],
                        11.5 * dpi_scale,
                        palette.text_muted,
                        palette.popup_text,
                        false,
                        query,
                    );
                } else {
                    canvas.draw_text_highlighted(
                        &item.title,
                        [text_x, row[1], text_w, row[3]],
                        13.0 * dpi_scale,
                        palette.popup_text,
                        palette.popup_text,
                        true,
                        query,
                    );
                }
            }
        }

        // Scrollbar thumb when rows overflow 420px
        let max_scroll = self.max_scroll();
        if max_scroll > 0.0 && self.content_h > 0.0 {
            let track_w = 4.0 * dpi_scale;
            let track_x = cx + cw - track_w - 3.0 * dpi_scale;
            let thumb_h = ((self.body_h / self.content_h) * self.body_h).max(20.0 * dpi_scale);
            let thumb_y = self.body_top + (self.scroll_y / max_scroll) * (self.body_h - thumb_h);
            canvas.rounded_rect_fill(
                [track_x, thumb_y, track_w, thumb_h],
                track_w * 0.5,
                &[palette.scrollbar_thumb],
            );
        }

        // Footer divider & 28px filter chips strip
        let div_y = self.footer_rect[1] - 1.0;
        canvas.draw_line(
            cx + 10.0 * dpi_scale,
            div_y,
            cx + cw - 10.0 * dpi_scale,
            div_y,
            palette.popup_divider,
            1.0,
        );

        let [fx, fy, _fw, fh] = self.footer_rect;
        canvas.draw_text_ellipsized(
            "Filter your search:",
            [fx + 8.0 * dpi_scale, fy, 110.0 * dpi_scale, fh],
            11.5 * dpi_scale,
            palette.text_muted,
            false,
        );

        for &(filter, rect) in &self.chip_rects {
            if rect[2] <= 0.0 {
                continue;
            }
            let active = match filter {
                OmniboxFilter::History => self.filters.history,
                OmniboxFilter::Bookmarks => self.filters.bookmarks,
                OmniboxFilter::Tabs => self.filters.tabs,
            };
            let focused = self.focused_chip == Some(filter);
            let hovered = self.hovered == Some(HitTarget::Chip(filter));
            let radius = rect[3] * 0.5;
            if active {
                canvas.rounded_rect_fill(rect, radius, &palette.accent_gradient);
            } else if hovered {
                canvas.rounded_rect_fill(rect, radius, &[palette.tab_hover]);
            }
            if focused {
                canvas.rounded_rect_stroke(
                    rect,
                    radius,
                    palette.address_focus_border,
                    1.5 * dpi_scale,
                );
            } else if !active {
                canvas.rounded_rect_stroke(rect, radius, palette.pill_border, 1.0 * dpi_scale);
            }

            let fg = if active {
                palette.icon_on_accent
            } else {
                palette.text_muted
            };
            let g = match filter {
                OmniboxFilter::History => Glyph::Clock,
                OmniboxFilter::Bookmarks => Glyph::Star,
                OmniboxFilter::Tabs => Glyph::Tab,
            };
            let gsize = 11.0 * dpi_scale;
            let gx = rect[0] + 7.0 * dpi_scale;
            let gy = rect[1] + (rect[3] - gsize) * 0.5;
            canvas.draw_glyph(g, gx, gy, gsize, fg);
            let lbl = match filter {
                OmniboxFilter::History => "History",
                OmniboxFilter::Bookmarks => "Favorites",
                OmniboxFilter::Tabs => "Tabs",
            };
            let tx = gx + gsize + 4.0 * dpi_scale;
            let tw = (rect[0] + rect[2] - 6.0 * dpi_scale - tx).max(0.0);
            canvas.draw_text_ellipsized(
                lbl,
                [tx, rect[1], tw, rect[3]],
                11.0 * dpi_scale,
                fg,
                active,
            );
        }

        // Right-side gear button -> myna://settings -> Search
        let gear_hovered = self.hovered == Some(HitTarget::Gear);
        if gear_hovered {
            canvas.rounded_rect_fill(
                self.gear_rect,
                self.gear_rect[2] * 0.5,
                &[palette.tab_hover],
            );
        }
        let gsize = 14.0 * dpi_scale;
        canvas.draw_glyph(
            Glyph::Gear,
            self.gear_rect[0] + (self.gear_rect[2] - gsize) * 0.5,
            self.gear_rect[1] + (self.gear_rect[3] - gsize) * 0.5,
            gsize,
            if gear_hovered {
                palette.address_focus_border
            } else {
                palette.text_muted
            },
        );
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
            raw_query: String::new(),
            filters: OmniboxFiltersConfig::default(),
            items: Vec::new(),
            selected: None,
            focused_chip: None,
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
            body_top: 0.0,
            body_h: 0.0,
            content_h: 0.0,
            scroll_y: 0.0,
            footer_rect: [0.0; 4],
            chip_rects: [
                (OmniboxFilter::History, [0.0; 4]),
                (OmniboxFilter::Bookmarks, [0.0; 4]),
                (OmniboxFilter::Tabs, [0.0; 4]),
            ],
            gear_rect: [0.0; 4],
            headers: Vec::new(),
            rows: Vec::new(),
            pending_action: None,
            suppress_char_mask: 0,
            empty_from_backspace: false,
            ddg_cache: DdgSuggestionCache::new(),
            ddg_generation: 0,
            pending_ddg_query: None,
            ddg_enabled: true,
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

    pub fn update_omnibox(
        &self,
        ctx: &OmniboxQueryContext<'_>,
        schedule_ddg_fetch: bool,
        anchor_rect: RECT,
        effective: EffectiveTheme,
        dpi: u32,
    ) {
        if !should_show_omnibox(ctx.raw_input) {
            self.hide();
            return;
        }
        let empty_from_bs = self.state.borrow().empty_from_backspace;
        if ctx.raw_input.trim().is_empty() && empty_from_bs {
            self.hide();
            return;
        }

        let trimmed = ctx.raw_input.trim();
        let cached_ddg = if ctx.show_search_suggestions {
            self.state.borrow_mut().ddg_cache.get(trimmed)
        } else {
            None
        };
        let effective_ddg = cached_ddg.as_deref().unwrap_or(ctx.ddg_suggestions);

        let merged_ctx = OmniboxQueryContext {
            ddg_suggestions: effective_ddg,
            ..*ctx
        };
        let items = build_omnibox_suggestions(&merged_ctx);
        if items.is_empty() {
            self.hide();
            return;
        }

        let (sx, sy, tw, th, need_timer) = {
            let mut s = self.state.borrow_mut();
            s.effective = effective;
            s.dpi = dpi;
            s.raw_query = ctx.raw_input.to_string();
            s.filters = ctx.filters.clone();
            s.ddg_enabled = ctx.show_search_suggestions;
            s.items = items;
            s.selected = Some(0);
            s.hovered = None;
            s.pressed = None;
            s.scroll_y = 0.0;
            s.empty_from_backspace = false;

            let need_timer =
                schedule_ddg_fetch && ctx.show_search_suggestions && cached_ddg.is_none();
            if need_timer {
                s.ddg_generation = s.ddg_generation.wrapping_add(1);
                s.pending_ddg_query = Some(trimmed.to_string());
            } else if !ctx.show_search_suggestions {
                s.pending_ddg_query = None;
            }

            s.recompute_geometry(anchor_rect);
            s.render_layered();
            (s.screen_x, s.screen_y, s.total_w, s.total_h, need_timer)
        };

        if need_timer {
            unsafe {
                SetTimer(
                    Some(self.popup_hwnd),
                    TIMER_DDG_DEBOUNCE,
                    DDG_DEBOUNCE_MS,
                    None,
                );
            }
        }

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

    pub fn cached_ddg_for(&self, raw_input: &str) -> Vec<String> {
        self.state
            .borrow_mut()
            .ddg_cache
            .get(raw_input.trim())
            .unwrap_or_default()
    }

    pub fn take_pending_action(&self) -> Option<AutocompleteAction> {
        self.state.borrow_mut().pending_action.take()
    }

    pub fn suggestion_at(&self, index: usize) -> Option<OmniboxSuggestion> {
        self.state.borrow().items.get(index).cloned()
    }

    pub fn hide(&self) {
        if !self.popup_hwnd.0.is_null() {
            let _ = unsafe { KillTimer(Some(self.popup_hwnd), TIMER_DDG_DEBOUNCE) };
            {
                let mut s = self.state.borrow_mut();
                s.items.clear();
                s.headers.clear();
                s.rows.clear();
                s.selected = None;
                s.focused_chip = None;
                s.hovered = None;
                s.pressed = None;
                s.pending_ddg_query = None;
            }
            let _ = unsafe { ShowWindow(self.popup_hwnd, SW_HIDE) };
        }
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
            let _ = unsafe { KillTimer(Some(self.popup_hwnd), TIMER_DDG_DEBOUNCE) };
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

fn point_in_rect(x: f32, y: f32, rect: [f32; 4]) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

fn dispatch_action(s: &mut PopupState, action: AutocompleteAction) {
    let wparam = match &action {
        AutocompleteAction::ActivateRow(idx) => *idx,
        _ => usize::MAX,
    };
    let main_hwnd = s.main_hwnd;
    s.pending_action = Some(action);
    let _ = unsafe {
        PostMessageW(
            Some(main_hwnd),
            WM_APP_AUTOCOMPLETE_SELECT,
            WPARAM(wparam),
            LPARAM(0),
        )
    };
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
        WM_TIMER => {
            if wparam.0 == TIMER_DDG_DEBOUNCE {
                let _ = unsafe { KillTimer(Some(hwnd), TIMER_DDG_DEBOUNCE) };
                if let Some(state) = get_state(hwnd) {
                    let job = {
                        let mut s = state.borrow_mut();
                        if !s.ddg_enabled {
                            None
                        } else {
                            s.pending_ddg_query
                                .take()
                                .map(|q| (hwnd.0 as usize, s.ddg_generation, q))
                        }
                    };
                    if let Some((raw_hwnd, gen, query)) = job {
                        std::thread::spawn(move || {
                            let suggestions = fetch_ddg_suggestions(&query);
                            let res = Box::new(DdgFetchResult {
                                generation: gen,
                                query,
                                suggestions,
                            });
                            let ptr = Box::into_raw(res) as isize;
                            let target = HWND(raw_hwnd as *mut c_void);
                            if unsafe {
                                PostMessageW(
                                    Some(target),
                                    WM_APP_DDG_FETCH_DONE,
                                    WPARAM(0),
                                    LPARAM(ptr),
                                )
                            }
                            .is_err()
                            {
                                drop(unsafe { Box::from_raw(ptr as *mut DdgFetchResult) });
                            }
                        });
                    }
                }
                return LRESULT(0);
            }
        }
        WM_APP_DDG_FETCH_DONE => {
            if lparam.0 != 0 {
                let res = *unsafe { Box::from_raw(lparam.0 as *mut DdgFetchResult) };
                if let Some(state) = get_state(hwnd) {
                    let mut s = state.borrow_mut();
                    s.ddg_cache.insert(&res.query, res.suggestions);
                    if s.ddg_generation == res.generation
                        && s.raw_query.trim().eq_ignore_ascii_case(res.query.trim())
                        && unsafe { IsWindowVisible(hwnd) }.as_bool()
                    {
                        dispatch_action(&mut s, AutocompleteAction::RefreshDdg);
                    }
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            if let Some(state) = get_state(hwnd) {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let mut s = state.borrow_mut();
                let step = 40.0 * (s.dpi as f32 / 96.0).max(1.0);
                if delta > 0 {
                    s.scroll_y = (s.scroll_y - step).max(0.0);
                } else if delta < 0 {
                    s.scroll_y = (s.scroll_y + step).min(s.max_scroll());
                }
                s.render_layered();
            }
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
                    if let Some(HitTarget::Row(idx)) = hit {
                        s.selected = Some(idx);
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
                s.pressed = s.hit_test(x, y);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut s = state.borrow_mut();
                let pressed = s.pressed.take();
                let hit = s.hit_test(x, y);
                if let (Some(a), Some(b)) = (pressed, hit) {
                    if a == b {
                        match a {
                            HitTarget::Row(idx) => {
                                dispatch_action(&mut s, AutocompleteAction::ActivateRow(idx));
                            }
                            HitTarget::DeleteHistory(idx) => {
                                if let Some(hid) = s.items.get(idx).and_then(|it| it.history_id) {
                                    dispatch_action(&mut s, AutocompleteAction::DeleteHistory(hid));
                                }
                            }
                            HitTarget::Chip(filter) => {
                                dispatch_action(&mut s, AutocompleteAction::ToggleFilter(filter));
                            }
                            HitTarget::Gear => {
                                dispatch_action(&mut s, AutocompleteAction::OpenSearchSettings);
                            }
                        }
                    }
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_DDG_DEBOUNCE) };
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
            if wparam.0 == 0x1B || wparam.0 == 0x09 {
                if let Some(state) = get_state(popup_hwnd) {
                    let mut s = state.borrow_mut();
                    let bit = if wparam.0 == 0x1B { 1 } else { 2 };
                    if (s.suppress_char_mask & bit) != 0 {
                        s.suppress_char_mask &= !bit;
                        return LRESULT(0);
                    }
                }
            }
        }
        WM_KEYDOWN => {
            if wparam.0 == usize::from(VK_BACK.0) {
                if let Some(state) = get_state(popup_hwnd) {
                    state.borrow_mut().empty_from_backspace = true;
                }
            } else if wparam.0 != usize::from(VK_SHIFT.0)
                && wparam.0 != usize::from(VK_CONTROL.0)
                && wparam.0 != usize::from(VK_MENU.0)
            {
                if let Some(state) = get_state(popup_hwnd) {
                    state.borrow_mut().empty_from_backspace = false;
                }
            }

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
                    if wparam.0 == usize::from(VK_TAB.0) {
                        let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0;
                        let alt = unsafe { GetKeyState(i32::from(VK_MENU.0)) } < 0;
                        if !ctrl && !alt {
                            let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
                            let mut s = state.borrow_mut();
                            s.suppress_char_mask |= 2;
                            s.cycle_chip(shift);
                            s.render_layered();
                            return LRESULT(0);
                        }
                    }
                    if wparam.0 == usize::from(VK_SPACE.0) {
                        let focused = state.borrow().focused_chip;
                        if let Some(filter) = focused {
                            let mut s = state.borrow_mut();
                            dispatch_action(&mut s, AutocompleteAction::ToggleFilter(filter));
                            return LRESULT(0);
                        }
                    }
                    if wparam.0 == usize::from(VK_ESCAPE.0) {
                        {
                            let mut s = state.borrow_mut();
                            s.suppress_char_mask |= 1;
                            s.items.clear();
                            s.headers.clear();
                            s.rows.clear();
                            s.selected = None;
                            s.focused_chip = None;
                            s.hovered = None;
                            s.pressed = None;
                        }
                        let _ = unsafe { ShowWindow(popup_hwnd, SW_HIDE) };
                        return LRESULT(0);
                    }
                    if wparam.0 == usize::from(VK_RETURN.0) {
                        let (chip_focus, selected) = {
                            let s = state.borrow();
                            (s.focused_chip, s.selected)
                        };
                        if let Some(filter) = chip_focus {
                            let mut s = state.borrow_mut();
                            dispatch_action(&mut s, AutocompleteAction::ToggleFilter(filter));
                            return LRESULT(0);
                        }
                        if let Some(idx) = selected {
                            let mut s = state.borrow_mut();
                            dispatch_action(&mut s, AutocompleteAction::ActivateRow(idx));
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
                s.headers.clear();
                s.rows.clear();
                s.selected = None;
                s.focused_chip = None;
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
    use crate::config::{default_newtab_links, OmniboxFiltersConfig};

    #[test]
    fn quick_links_serve_as_fallback_and_caps_total_rows() {
        let links = default_newtab_links();
        let filters = OmniboxFiltersConfig::default();
        let rows = build_omnibox_suggestions(&OmniboxQueryContext {
            raw_input: "g",
            search_engine: "duckduckgo",
            tabs: &[],
            bookmarks: &[],
            history: &[],
            ddg_suggestions: &[],
            quick_links: &links,
            show_search_suggestions: true,
            filters: &filters,
        });
        assert_eq!(rows[0].section, OmniboxSection::TopMatch);
        assert_eq!(rows[1].section, OmniboxSection::Typed);
        assert!(rows.len() >= 4);
        assert_eq!(rows[2].section, OmniboxSection::QuickLinks);
    }
}
