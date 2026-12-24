use std::cell::{Cell, RefCell};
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
    ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, UpdateLayeredWindow, GWLP_USERDATA, IDC_ARROW, MSG, SW_SHOW,
    ULW_ALPHA, WA_INACTIVE, WM_ACTIVATE, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::extensions::{
    deduplicate_extensions, remove_extension_files, save_extensions, ExtensionEntry,
};
use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::popup_menu::{compute_popup_position, monitor_work_area};
use crate::ui::theme::EffectiveTheme;
use crate::ui::theme_palette::{palette_for, scale_alpha};
use crate::webview::{BrowserWebView, EnvironmentExtensions};

static REGISTER_EXT_POPUP_CLASS: Once = Once::new();

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitTarget {
    ManageHeader,
    ManageEmpty,
    OpenFullFooter,
    RowPin(usize),
    RowToggle(usize),
    RowRemove(usize),
    Row(usize),
}

#[derive(Clone, Copy)]
struct RowRects {
    row: [f32; 4],
    icon: [f32; 4],
    pin: [f32; 4],
    toggle: [f32; 4],
    remove: [f32; 4],
}

struct PopupLayout {
    card_w: i32,
    card_h: i32,
    shadow: i32,
    total_w: i32,
    total_h: i32,
    screen_x: i32,
    screen_y: i32,
    header_rect: [f32; 4],
    manage_header_rect: [f32; 4],
    top_divider_y: f32,
    list_rect: [f32; 4],
    manage_empty_rect: [f32; 4],
    bottom_divider_y: f32,
    footer_rect: [f32; 4],
    row_h: f32,
    row_gap: f32,
}

struct ExtensionsPopupState {
    hwnd: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    webview: Option<BrowserWebView>,
    entries: Vec<ExtensionEntry>,
    duplicate_warning: bool,
    layout: PopupLayout,
    rows: Vec<RowRects>,
    first_visible: usize,
    max_first_visible: usize,
    visible_capacity: usize,
    hovered: Option<HitTarget>,
    pressed: Option<HitTarget>,
    tracking_mouse: bool,
    open_manage: bool,
    busy: bool,
    done: bool,
}

