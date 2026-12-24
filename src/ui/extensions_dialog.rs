use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Once;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EndPaint, InvalidateRect, ScreenToClient, SelectObject, HDC, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
    FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, LoadCursorW, RegisterClassExW, SetForegroundWindow,
    SetWindowLongPtrW, ShowWindow, TranslateMessage, GWLP_USERDATA, HTCAPTION, HTCLIENT, IDC_ARROW,
    MSG, SW_SHOW, WM_CLOSE, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WNDCLASSEXW, WS_CLIPCHILDREN, WS_POPUP,
};

use crate::extensions::{
    install_from_crx, install_from_folder, remove_extension_files, resolve_extension_dir,
    save_extensions, ExtensionEntry,
};
use crate::ui::apply_owner_window_icons;
use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::popup_menu::monitor_work_area;
use crate::ui::theme::{apply_title_bar_dark_mode, apply_window_dwm_frame, EffectiveTheme};
use crate::ui::theme_palette::{palette_for, scale_alpha};
use crate::ui::window_dpi;
use crate::util::to_wide;
use crate::webview::{BrowserWebView, EnvironmentExtensions};

static REGISTER_EXT_CLASS: Once = Once::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HitTarget {
    Close,
    RowCheck(usize),
    RowPin(usize),
    RowRemove(usize),
    Row(usize),
    InstallCrx,
    InstallFolder,
    CloseBtn,
}

struct RowLayout {
    rect: [f32; 4],
    check_rect: [f32; 4],
    pin_rect: [f32; 4],
    remove_rect: [f32; 4],
}

struct DialogLayout {
    width: i32,
    height: i32,
    header_h: i32,
    close_rect: [f32; 4],
    list_rect: [f32; 4],
    install_crx_rect: [f32; 4],
    install_folder_rect: [f32; 4],
    close_btn_rect: [f32; 4],
    status_rect: [f32; 4],
    row_h: f32,
    row_gap: f32,
}

struct ExtensionsDialogState {
    dlg: HWND,
    effective: EffectiveTheme,
    dpi: u32,
    entries: Vec<ExtensionEntry>,
    webview: Option<BrowserWebView>,
    layout: DialogLayout,
    rows: Vec<RowLayout>,
    scroll_y: f32,
    max_scroll: f32,
    hovered: Option<HitTarget>,
    pressed: Option<HitTarget>,
    tracking_mouse: bool,
    status_msg: Option<(String, bool)>,
    busy: bool,
    done: bool,
}

impl ExtensionsDialogState {
    fn recompute_rows(&mut self) {
        let dpi_scale = (self.dpi as f32 / 96.0).max(1.0);
        let [lx, ly, lw, lh] = self.layout.list_rect;
        let row_h = self.layout.row_h;
        let gap = self.layout.row_gap;
        let total_h = if self.entries.is_empty() {
            0.0
        } else {
            self.entries.len() as f32 * row_h + (self.entries.len() - 1) as f32 * gap
        };
        self.max_scroll = (total_h - lh).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll);

        let sb_pad = if self.max_scroll > 0.0 {
            10.0 * dpi_scale
        } else {
            0.0
        };
        let row_w = (lw - sb_pad).max(120.0);
        let check_size = 20.0 * dpi_scale;
        let pin_size = 28.0 * dpi_scale;
        let remove_w = 76.0 * dpi_scale;
        let remove_h = 28.0 * dpi_scale;
        let pad_x = 12.0 * dpi_scale;
        let gap_x = 8.0 * dpi_scale;

        self.rows.clear();
        let mut y = ly - self.scroll_y;
        for _ in &self.entries {
            let check_rect = [
                lx + pad_x,
                y + (row_h - check_size) * 0.5,
                check_size,
                check_size,
            ];
            let remove_rect = [
                lx + row_w - pad_x - remove_w,
                y + (row_h - remove_h) * 0.5,
                remove_w,
                remove_h,
            ];
            let pin_rect = [
                remove_rect[0] - gap_x - pin_size,
                y + (row_h - pin_size) * 0.5,
                pin_size,
                pin_size,
            ];
            self.rows.push(RowLayout {
                rect: [lx, y, row_w, row_h],
                check_rect,
                pin_rect,
                remove_rect,
            });
            y += row_h + gap;
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<HitTarget> {
        if point_in_rect(x, y, self.layout.close_rect) {
            return Some(HitTarget::Close);
        }
        if point_in_rect(x, y, self.layout.install_crx_rect) {
            return Some(HitTarget::InstallCrx);
        }
        if point_in_rect(x, y, self.layout.install_folder_rect) {
            return Some(HitTarget::InstallFolder);
        }
        if point_in_rect(x, y, self.layout.close_btn_rect) {
            return Some(HitTarget::CloseBtn);
        }
        if point_in_rect(x, y, self.layout.list_rect) {
            for (i, row) in self.rows.iter().enumerate() {
                if point_in_rect(x, y, row.check_rect) {
                    return Some(HitTarget::RowCheck(i));
                }
                if point_in_rect(x, y, row.pin_rect) {
                    return Some(HitTarget::RowPin(i));
                }
                if point_in_rect(x, y, row.remove_rect) {
                    return Some(HitTarget::RowRemove(i));
                }
                if point_in_rect(x, y, row.rect) {
                    return Some(HitTarget::Row(i));
                }
            }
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
        let text_color = palette.address_text;
        let title_px = 16.0 * dpi_scale;
        let body_px = 13.5 * dpi_scale;
        let sub_px = 11.5 * dpi_scale;

        // 1) Base candy gradient
        canvas.fill_rect_gradient([0.0, 0.0, w, h], &palette.toolbar_gradient);

        // 2) List rows (drawn before top/bottom candy masks so scrolling clips cleanly)
        let [lx, ly, lw, lh] = self.layout.list_rect;
        if self.entries.is_empty() {
            canvas.draw_text_styled(
                "No extensions installed.",
                self.layout.list_rect,
                body_px,
                palette.text_muted,
                false,
                true,
            );
        } else {
            let row_radius = 12.0 * dpi_scale;
            let check_radius = 6.0 * dpi_scale;
            let pad_x = 12.0 * dpi_scale;
            for (i, row) in self.rows.iter().enumerate() {
                let [_rx, ry, _rw, rh] = row.rect;
                if ry + rh < ly || ry > ly + lh {
                    continue;
                }
                let entry = &self.entries[i];
                let row_hovered = matches!(
                    self.hovered,
                    Some(
                        HitTarget::Row(idx)
                            | HitTarget::RowCheck(idx)
                            | HitTarget::RowPin(idx)
                            | HitTarget::RowRemove(idx)
                    ) if idx == i
                );
                let row_bg = if row_hovered {
                    palette.tab_hover
                } else {
                    palette.tab_inactive
                };
                canvas.rounded_rect_fill(row.rect, row_radius, &[row_bg]);
                canvas.rounded_rect_stroke(
                    row.rect,
                    row_radius,
                    palette.pill_border,
                    1.0 * dpi_scale,
                );

                // Checkbox
                let [cx, cy, cw, ch] = row.check_rect;
                if entry.enabled {
                    canvas.rounded_rect_fill(
                        row.check_rect,
                        check_radius,
                        &palette.accent_gradient,
                    );
                    let ck = 12.0 * dpi_scale;
                    canvas.draw_glyph(
                        Glyph::Check,
                        cx + (cw - ck) * 0.5,
                        cy + (ch - ck) * 0.5,
                        ck,
                        palette.icon_on_accent,
                    );
                } else {
                    canvas.rounded_rect_fill(row.check_rect, check_radius, &[palette.address_bg]);
                    canvas.rounded_rect_stroke(
                        row.check_rect,
                        check_radius,
                        palette.pill_border,
                        1.25 * dpi_scale,
                    );
                }

                // Name + Version
                let text_x = cx + cw + 12.0 * dpi_scale;
                let text_w = (row.pin_rect[0] - pad_x - text_x).max(40.0);
                let name_color = if entry.enabled {
                    text_color
                } else {
                    palette.text_muted
                };
                canvas.draw_text_styled(
                    &entry.name,
                    [text_x, ry + 7.0 * dpi_scale, text_w, 20.0 * dpi_scale],
                    body_px,
                    name_color,
                    true,
                    false,
                );
                canvas.draw_text(
                    &format!("v{}", entry.version),
                    [text_x, ry + 27.0 * dpi_scale, text_w, 18.0 * dpi_scale],
                    sub_px,
                    palette.text_muted,
                );

                // Pin button
                let [px, py, pw, ph] = row.pin_rect;
                let pin_hovered = self.hovered == Some(HitTarget::RowPin(i));
                let pin_radius = pw * 0.5;
                if pin_hovered {
                    canvas.rounded_rect_fill(row.pin_rect, pin_radius, &[palette.tab_hover]);
                } else {
                    canvas.rounded_rect_stroke(
                        row.pin_rect,
                        pin_radius,
                        palette.pill_border,
                        1.0 * dpi_scale,
                    );
                }
                let psize = 15.0 * dpi_scale;
                let pgx = px + (pw - psize) * 0.5;
                let pgy = py + (ph - psize) * 0.5;
                if entry.pinned {
                    canvas.draw_pin_filled(pgx, pgy, psize, &palette.accent_gradient);
                } else {
                    canvas.draw_glyph(Glyph::Pin, pgx, pgy, psize, palette.text_muted);
                }

                // Remove button (subtle red-pink accent)
                let rem_hovered = self.hovered == Some(HitTarget::RowRemove(i));
                let rem_pressed = self.pressed == Some(HitTarget::RowRemove(i)) && rem_hovered;
                let rem_radius = row.remove_rect[3] * 0.5;
                if rem_pressed {
                    canvas.rounded_rect_fill(row.remove_rect, rem_radius, &[0xCCFF_4DA6]);
                } else if rem_hovered {
                    canvas.rounded_rect_fill(
                        row.remove_rect,
                        rem_radius,
                        &[palette.win_close_hover],
                    );
                } else {
                    canvas.rounded_rect_stroke(
                        row.remove_rect,
                        rem_radius,
                        0x99FF_4DA6,
                        1.0 * dpi_scale,
                    );
                }
                canvas.draw_text_styled(
                    "Remove",
                    row.remove_rect,
                    12.0 * dpi_scale,
                    if rem_hovered {
                        palette.icon_on_accent
                    } else {
                        0xFFFF_4DA6
                    },
                    false,
                    true,
                );
            }

            if self.max_scroll > 0.0 {
                let track_w = 5.0 * dpi_scale;
                let track_x = lx + lw - track_w;
                let total_h = lh + self.max_scroll;
                let thumb_h = ((lh / total_h) * lh).max(24.0 * dpi_scale);
                let thumb_y = ly + (self.scroll_y / self.max_scroll) * (lh - thumb_h);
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

        // 3) Header & Footer candy gradient masks (prevent scrolled rows bleeding out)
        canvas.fill_rect_gradient(
            [0.0, 0.0, w, self.layout.list_rect[1]],
            &palette.toolbar_gradient,
        );
        let footer_top = self.layout.list_rect[1] + self.layout.list_rect[3];
        canvas.fill_rect_gradient(
            [0.0, footer_top, w, (h - footer_top).max(1.0)],
            &palette.toolbar_gradient,
        );

        // Outer frame border + highlight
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

        // Header title + Close X
        canvas.draw_text_styled(
            "Extensions",
            [
                margin,
                0.0,
                w - margin * 2.0 - 36.0 * dpi_scale,
                self.layout.header_h as f32,
            ],
            title_px,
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
        let close_g = 12.0 * dpi_scale;
        let close_fg = if close_hovered {
            palette.icon_on_accent
        } else if self.effective.is_dark() {
            palette.icon_neutral
        } else {
            palette.address_text
        };
        canvas.draw_glyph(
            Glyph::Close,
            cx + (cw - close_g) * 0.5,
            cy + (ch - close_g) * 0.5,
            close_g,
            close_fg,
        );

        if let Some((msg, is_err)) = &self.status_msg {
            let color = if *is_err {
                0xFFFF_4DA6
            } else {
                palette.text_muted
            };
            canvas.draw_text(msg, self.layout.status_rect, sub_px, color);
        }

        // Bottom buttons: [Install from .crx…] [Install from folder…] [Close]
        draw_accent_button(
            &canvas,
            self.layout.install_crx_rect,
            "Install from .crx\u{2026}",
            12.5 * dpi_scale,
            self.hovered == Some(HitTarget::InstallCrx),
            self.pressed == Some(HitTarget::InstallCrx),
            palette,
            dpi_scale,
        );
        draw_outline_button(
            &canvas,
            self.layout.install_folder_rect,
            "Install from folder\u{2026}",
            12.5 * dpi_scale,
            self.hovered == Some(HitTarget::InstallFolder),
            self.pressed == Some(HitTarget::InstallFolder),
            palette,
            dpi_scale,
        );
        draw_outline_button(
            &canvas,
            self.layout.close_btn_rect,
            "Close",
            13.0 * dpi_scale,
            self.hovered == Some(HitTarget::CloseBtn),
            self.pressed == Some(HitTarget::CloseBtn),
            palette,
            dpi_scale,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_accent_button(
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
    canvas.rounded_rect_fill(rect, radius, &palette.accent_gradient);
    if pressed && hovered {
        canvas.rounded_rect_fill(rect, radius, &[palette.btn_pressed]);
    } else if hovered {
        canvas.rounded_rect_fill(rect, radius, &[0x30FF_FFFF]);
        canvas.rounded_rect_stroke(
            [rect[0] + 1.0, rect[1] + 1.0, rect[2] - 2.0, rect[3] - 2.0],
            radius - 1.0,
            0xCCFF_FFFF,
            1.25 * dpi_scale,
        );
    }
    canvas.draw_text_styled(label, rect, font_px, palette.icon_on_accent, true, true);
}

#[allow(clippy::too_many_arguments)]
fn draw_outline_button(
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
            palette.address_text
        } else {
            palette.text_muted
        },
        false,
        true,
    );
}

/// Opens the modal Candy Extensions manager dialog and persists changes to `extensions.json`.
pub fn show_extensions_dialog(
    owner: HWND,
    webview: Option<BrowserWebView>,
    entries: &mut Vec<ExtensionEntry>,
    effective: EffectiveTheme,
) {
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        return;
    };

    let class_name = w!("MynaExtensionsDialog");
    REGISTER_EXT_CLASS.call_once(|| {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(ext_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc) };
    });

    let dpi = window_dpi(owner);
    let layout = compute_layout(dpi);
    let mut owner_rect = RECT::default();
    let _ = unsafe { GetWindowRect(owner, &mut owner_rect) };
    let work = monitor_work_area(owner);
    let (x, y) = center_on_owner(owner_rect, layout.width, layout.height, work, dpi);

    let title = to_wide("Extensions");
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
        return;
    };

    apply_title_bar_dark_mode(dlg, effective.is_dark());
    apply_window_dwm_frame(dlg, true);
    apply_owner_window_icons(owner, dlg);

    let mut initial_state = ExtensionsDialogState {
        dlg,
        effective,
        dpi,
        entries: entries.clone(),
        webview,
        layout,
        rows: Vec::new(),
        scroll_y: 0.0,
        max_scroll: 0.0,
        hovered: None,
        pressed: None,
        tracking_mouse: false,
        status_msg: None,
        busy: false,
        done: false,
    };
    initial_state.recompute_rows();

    let state = Rc::new(RefCell::new(initial_state));
    let state_ptr = Box::into_raw(Box::new(Rc::clone(&state)));
    unsafe { SetWindowLongPtrW(dlg, GWLP_USERDATA, state_ptr as isize) };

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

    let _ = unsafe { EnableWindow(owner, true) };
    let _ = unsafe { SetForegroundWindow(owner) };
    let _ = unsafe { DestroyWindow(dlg) };

    *entries = state.borrow().entries.clone();
}

fn pump_until_ready(state: &Rc<RefCell<ExtensionsDialogState>>, flag: &Rc<Cell<bool>>) {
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

fn handle_install(state: &Rc<RefCell<ExtensionsDialogState>>, from_crx: bool) {
    let (dlg, wv_opt, already_busy) = {
        let mut s = state.borrow_mut();
        if s.busy {
            return;
        }
        s.busy = true;
        (s.dlg, s.webview.clone(), false)
    };
    let _ = already_busy;

    let picked = if from_crx {
        pick_crx_file(dlg)
    } else {
        pick_extension_folder(dlg)
    };
    let Some(source_path) = picked else {
        state.borrow_mut().busy = false;
        return;
    };

    let installed = if from_crx {
        install_from_crx(&source_path)
    } else {
        install_from_folder(&source_path)
    };

    let mut entry = match installed {
        Ok(e) => e,
        Err(err) => {
            let mut s = state.borrow_mut();
            s.busy = false;
            s.status_msg = Some((format!("{err}"), true));
            let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
            return;
        }
    };

    if let Some(wv) = wv_opt {
        if let Ok(folder) = resolve_extension_dir(&entry) {
            let flag = Rc::new(Cell::new(false));
            type AddExtensionResultCell = Rc<RefCell<Option<anyhow::Result<(String, String)>>>>;
            let res_cell: AddExtensionResultCell = Rc::new(RefCell::new(None));
            let flag_cb = Rc::clone(&flag);
            let res_cb = Rc::clone(&res_cell);
            EnvironmentExtensions::add_extension(&wv, &folder, move |res| {
                *res_cb.borrow_mut() = Some(res);
                flag_cb.set(true);
            });
            pump_until_ready(state, &flag);

            let res_taken = res_cell.borrow_mut().take();
            if let Some(res) = res_taken {
                match res {
                    Ok((wv2_id, wv2_name)) => {
                        if !wv2_id.is_empty() {
                            entry.id = wv2_id;
                        }
                        if !wv2_name.is_empty() && entry.name.starts_with("__MSG_") {
                            entry.name = wv2_name;
                        }
                    }
                    Err(err) => {
                        let _ = remove_extension_files(&entry);
                        let mut s = state.borrow_mut();
                        s.busy = false;
                        s.status_msg = Some((format!("{err}"), true));
                        let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
                        return;
                    }
                }
            }
        }
    }

    let name = entry.name.clone();
    let save_res = {
        let mut s = state.borrow_mut();
        s.entries.push(entry);
        s.recompute_rows();
        s.busy = false;
        save_extensions(&s.entries)
    };
    {
        let mut s = state.borrow_mut();
        s.status_msg = Some(match save_res {
            Ok(()) => (format!("Installed {name}"), false),
            Err(err) => (format!("Save failed: {err}"), true),
        });
    }
    let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
}

fn handle_toggle_row(state: &Rc<RefCell<ExtensionsDialogState>>, idx: usize) {
    let (dlg, wv_opt, ext_id, new_enabled) = {
        let mut s = state.borrow_mut();
        if s.busy || idx >= s.entries.len() {
            return;
        }
        s.busy = true;
        (
            s.dlg,
            s.webview.clone(),
            s.entries[idx].id.clone(),
            !s.entries[idx].enabled,
        )
    };

    let mut op_err: Option<String> = None;
    if let Some(wv) = wv_opt {
        let flag = Rc::new(Cell::new(false));
        let res_cell: Rc<RefCell<Option<anyhow::Result<()>>>> = Rc::new(RefCell::new(None));
        let flag_cb = Rc::clone(&flag);
        let res_cb = Rc::clone(&res_cell);
        EnvironmentExtensions::set_extension_enabled(&wv, &ext_id, new_enabled, move |res| {
            *res_cb.borrow_mut() = Some(res);
            flag_cb.set(true);
        });
        pump_until_ready(state, &flag);
        let res_taken = res_cell.borrow_mut().take();
        if let Some(Err(err)) = res_taken {
            op_err = Some(format!("{err}"));
        }
    }

    let mut s = state.borrow_mut();
    s.busy = false;
    if let Some(err) = op_err {
        s.status_msg = Some((err, true));
    } else if let Some(entry) = s.entries.get_mut(idx) {
        entry.enabled = new_enabled;
        let label = if new_enabled { "Enabled" } else { "Disabled" };
        let name = entry.name.clone();
        match save_extensions(&s.entries) {
            Ok(()) => s.status_msg = Some((format!("{label} {name}"), false)),
            Err(err) => s.status_msg = Some((format!("Save failed: {err}"), true)),
        }
    }
    let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
}

fn handle_pin_row(state: &Rc<RefCell<ExtensionsDialogState>>, idx: usize) {
    let dlg = {
        let mut s = state.borrow_mut();
        if s.busy || idx >= s.entries.len() {
            return;
        }
        s.entries[idx].pinned = !s.entries[idx].pinned;
        let label = if s.entries[idx].pinned {
            "Pinned"
        } else {
            "Unpinned"
        };
        let name = s.entries[idx].name.clone();
        match save_extensions(&s.entries) {
            Ok(()) => s.status_msg = Some((format!("{label} {name}"), false)),
            Err(err) => s.status_msg = Some((format!("Save failed: {err}"), true)),
        }
        s.dlg
    };
    let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
}

fn handle_remove_row(state: &Rc<RefCell<ExtensionsDialogState>>, idx: usize) {
    let (dlg, wv_opt, entry) = {
        let mut s = state.borrow_mut();
        if s.busy || idx >= s.entries.len() {
            return;
        }
        s.busy = true;
        (s.dlg, s.webview.clone(), s.entries[idx].clone())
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
        s.recompute_rows();
        match save_extensions(&s.entries) {
            Ok(()) => s.status_msg = Some((format!("Removed {}", entry.name), false)),
            Err(err) => s.status_msg = Some((format!("Save failed: {err}"), true)),
        }
    }
    let _ = unsafe { InvalidateRect(Some(dlg), None, false) };
}

fn pick_crx_file(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetOptions(FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST);
        let filters = [COMDLG_FILTERSPEC {
            pszName: w!("Chrome Extension (*.crx)"),
            pszSpec: w!("*.crx"),
        }];
        let _ = dialog.SetFileTypes(&filters);
        let _ = dialog.SetTitle(w!("Select Chrome Extension (.crx)"));
        if dialog.Show(Some(owner)).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
        path_str.map(PathBuf::from)
    }
}

fn pick_extension_folder(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
        let _ = dialog.SetTitle(w!("Select Unpacked Extension Folder"));
        if dialog.Show(Some(owner)).is_err() {
            return None;
        }
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
        path_str.map(PathBuf::from)
    }
}

fn compute_layout(dpi: u32) -> DialogLayout {
    let width = scale(520, dpi);
    let height = scale(440, dpi);
    let margin = scale(16, dpi) as f32;
    let header_h = scale(44, dpi);
    let close_size = scale(28, dpi) as f32;
    let close_rect = [
        width as f32 - scale(12, dpi) as f32 - close_size,
        (header_h as f32 - close_size) * 0.5,
        close_size,
        close_size,
    ];

    let footer_h = scale(60, dpi) as f32;
    let status_h = scale(18, dpi) as f32;
    let list_top = header_h as f32 + scale(8, dpi) as f32;
    let status_y = height as f32 - footer_h - status_h - scale(4, dpi) as f32;
    let list_h = (status_y - list_top - scale(6, dpi) as f32).max(120.0);
    let list_rect = [margin, list_top, width as f32 - margin * 2.0, list_h];
    let status_rect = [margin, status_y, width as f32 - margin * 2.0, status_h];

    let btn_h = scale(36, dpi) as f32;
    let btn_y = height as f32 - footer_h + (footer_h - btn_h) * 0.5 - scale(2, dpi) as f32;
    let crx_w = scale(148, dpi) as f32;
    let folder_w = scale(164, dpi) as f32;
    let close_w = scale(88, dpi) as f32;
    let gap = scale(10, dpi) as f32;

    let install_crx_rect = [margin, btn_y, crx_w, btn_h];
    let install_folder_rect = [margin + crx_w + gap, btn_y, folder_w, btn_h];
    let close_btn_rect = [width as f32 - margin - close_w, btn_y, close_w, btn_h];

    DialogLayout {
        width,
        height,
        header_h,
        close_rect,
        list_rect,
        install_crx_rect,
        install_folder_rect,
        close_btn_rect,
        status_rect,
        row_h: scale(54, dpi) as f32,
        row_gap: scale(8, dpi) as f32,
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

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<ExtensionsDialogState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) }
        as *const Rc<RefCell<ExtensionsDialogState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn ext_wnd_proc(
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
                    state.borrow_mut().done = true;
                }
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            if let Some(state) = get_state(hwnd) {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
                {
                    let mut s = state.borrow_mut();
                    let step = 36.0 * (s.dpi as f32 / 96.0).max(1.0);
                    s.scroll_y = (s.scroll_y - (delta / 120.0) * step).clamp(0.0, s.max_scroll);
                    s.recompute_rows();
                }
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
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
                if hit.is_some() {
                    state.borrow_mut().pressed = hit;
                    unsafe { SetCapture(hwnd) };
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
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
                        HitTarget::Close | HitTarget::CloseBtn => state.borrow_mut().done = true,
                        HitTarget::InstallCrx => handle_install(&state, true),
                        HitTarget::InstallFolder => handle_install(&state, false),
                        HitTarget::RowCheck(idx) => handle_toggle_row(&state, idx),
                        HitTarget::RowPin(idx) => handle_pin_row(&state, idx),
                        HitTarget::RowRemove(idx) => handle_remove_row(&state, idx),
                        HitTarget::Row(_) => {}
                    }
                }
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            if let Some(state) = get_state(hwnd) {
                state.borrow_mut().done = true;
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<ExtensionsDialogState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