impl ExtensionsPopupState {
    fn recompute_rows(&mut self) {
        let dpi_scale = (self.dpi as f32 / 96.0).max(1.0);
        let [lx, ly, lw, _lh] = self.layout.list_rect;
        let row_h = self.layout.row_h;
        let row_gap = self.layout.row_gap;

        self.max_first_visible = self.entries.len().saturating_sub(self.visible_capacity);
        self.first_visible = self.first_visible.min(self.max_first_visible);

        let sb_pad = if self.max_first_visible > 0 {
            8.0 * dpi_scale
        } else {
            0.0
        };
        let row_w = (lw - sb_pad).max(120.0);
        let icon_size = 20.0 * dpi_scale;
        let pin_size = 16.0 * dpi_scale;
        let toggle_w = 34.0 * dpi_scale;
        let toggle_h = 18.0 * dpi_scale;
        let remove_size = 16.0 * dpi_scale;
        let pad_x = 8.0 * dpi_scale;
        let ctrl_gap = 6.0 * dpi_scale;

        self.rows.clear();
        let mut vis_idx = 0usize;
        for (i, _) in self.entries.iter().enumerate() {
            if i < self.first_visible || i >= self.first_visible + self.visible_capacity {
                self.rows.push(RowRects {
                    row: [0.0; 4],
                    icon: [0.0; 4],
                    pin: [0.0; 4],
                    toggle: [0.0; 4],
                    remove: [0.0; 4],
                });
                continue;
            }
            let ry = ly + vis_idx as f32 * (row_h + row_gap);
            vis_idx += 1;

            let icon = [
                lx + pad_x,
                ry + (row_h - icon_size) * 0.5,
                icon_size,
                icon_size,
            ];
            let remove = [
                lx + row_w - pad_x - remove_size,
                ry + (row_h - remove_size) * 0.5,
                remove_size,
                remove_size,
            ];
            let toggle = [
                remove[0] - ctrl_gap - toggle_w,
                ry + (row_h - toggle_h) * 0.5,
                toggle_w,
                toggle_h,
            ];
            let pin = [
                toggle[0] - ctrl_gap - pin_size,
                ry + (row_h - pin_size) * 0.5,
                pin_size,
                pin_size,
            ];
            self.rows.push(RowRects {
                row: [lx, ry, row_w, row_h],
                icon,
                pin,
                toggle,
                remove,
            });
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<HitTarget> {
        if point_in_rect(x, y, self.layout.manage_header_rect) {
            return Some(HitTarget::ManageHeader);
        }
        if point_in_rect(x, y, self.layout.footer_rect) {
            return Some(HitTarget::OpenFullFooter);
        }
        if self.entries.is_empty() {
            if point_in_rect(x, y, self.layout.manage_empty_rect) {
                return Some(HitTarget::ManageEmpty);
            }
            return None;
        }
        if point_in_rect(x, y, self.layout.list_rect) {
            let end = (self.first_visible + self.visible_capacity).min(self.rows.len());
            for (i, row) in self
                .rows
                .iter()
                .enumerate()
                .take(end)
                .skip(self.first_visible)
            {
                if point_in_rect(x, y, row.remove) {
                    return Some(HitTarget::RowRemove(i));
                }
                if point_in_rect(x, y, row.toggle) {
                    return Some(HitTarget::RowToggle(i));
                }
                if point_in_rect(x, y, row.pin) {
                    return Some(HitTarget::RowPin(i));
                }
                if point_in_rect(x, y, row.row) {
                    return Some(HitTarget::Row(i));
                }
            }
        }
        None
    }

    fn render(&self) {
        let Some(screen_dc) = (unsafe {
            let dc = GetDC(None);
            if dc.0.is_null() {
                None
            } else {
                Some(dc)
            }
        }) else {
            return;
        };
        let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        if mem_dc.0.is_null() {
            unsafe { ReleaseDC(None, screen_dc) };
            return;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: self.layout.total_w,
                biHeight: -self.layout.total_h,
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
            let byte_len = (self.layout.total_w * self.layout.total_h * 4) as usize;
            unsafe { std::ptr::write_bytes(bits as *mut u8, 0, byte_len) };
            let old_obj = unsafe { SelectObject(mem_dc, dib.into()) };

            if let Some(canvas) = unsafe {
                GraphicsCanvas::from_pargb_bits(
                    self.layout.total_w,
                    self.layout.total_h,
                    bits as *mut u8,
                )
            } {
                self.paint_card(&canvas);
            }

            let pt_dst = POINT {
                x: self.layout.screen_x,
                y: self.layout.screen_y,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE {
                cx: self.layout.total_w,
                cy: self.layout.total_h,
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
        let cx = self.layout.shadow as f32;
        let cy = self.layout.shadow as f32;
        let cw = self.layout.card_w as f32;
        let ch = self.layout.card_h as f32;
        let radius = 12.0 * dpi_scale;

        // Soft layered drop shadow matching PopupMenu (D.1).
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
        canvas.rounded_rect_stroke(card_rect, radius, palette.pill_border, 1.0 * dpi_scale);

        // 1) Header row: "Extensions" (bold, 10pt) + [Manage...] pill button
        let [hx, hy, _hw, hh] = self.layout.header_rect;
        let title_w = (self.layout.manage_header_rect[0] - hx - 8.0 * dpi_scale).max(40.0);
        canvas.draw_text_styled(
            if self.duplicate_warning {
                "Extensions (dup removed)"
            } else {
                "Extensions"
            },
            [hx + 6.0 * dpi_scale, hy, title_w, hh],
            13.5 * dpi_scale,
            if self.duplicate_warning {
                palette.tab_active_border
            } else {
                palette.popup_text
            },
            true,
            false,
        );
        draw_pill_button(
            canvas,
            self.layout.manage_header_rect,
            "Manage...",
            11.5 * dpi_scale,
            self.hovered == Some(HitTarget::ManageHeader),
            self.pressed == Some(HitTarget::ManageHeader),
            palette,
            dpi_scale,
        );

        // 2) Top divider
        let div_pad = 12.0 * dpi_scale;
        canvas.draw_line(
            cx + div_pad,
            self.layout.top_divider_y,
            cx + cw - div_pad,
            self.layout.top_divider_y,
            palette.popup_divider,
            1.0,
        );

        // 3) Body: empty state or scrollable extension rows
        let [lx, ly, lw, lh] = self.layout.list_rect;
        if self.entries.is_empty() {
            let msg_rect = [lx, ly + 8.0 * dpi_scale, lw, 22.0 * dpi_scale];
            canvas.draw_text_styled(
                "No extensions installed.",
                msg_rect,
                12.5 * dpi_scale,
                palette.text_muted,
                false,
                true,
            );
            draw_pill_button(
                canvas,
                self.layout.manage_empty_rect,
                "Manage...",
                12.0 * dpi_scale,
                self.hovered == Some(HitTarget::ManageEmpty),
                self.pressed == Some(HitTarget::ManageEmpty),
                palette,
                dpi_scale,
            );
        } else {
            let item_radius = 8.0 * dpi_scale;
            let end = (self.first_visible + self.visible_capacity).min(self.entries.len());
            for i in self.first_visible..end {
                let entry = &self.entries[i];
                let row = self.rows[i];
                let row_hovered = matches!(
                    self.hovered,
                    Some(
                        HitTarget::Row(idx)
                            | HitTarget::RowPin(idx)
                            | HitTarget::RowToggle(idx)
                            | HitTarget::RowRemove(idx)
                    ) if idx == i
                );
                if row_hovered {
                    canvas.rounded_rect_fill(row.row, item_radius, &[palette.tab_hover]);
                }

                // 20x20 puzzle badge in accent_gradient
                let [ix, iy, iw, ih] = row.icon;
                canvas.rounded_rect_fill(row.icon, 6.0 * dpi_scale, &palette.accent_gradient);
                let gsize = 12.0 * dpi_scale;
                canvas.draw_glyph(
                    Glyph::Puzzle,
                    ix + (iw - gsize) * 0.5,
                    iy + (ih - gsize) * 0.5,
                    gsize,
                    palette.icon_on_accent,
                );

                // Name (bold, 10pt) + Version (9pt muted)
                let text_x = ix + iw + 8.0 * dpi_scale;
                let text_w = (row.pin[0] - 6.0 * dpi_scale - text_x).max(30.0);
                let name_fg = if entry.enabled {
                    palette.popup_text
                } else {
                    palette.text_muted
                };
                canvas.draw_text_styled(
                    &entry.name,
                    [
                        text_x,
                        row.row[1] + 4.0 * dpi_scale,
                        text_w,
                        18.0 * dpi_scale,
                    ],
                    13.0 * dpi_scale,
                    name_fg,
                    true,
                    false,
                );
                canvas.draw_text(
                    &format!("v{}", entry.version),
                    [
                        text_x,
                        row.row[1] + 21.0 * dpi_scale,
                        text_w,
                        15.0 * dpi_scale,
                    ],
                    11.5 * dpi_scale,
                    palette.text_muted,
                );

                // Pin button (16x16, outline when unpinned, accent gradient filled when pinned)
                let [px, py, pw, ph] = row.pin;
                let pin_hovered = self.hovered == Some(HitTarget::RowPin(i));
                if pin_hovered {
                    canvas.rounded_rect_fill(row.pin, pw * 0.5, &[palette.tab_hover]);
                }
                let pin_size = 13.0 * dpi_scale;
                let pin_gx = px + (pw - pin_size) * 0.5;
                let pin_gy = py + (ph - pin_size) * 0.5;
                if entry.pinned {
                    canvas.draw_pin_filled(pin_gx, pin_gy, pin_size, &palette.accent_gradient);
                } else {
                    canvas.draw_glyph(Glyph::Pin, pin_gx, pin_gy, pin_size, palette.text_muted);
                }

                // Toggle pill (accent_gradient when enabled, outline when disabled)
                let [tx, ty, tw, th] = row.toggle;
                let tr = th * 0.5;
                let toggle_hovered = self.hovered == Some(HitTarget::RowToggle(i));
                if entry.enabled {
                    canvas.rounded_rect_fill(row.toggle, tr, &palette.accent_gradient);
                    if toggle_hovered {
                        canvas.rounded_rect_fill(row.toggle, tr, &[0x28FF_FFFF]);
                    }
                    let knob = (th - 4.0 * dpi_scale).max(8.0);
                    let kx = tx + tw - knob - 2.0 * dpi_scale;
                    let ky = ty + (th - knob) * 0.5;
                    canvas.rounded_rect_fill([kx, ky, knob, knob], knob * 0.5, &[0xFFFF_FFFF]);
                } else {
                    if toggle_hovered {
                        canvas.rounded_rect_fill(row.toggle, tr, &[palette.tab_hover]);
                    }
                    canvas.rounded_rect_stroke(
                        row.toggle,
                        tr,
                        palette.pill_border,
                        1.25 * dpi_scale,
                    );
                    let knob = (th - 4.0 * dpi_scale).max(8.0);
                    let kx = tx + 2.0 * dpi_scale;
                    let ky = ty + (th - knob) * 0.5;
                    canvas.rounded_rect_fill(
                        [kx, ky, knob, knob],
                        knob * 0.5,
                        &[palette.text_muted],
                    );
                }

                // Small 16x16 remove button (#FF4DA6 hover)
                let [rx, ry, rw, rh] = row.remove;
                let rem_hovered = self.hovered == Some(HitTarget::RowRemove(i));
                let rem_pressed = self.pressed == Some(HitTarget::RowRemove(i)) && rem_hovered;
                if rem_pressed {
                    canvas.rounded_rect_fill(row.remove, rw * 0.5, &[0xCCFF_4DA6]);
                } else if rem_hovered {
                    canvas.rounded_rect_fill(row.remove, rw * 0.5, &[palette.win_close_hover]);
                }
                let x_size = 9.0 * dpi_scale;
                let x_fg = if rem_hovered {
                    palette.icon_on_accent
                } else {
                    palette.text_muted
                };
                canvas.draw_glyph(
                    Glyph::Close,
                    rx + (rw - x_size) * 0.5,
                    ry + (rh - x_size) * 0.5,
                    x_size,
                    x_fg,
                );
            }

            if self.max_first_visible > 0 {
                let track_w = 4.0 * dpi_scale;
                let track_x = lx + lw - track_w;
                let total_slots = self.entries.len() as f32;
                let vis_slots = self.visible_capacity as f32;
                let thumb_h = ((vis_slots / total_slots) * lh).max(20.0 * dpi_scale);
                let thumb_y = ly
                    + (self.first_visible as f32 / self.max_first_visible as f32) * (lh - thumb_h);
                canvas.rounded_rect_fill(
                    [track_x, ly, track_w, lh],
                    track_w * 0.5,
                    &[scale_alpha(palette.scrollbar_track, 0.4)],
                );
                canvas.rounded_rect_fill(
                    [track_x, thumb_y, track_w, thumb_h],
                    track_w * 0.5,
                    &[palette.scrollbar_thumb],
                );
            }
        }

        // 4) Bottom divider + "Open full Extensions..." link-styled footer button
        canvas.draw_line(
            cx + div_pad,
            self.layout.bottom_divider_y,
            cx + cw - div_pad,
            self.layout.bottom_divider_y,
            palette.popup_divider,
            1.0,
        );
        let footer_hovered = self.hovered == Some(HitTarget::OpenFullFooter);
        let footer_pressed = self.pressed == Some(HitTarget::OpenFullFooter) && footer_hovered;
        if footer_pressed {
            canvas.rounded_rect_fill(
                self.layout.footer_rect,
                8.0 * dpi_scale,
                &[palette.btn_pressed],
            );
        } else if footer_hovered {
            canvas.rounded_rect_fill(
                self.layout.footer_rect,
                8.0 * dpi_scale,
                &[palette.tab_hover],
            );
        }
        canvas.draw_text_styled(
            "Open full Extensions...",
            self.layout.footer_rect,
            12.0 * dpi_scale,
            if footer_hovered {
                palette.popup_text
            } else {
                palette.tab_active_border
            },
            footer_hovered,
            true,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pill_button(
    canvas: &GraphicsCanvas,
    rect: [f32; 4],
    label: &str,
    font_px: f32,
    hovered: bool,
    pressed: bool,
    palette: &crate::ui::theme_palette::CandyPalette,
    dpi_scale: f32,
) {
    let radius = rect[3] * 0.5;
    if pressed && hovered {
        canvas.rounded_rect_fill(rect, radius, &[palette.btn_pressed]);
    } else if hovered {
        canvas.rounded_rect_fill(rect, radius, &[palette.tab_hover]);
    }
    canvas.rounded_rect_stroke(rect, radius, palette.pill_border, 1.0 * dpi_scale);
    canvas.draw_text_styled(
        label,
        rect,
        font_px,
        if hovered {
            palette.popup_text
        } else {
            palette.text_muted
        },
        false,
        true,
    );
}

pub struct ExtensionsPopup;

impl ExtensionsPopup {
    /// Shows the Candy extensions dropdown anchored below `anchor_rect`.
    /// Returns `true` if the user clicked "Manage..." or "Open full Extensions..." so the
    /// caller can immediately launch `MynaExtensionsDialog` after the dropdown closes.
    pub fn show(
        parent: HWND,
        anchor_rect: RECT,
        webview: Option<BrowserWebView>,
        entries: &mut Vec<ExtensionEntry>,
        effective: EffectiveTheme,
        dpi: u32,
    ) -> bool {
        let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
            return false;
        };

        let class_name = w!("MynaExtensionsPopup");
        REGISTER_EXT_POPUP_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(ext_popup_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            unsafe { RegisterClassExW(&wc) };
        });

        let (deduped, removed) = deduplicate_extensions(entries);
        let had_duplicates = !removed.is_empty();
        if had_duplicates {
            *entries = deduped.clone();
            let _ = save_extensions(&deduped);
        }

        let work = monitor_work_area(parent);
        let (layout, visible_capacity) =
            compute_popup_layout(anchor_rect, deduped.len(), work, dpi);

        let Ok(popup) = (unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class_name,
                w!(""),
                WS_POPUP,
                layout.screen_x,
                layout.screen_y,
                layout.total_w,
                layout.total_h,
                Some(parent),
                None,
                Some(hinstance.into()),
                None,
            )
        }) else {
            return false;
        };

        let mut initial = ExtensionsPopupState {
            hwnd: popup,
            effective,
            dpi,
            webview,
            entries: deduped,
            duplicate_warning: had_duplicates,
            layout,
            rows: Vec::new(),
            first_visible: 0,
            max_first_visible: 0,
            visible_capacity,
            hovered: None,
            pressed: None,
            tracking_mouse: false,
            open_manage: false,
            busy: false,
            done: false,
        };
        initial.recompute_rows();

        let state = Rc::new(RefCell::new(initial));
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

        let open_manage = state.borrow().open_manage;
        *entries = state.borrow().entries.clone();
        let _ = unsafe { DestroyWindow(popup) };
        open_manage
    }
}

fn compute_popup_layout(
    anchor: RECT,
    entry_count: usize,
    work: RECT,
    dpi: u32,
) -> (PopupLayout, usize) {
    let shadow = scale(8, dpi);
    let pad = scale(8, dpi);
    let card_w = scale(280, dpi);
    let max_card_h = scale(360, dpi);
    let header_h = scale(32, dpi);
    let div_h = scale(9, dpi);
    let footer_h = scale(30, dpi);
    let row_h = scale(40, dpi);
    let row_gap = scale(4, dpi);

    let chrome_h = pad * 2 + header_h + div_h * 2 + footer_h;
    let max_body_h = (max_card_h - chrome_h).max(row_h);

    let (body_h, visible_capacity) = if entry_count == 0 {
        (scale(76, dpi), 1usize)
    } else {
        let mut cap = 1usize;
        while cap < entry_count {
            let next = cap + 1;
            let next_h = next as i32 * row_h + (next as i32 - 1) * row_gap;
            if next_h > max_body_h {
                break;
            }
            cap = next;
        }
        let h = cap as i32 * row_h + (cap as i32 - 1) * row_gap;
        (h, cap)
    };

    let card_h = (chrome_h + body_h).min(max_card_h);
    let total_w = card_w + shadow * 2;
    let total_h = card_h + shadow * 2;

    let (card_x, card_y) = compute_popup_position(anchor, card_w, card_h, work, dpi);
    let screen_x = card_x - shadow;
    let screen_y = card_y - shadow;

    let inner_x = (shadow + pad) as f32;
    let inner_w = (card_w - pad * 2) as f32;
    let mut y = (shadow + pad) as f32;

    let header_rect = [inner_x, y, inner_w, header_h as f32];
    let manage_w = scale(74, dpi) as f32;
    let manage_h = scale(24, dpi) as f32;
    let manage_header_rect = [
        inner_x + inner_w - manage_w,
        y + (header_h as f32 - manage_h) * 0.5,
        manage_w,
        manage_h,
    ];
    y += header_h as f32;

    let top_divider_y = y + (div_h as f32) * 0.5;
    y += div_h as f32;

    let list_rect = [inner_x, y, inner_w, body_h as f32];
    let empty_btn_w = scale(104, dpi) as f32;
    let empty_btn_h = scale(28, dpi) as f32;
    let manage_empty_rect = [
        inner_x + (inner_w - empty_btn_w) * 0.5,
        y + scale(36, dpi) as f32,
        empty_btn_w,
        empty_btn_h,
    ];
    y += body_h as f32;

    let bottom_divider_y = y + (div_h as f32) * 0.5;
    y += div_h as f32;

    let footer_rect = [inner_x, y, inner_w, footer_h as f32];

    (
        PopupLayout {
            card_w,
            card_h,
            shadow,
            total_w,
            total_h,
            screen_x,
            screen_y,
            header_rect,
            manage_header_rect,
            top_divider_y,
            list_rect,
            manage_empty_rect,
            bottom_divider_y,
            footer_rect,
            row_h: row_h as f32,
            row_gap: row_gap as f32,
        },
        visible_capacity,
    )
}

fn handle_toggle_row(state: &Rc<RefCell<ExtensionsPopupState>>, idx: usize) {
    let (wv_opt, ext_id, new_enabled) = {
        let mut s = state.borrow_mut();
        if s.busy || idx >= s.entries.len() {
            return;
        }
        s.busy = true;
        (
            s.webview.clone(),
            s.entries[idx].id.clone(),
            !s.entries[idx].enabled,
        )
    };

    let mut ok = true;
    if let Some(wv) = wv_opt {
        let flag = Rc::new(Cell::new(false));
        let ok_cell = Rc::new(Cell::new(true));
        let flag_cb = Rc::clone(&flag);
        let ok_cb = Rc::clone(&ok_cell);
        EnvironmentExtensions::set_extension_enabled(&wv, &ext_id, new_enabled, move |res| {
            ok_cb.set(res.is_ok());
            flag_cb.set(true);
        });
        pump_until_ready(state, &flag);
        ok = ok_cell.get();
    }

    let mut s = state.borrow_mut();
    s.busy = false;
    if ok {
        if let Some(entry) = s.entries.get_mut(idx) {
            entry.enabled = new_enabled;
        }
        let _ = save_extensions(&s.entries);
        s.duplicate_warning = false;
    }
    s.render();
}

fn handle_remove_row(state: &Rc<RefCell<ExtensionsPopupState>>, idx: usize) {
    let (wv_opt, entry) = {
        let mut s = state.borrow_mut();
        if s.busy || idx >= s.entries.len() {
            return;
        }
        s.busy = true;
        (s.webview.clone(), s.entries[idx].clone())
    };

    if let Some(wv) = wv_opt {
        let flag = Rc::new(Cell::new(false));
        let flag_cb = Rc::clone(&flag);
        EnvironmentExtensions::remove_extension(&wv, &entry.id, move |_| {
            flag_cb.set(true);
        });
        pump_until_ready(state, &flag);
    }

    let _ = remove_extension_files(&entry);
    let mut s = state.borrow_mut();
    s.busy = false;
    if idx < s.entries.len() {
        s.entries.remove(idx);
        s.hovered = None;
        s.recompute_rows();
        let _ = save_extensions(&s.entries);
        s.duplicate_warning = false;
    }
    s.render();
}

fn pump_until_ready(state: &Rc<RefCell<ExtensionsPopupState>>, flag: &Rc<Cell<bool>>) {
    let mut msg = MSG::default();
    while !flag.get() && !state.borrow().done {
        let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if res.0 <= 0 {
            break;
        }
        let _ = unsafe { TranslateMessage(&msg) };
        unsafe { DispatchMessageW(&msg) };
    }
}

fn point_in_rect(x: f32, y: f32, rect: [f32; 4]) -> bool {
    x >= rect[0] && x <= rect[0] + rect[2] && y >= rect[1] && y <= rect[1] + rect[3]
}

fn scale(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32) / 96
}

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<ExtensionsPopupState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
        as *const Rc<RefCell<ExtensionsPopupState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn ext_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                if let Some(state) = get_state(hwnd) {
                    state.borrow_mut().done = true;
                }
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            if let Some(state) = get_state(hwnd) {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let mut s = state.borrow_mut();
                if s.max_first_visible > 0 {
                    if delta > 0 {
                        s.first_visible = s.first_visible.saturating_sub(1);
                    } else if delta < 0 {
                        s.first_visible = (s.first_visible + 1).min(s.max_first_visible);
                    }
                    s.recompute_rows();
                    s.render();
                }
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
                    state.borrow().render();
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
                state.borrow().render();
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let hit = state.borrow().hit_test(x, y);
                state.borrow_mut().pressed = hit;
                if hit.is_some() {
                    unsafe { SetCapture(hwnd) };
                    state.borrow().render();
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
                state.borrow().render();

                if let Some(target) = fire {
                    match target {
                        HitTarget::ManageHeader
                        | HitTarget::ManageEmpty
                        | HitTarget::OpenFullFooter => {
                            let mut s = state.borrow_mut();
                            s.open_manage = true;
                            s.done = true;
                        }
                        HitTarget::RowPin(idx) => {
                            let changed = {
                                let mut s = state.borrow_mut();
                                if let Some(entry) = s.entries.get_mut(idx) {
                                    entry.pinned = !entry.pinned;
                                    let _ = save_extensions(&s.entries);
                                    s.duplicate_warning = false;
                                    true
                                } else {
                                    false
                                }
                            };
                            if changed {
                                state.borrow().render();
                                state.borrow_mut().done = true;
                            }
                        }
                        HitTarget::RowToggle(idx) => handle_toggle_row(&state, idx),
                        HitTarget::RowRemove(idx) => handle_remove_row(&state, idx),
                        HitTarget::Row(_) => {}
                    }
                }
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                if let Some(state) = get_state(hwnd) {
                    if !state.borrow().busy {
                        state.borrow_mut().done = true;
                    }
                }
                return LRESULT(0);
            }
        }
        WM_KILLFOCUS => {
            if let Some(state) = get_state(hwnd) {
                if !state.borrow().busy {
                    state.borrow_mut().done = true;
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<ExtensionsPopupState>>;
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
    fn dropdown_bounds_respect_max_height_and_empty_state() {
        let anchor = RECT {
            left: 900,
            top: 40,
            right: 934,
            bottom: 74,
        };
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };

        let (empty_layout, cap_empty) = compute_popup_layout(anchor, 0, work, 96);
        assert_eq!(empty_layout.card_w, 280);
        assert!(empty_layout.card_h <= 360);
        assert_eq!(cap_empty, 1);

        let (many_layout, cap_many) = compute_popup_layout(anchor, 12, work, 96);
        assert_eq!(many_layout.card_w, 280);
        assert!(many_layout.card_h <= 360);
        assert_eq!(cap_many, 6);
        assert_eq!(
            many_layout.screen_x + many_layout.shadow + many_layout.card_w,
            anchor.right
        );
    }
}
