use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Once;

use anyhow::{Context, Result};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, InvalidateRect, ScreenToClient,
    SelectObject, SetBkColor, SetTextColor, HBRUSH, HDC, HFONT, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_SETCUEBANNER, EM_SETSEL, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_CONTROL, VK_MENU, VK_RETURN,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect, GetParent, GetWindowLongPtrW, IsZoomed,
    KillTimer, LoadCursorW, MoveWindow, PostMessageW, RegisterClassExW, SendMessageW, SetTimer,
    SetWindowLongPtrW, GWLP_USERDATA, HMENU, HTCLIENT, HTTRANSPARENT, IDC_ARROW, WM_APP, WM_CHAR,
    WM_COMMAND, WM_CTLCOLOREDIT, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_SETFOCUS, WM_SETFONT,
    WM_TIMER, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN, WS_TABSTOP, WS_VISIBLE,
};

use crate::ui::draw::{Glyph, GraphicsCanvas};
use crate::ui::theme::EffectiveTheme;
use crate::ui::theme_palette::{argb_to_colorref, lerp_argb, palette_for, scale_alpha};
use crate::util::{get_window_text, set_window_text, to_wide};
use crate::webview::NavigationState;

pub const ID_BTN_BACK: u16 = 1001;
pub const ID_BTN_FORWARD: u16 = 1002;
pub const ID_BTN_RELOAD: u16 = 1003;
pub const ID_BTN_HOME: u16 = 1004;
pub const ID_BTN_STOP: u16 = 1005;
pub const ID_EDIT_ADDRESS: u16 = 1006;
pub const ID_BTN_MENU: u16 = 1007;

pub const WM_APP_NAVIGATE: u32 = WM_APP + 1;
pub const WM_APP_FOCUS_ADDRESS: u32 = WM_APP + 2;

const ADDRESS_SUBCLASS_ID: usize = 1;
const ES_AUTOHSCROLL_STYLE: u32 = 0x0080;
const TIMER_HOVER_ANIM: usize = 1;
const HOVER_FRAME_MS: u32 = 16;
const HOVER_STEP: f32 = 16.0 / 120.0;

static REGISTER_TOOLBAR_CLASS: Once = Once::new();

const BUTTON_COUNT: usize = 6;

#[derive(Clone, Copy)]
struct ButtonItem {
    id: u16,
    glyph: Glyph,
    is_accent: bool,
    rect: [f32; 4],
    enabled: bool,
}

struct ToolbarState {
    main_hwnd: HWND,
    toolbar_hwnd: HWND,
    address_bar: HWND,
    effective: EffectiveTheme,
    edit_bg_brush: HBRUSH,
    dpi: u32,
    width: i32,
    height: i32,
    nav_island_rect: [f32; 4],
    pill_rect: [f32; 4],
    actions_island_rect: [f32; 4],
    lock_pos: [f32; 3],
    buttons: [ButtonItem; BUTTON_COUNT],
    hovered: Option<usize>,
    pressed: Option<usize>,
    hover_alpha: [f32; BUTTON_COUNT],
    tracking_mouse: bool,
    nav_state: NavigationState,
}

impl ToolbarState {
    fn new(
        main_hwnd: HWND,
        toolbar_hwnd: HWND,
        address_bar: HWND,
        effective: EffectiveTheme,
    ) -> Self {
        let palette = palette_for(effective);
        let edit_bg_brush = unsafe { CreateSolidBrush(argb_to_colorref(palette.address_bg)) };
        let buttons = [
            ButtonItem {
                id: ID_BTN_BACK,
                glyph: Glyph::Back,
                is_accent: false,
                rect: [0.0; 4],
                enabled: false,
            },
            ButtonItem {
                id: ID_BTN_FORWARD,
                glyph: Glyph::Forward,
                is_accent: false,
                rect: [0.0; 4],
                enabled: false,
            },
            ButtonItem {
                id: ID_BTN_RELOAD,
                glyph: Glyph::Reload,
                is_accent: false,
                rect: [0.0; 4],
                enabled: true,
            },
            ButtonItem {
                id: ID_BTN_HOME,
                glyph: Glyph::Home,
                is_accent: false,
                rect: [0.0; 4],
                enabled: true,
            },
            ButtonItem {
                id: ID_BTN_STOP,
                glyph: Glyph::Stop,
                is_accent: false,
                rect: [0.0; 4],
                enabled: false,
            },
            ButtonItem {
                id: ID_BTN_MENU,
                glyph: Glyph::Menu,
                is_accent: true,
                rect: [0.0; 4],
                enabled: true,
            },
        ];

        Self {
            main_hwnd,
            toolbar_hwnd,
            address_bar,
            effective,
            edit_bg_brush,
            dpi: 96,
            width: 0,
            height: 0,
            nav_island_rect: [0.0; 4],
            pill_rect: [0.0; 4],
            actions_island_rect: [0.0; 4],
            lock_pos: [0.0; 3],
            buttons,
            hovered: None,
            pressed: None,
            hover_alpha: [0.0; BUTTON_COUNT],
            tracking_mouse: false,
            nav_state: NavigationState::default(),
        }
    }

    fn set_theme(&mut self, effective: EffectiveTheme) {
        self.effective = effective;
        if !self.edit_bg_brush.0.is_null() {
            let _ = unsafe { DeleteObject(self.edit_bg_brush.into()) };
        }
        let palette = palette_for(effective);
        self.edit_bg_brush = unsafe { CreateSolidBrush(argb_to_colorref(palette.address_bg)) };
    }

    fn update_nav_state(&mut self, state: NavigationState) {
        self.nav_state = state;
        self.buttons[0].enabled = state.can_go_back;
        self.buttons[1].enabled = state.can_go_forward;
        self.buttons[4].enabled = state.is_loading;

        for (i, btn) in self.buttons.iter().enumerate() {
            if !btn.enabled {
                if self.hovered == Some(i) {
                    self.hovered = None;
                }
                if self.pressed == Some(i) {
                    self.pressed = None;
                }
                self.hover_alpha[i] = 0.0;
            }
        }
    }

    fn update_layout(&mut self, client_width: i32, dpi: u32) -> i32 {
        self.dpi = dpi;
        self.width = client_width.max(0);

        let pad_x = scale(10, dpi);
        let toolbar_height = scale(56, dpi);
        let island_h = scale(46, dpi);
        let pad_top = (toolbar_height - island_h) / 2;
        self.height = toolbar_height;

        let btn_size = scale(34, dpi);
        let btn_y = pad_top + (island_h - btn_size) / 2;
        let nav_pad_x = scale(6, dpi);
        let nav_gap = scale(4, dpi);
        let island_gap = scale(12, dpi);

        // Left nav island: 5 circular 34x34 buttons with 4px gap.
        let nav_x = pad_x;
        let nav_w = nav_pad_x * 2 + btn_size * 5 + nav_gap * 4;
        self.nav_island_rect = [nav_x as f32, pad_top as f32, nav_w as f32, island_h as f32];
        let mut bx = nav_x + nav_pad_x;
        for btn in self.buttons.iter_mut().take(5) {
            btn.rect = [bx as f32, btn_y as f32, btn_size as f32, btn_size as f32];
            bx += btn_size + nav_gap;
        }

        // Right actions island: compact single Menu button (34x34 + 6px horizontal padding).
        let act_pad_x = scale(6, dpi);
        let act_w = act_pad_x * 2 + btn_size;
        let min_pill_w = scale(200, dpi);
        let act_x = (client_width - pad_x - act_w).max(nav_x + nav_w + island_gap * 2 + min_pill_w);
        self.actions_island_rect = [act_x as f32, pad_top as f32, act_w as f32, island_h as f32];
        let menu_x = act_x + act_pad_x;
        self.buttons[5].rect = [
            menu_x as f32,
            btn_y as f32,
            btn_size as f32,
            btn_size as f32,
        ];

        // Center address island: clear >=10px separation from both neighbor islands.
        let pill_x = nav_x + nav_w + island_gap;
        let pill_w = (act_x - island_gap - pill_x).max(min_pill_w);
        self.pill_rect = [
            pill_x as f32,
            pad_top as f32,
            pill_w as f32,
            island_h as f32,
        ];

        let lock_size = scale(16, dpi) as f32;
        let lock_x = pill_x as f32 + scale(14, dpi) as f32;
        let lock_y = pad_top as f32 + (island_h as f32 - lock_size) * 0.5;
        self.lock_pos = [lock_x, lock_y, lock_size];

        let edit_x = pill_x + scale(40, dpi);
        let edit_w = (pill_w - scale(54, dpi)).max(scale(60, dpi));
        let edit_h = scale(19, dpi);
        let edit_y = pad_top + (island_h - edit_h) / 2 + scale(1, dpi);
        let _ = unsafe { MoveWindow(self.address_bar, edit_x, edit_y, edit_w, edit_h, true) };

        toolbar_height
    }

    fn hit_test_button(&self, x: f32, y: f32) -> Option<usize> {
        for (i, btn) in self.buttons.iter().enumerate() {
            if !btn.enabled {
                continue;
            }
            let [bx, by, bw, bh] = btn.rect;
            if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
                return Some(i);
            }
        }
        None
    }

    fn hit_test_pill(&self, x: f32, y: f32) -> bool {
        let [px, py, pw, ph] = self.pill_rect;
        x >= px && x <= px + pw && y >= py && y <= py + ph
    }

    fn step_animation(&mut self) -> bool {
        let mut animating = false;
        for i in 0..BUTTON_COUNT {
            let target = if self.hovered == Some(i) && self.buttons[i].enabled {
                1.0
            } else {
                0.0
            };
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

    fn paint(&self, hdc: HDC) {
        let mut rc = RECT::default();
        if unsafe { GetClientRect(self.toolbar_hwnd, &mut rc) }.is_err() {
            return;
        }
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);

        let mem_dc = unsafe { CreateCompatibleDC(Some(hdc)) };
        if mem_dc.0.is_null() {
            self.paint_to_canvas(hdc, w, h);
            return;
        }
        let bmp = unsafe { CreateCompatibleBitmap(hdc, w, h) };
        if bmp.0.is_null() {
            let _ = unsafe { DeleteDC(mem_dc) };
            self.paint_to_canvas(hdc, w, h);
            return;
        }

        let old_obj = unsafe { SelectObject(mem_dc, bmp.into()) };
        self.paint_to_canvas(mem_dc, w, h);
        let _ = unsafe { BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY) };
        unsafe { SelectObject(mem_dc, old_obj) };
        let _ = unsafe { DeleteObject(bmp.into()) };
        let _ = unsafe { DeleteDC(mem_dc) };
    }

    fn paint_to_canvas(&self, hdc: HDC, width: i32, height: i32) {
        let Some(canvas) = GraphicsCanvas::from_hdc(hdc) else {
            return;
        };

        let palette = palette_for(self.effective);
        let dpi_scale = (self.dpi as f32 / 96.0).max(1.0);
        let island_radius = self.nav_island_rect[3] * 0.5;

        // Full candy gradient background + soft bottom hairline border.
        canvas.fill_rect_gradient(
            [0.0, 0.0, width as f32, height as f32],
            &palette.toolbar_gradient,
        );
        canvas.draw_line(
            0.0,
            height as f32 - 0.5,
            width as f32,
            height as f32 - 0.5,
            palette.window_border,
            1.0,
        );

        // Draw floating nav island & actions island backgrounds with 1px highlight & bottom inner shadow.
        for island in [self.nav_island_rect, self.actions_island_rect] {
            canvas.rounded_rect_fill(island, island_radius, &[palette.pill_bg]);
            canvas.rounded_rect_stroke(island, island_radius, palette.pill_border, 1.0 * dpi_scale);
            draw_island_depth(&canvas, island, island_radius, palette);
        }

        // Draw nav buttons (inside nav island) and accent buttons (inside actions island).
        for (i, btn) in self.buttons.iter().enumerate() {
            let [bx, by, bw, bh] = btn.rect;
            let radius = bh * 0.5;
            let alpha = self.hover_alpha[i];
            let is_pressed = self.pressed == Some(i) && btn.enabled;

            if btn.is_accent {
                canvas.rounded_rect_fill(btn.rect, radius, &palette.accent_gradient);
                if is_pressed {
                    canvas.rounded_rect_fill(btn.rect, radius, &[palette.btn_pressed]);
                } else if alpha > 0.01 {
                    canvas.rounded_rect_fill(btn.rect, radius, &[scale_alpha(0x36FF_FFFF, alpha)]);
                    canvas.rounded_rect_stroke(
                        [bx + 1.0, by + 1.0, bw - 2.0, bh - 2.0],
                        radius - 1.0,
                        scale_alpha(0xCCFF_FFFF, alpha),
                        1.25 * dpi_scale,
                    );
                }
                let gsize = 16.0 * dpi_scale;
                canvas.draw_glyph(
                    btn.glyph,
                    bx + (bw - gsize) * 0.5,
                    by + (bh - gsize) * 0.5,
                    gsize,
                    palette.icon_on_accent,
                );
            } else {
                if is_pressed {
                    canvas.rounded_rect_fill(btn.rect, radius, &[palette.btn_pressed]);
                } else if alpha > 0.01 {
                    canvas.rounded_rect_fill(
                        btn.rect,
                        radius,
                        &[scale_alpha(palette.hover_glow, alpha)],
                    );
                    canvas.rounded_rect_stroke(
                        [bx + 1.0, by + 1.0, bw - 2.0, bh - 2.0],
                        radius - 1.0,
                        scale_alpha(palette.hover_glow, alpha),
                        1.0 * dpi_scale,
                    );
                }

                let icon_color = if !btn.enabled {
                    palette.icon_disabled
                } else if alpha > 0.01 {
                    lerp_argb(palette.icon_neutral, palette.icon_on_accent, alpha)
                } else {
                    palette.icon_neutral
                };
                let gsize = 20.0 * dpi_scale;
                canvas.draw_glyph(
                    btn.glyph,
                    bx + (bw - gsize) * 0.5,
                    by + (bh - gsize) * 0.5,
                    gsize,
                    icon_color,
                );
            }
        }

        // Draw center address island + focus glow + 16x16 lock glyph.
        let [px, py, pw, ph] = self.pill_rect;
        let focused = unsafe { GetFocus() } == self.address_bar;
        if focused {
            canvas.rounded_rect_stroke(
                [px - 1.5, py - 1.5, pw + 3.0, ph + 3.0],
                island_radius + 1.5,
                scale_alpha(palette.address_focus_border, 0.30),
                3.0 * dpi_scale,
            );
        }
        let border_color = if focused {
            palette.address_focus_border
        } else {
            palette.pill_border
        };
        let border_width = if focused {
            1.5 * dpi_scale
        } else {
            1.0 * dpi_scale
        };
        canvas.rounded_rect_fill(self.pill_rect, island_radius, &[palette.address_bg]);
        canvas.rounded_rect_stroke(self.pill_rect, island_radius, border_color, border_width);
        draw_island_depth(&canvas, self.pill_rect, island_radius, palette);

        let [lx, ly, lsize] = self.lock_pos;
        let lock_color = if focused {
            palette.address_focus_border
        } else {
            palette.icon_neutral
        };
        canvas.draw_glyph(Glyph::Lock, lx, ly, lsize, lock_color);
    }
}

fn draw_island_depth(
    canvas: &GraphicsCanvas,
    rect: [f32; 4],
    radius: f32,
    palette: &crate::ui::theme_palette::CandyPalette,
) {
    let [x, y, w, h] = rect;
    let inset = radius.min(w * 0.4);
    if w > inset * 2.0 {
        canvas.draw_line(
            x + inset,
            y + 1.0,
            x + w - inset,
            y + 1.0,
            palette.island_highlight,
            1.0,
        );
        canvas.draw_line(
            x + inset,
            y + h - 1.5,
            x + w - inset,
            y + h - 1.5,
            palette.island_shadow,
            1.0,
        );
    }
}

impl Drop for ToolbarState {
    fn drop(&mut self) {
        if !self.edit_bg_brush.0.is_null() {
            let _ = unsafe { DeleteObject(self.edit_bg_brush.into()) };
        }
    }
}

pub struct Toolbar {
    pub hwnd: HWND,
    pub address_bar: HWND,
    state: Rc<RefCell<ToolbarState>>,
}

impl Toolbar {
    pub fn create(parent: HWND, font: HFONT, effective: EffectiveTheme) -> Result<Self> {
        let hinstance = unsafe { GetModuleHandleW(None) }.context("Failed to get module handle")?;
        let class_name = w!("MynaCandyToolbar");
        REGISTER_TOOLBAR_CLASS.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(toolbar_wnd_proc),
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
                WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
                0,
                0,
                100,
                56,
                Some(parent),
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .context("Failed to create custom toolbar window")?;

        let address_bar = create_edit(hwnd, ID_EDIT_ADDRESS)?;
        let cue = to_wide("Search or type URL...");
        unsafe {
            SendMessageW(
                address_bar,
                EM_SETCUEBANNER,
                Some(WPARAM(1)),
                Some(LPARAM(cue.as_ptr() as isize)),
            );
        }

        let state = Rc::new(RefCell::new(ToolbarState::new(
            parent,
            hwnd,
            address_bar,
            effective,
        )));
        let state_ptr = Box::into_raw(Box::new(Rc::clone(&state)));
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize) };

        let installed = unsafe {
            SetWindowSubclass(
                address_bar,
                Some(address_edit_subclass_proc),
                ADDRESS_SUBCLASS_ID,
                parent.0 as usize,
            )
        };
        if !installed.as_bool() {
            anyhow::bail!("Failed to subclass address bar EDIT control");
        }

        let toolbar = Self {
            hwnd,
            address_bar,
            state,
        };
        toolbar.set_font(font);
        Ok(toolbar)
    }

    pub fn set_font(&self, font: HFONT) {
        if font.0.is_null() {
            return;
        }
        unsafe {
            SendMessageW(
                self.address_bar,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }

    /// Positions the floating-island toolbar at vertical offset `y` and returns its height in pixels.
    pub fn layout(&self, y: i32, client_width: i32, dpi: u32) -> i32 {
        let toolbar_height = self.state.borrow_mut().update_layout(client_width, dpi);
        let _ = unsafe { MoveWindow(self.hwnd, 0, y, client_width.max(0), toolbar_height, true) };
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        toolbar_height
    }

    pub fn address_text(&self) -> String {
        get_window_text(self.address_bar)
    }

    pub fn set_address_text(&self, url: &str, force: bool) {
        if !force && unsafe { GetFocus() } == self.address_bar {
            return;
        }
        set_window_text(self.address_bar, url);
    }

    pub fn focus_address_bar(&self) {
        let _ = unsafe { SetFocus(Some(self.address_bar)) };
        unsafe {
            SendMessageW(
                self.address_bar,
                EM_SETSEL,
                Some(WPARAM(0)),
                Some(LPARAM(-1isize)),
            );
        }
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub fn update_navigation_state(&self, state: NavigationState) {
        self.state.borrow_mut().update_nav_state(state);
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    pub fn apply_theme(&self, effective: EffectiveTheme) {
        self.state.borrow_mut().set_theme(effective);
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        let _ = unsafe { InvalidateRect(Some(self.address_bar), None, true) };
    }

    /// Returns the screen rectangle of the `☰` Menu button.
    pub fn menu_button_screen_rect(&self) -> RECT {
        let [bx, by, bw, bh] = self.state.borrow().buttons[5].rect;
        let mut tl = POINT {
            x: bx.round() as i32,
            y: by.round() as i32,
        };
        let mut br = POINT {
            x: (bx + bw).round() as i32,
            y: (by + bh).round() as i32,
        };
        let _ = unsafe { ClientToScreen(self.hwnd, &mut tl) };
        let _ = unsafe { ClientToScreen(self.hwnd, &mut br) };
        RECT {
            left: tl.x,
            top: tl.y,
            right: br.x,
            bottom: br.y,
        }
    }
}

fn scale(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32) / 96
}

fn create_edit(parent: HWND, id: u16) -> Result<HWND> {
    let class_name = to_wide("EDIT");
    let empty = to_wide("");
    let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP;
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(empty.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style.0 | ES_AUTOHSCROLL_STYLE),
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(usize::from(id) as *mut core::ffi::c_void)),
            None,
            None,
        )
    }
    .context("Failed to create address bar EDIT control")?;
    Ok(hwnd)
}

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<ToolbarState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<ToolbarState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn toolbar_wnd_proc(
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
                if unsafe { ScreenToClient(hwnd, &mut pt) }.as_bool() {
                    let s = state.borrow();
                    let edge = scale(5, s.dpi);
                    if !unsafe { IsZoomed(s.main_hwnd) }.as_bool()
                        && (pt.x < edge || pt.x >= s.width - edge)
                    {
                        return LRESULT(HTTRANSPARENT as isize);
                    }
                }
                return LRESULT(HTCLIENT as isize);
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
        WM_CTLCOLOREDIT => {
            if let Some(state) = get_state(hwnd) {
                let s = state.borrow();
                let palette = palette_for(s.effective);
                let hdc = HDC(wparam.0 as *mut core::ffi::c_void);
                unsafe {
                    SetTextColor(hdc, argb_to_colorref(palette.address_text));
                    SetBkColor(hdc, argb_to_colorref(palette.address_bg));
                }
                return LRESULT(s.edit_bg_brush.0 as isize);
            }
        }
        WM_MOUSEMOVE => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let (changed, need_track) = {
                    let mut s = state.borrow_mut();
                    let hit = s.hit_test_button(x, y);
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
                unsafe { SetTimer(Some(hwnd), TIMER_HOVER_ANIM, HOVER_FRAME_MS, None) };
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            if wparam.0 == TIMER_HOVER_ANIM {
                if let Some(state) = get_state(hwnd) {
                    let keep_going = state.borrow_mut().step_animation();
                    if !keep_going {
                        let _ = unsafe { KillTimer(Some(hwnd), TIMER_HOVER_ANIM) };
                    }
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                }
                return LRESULT(0);
            }
        }
        WM_LBUTTONDOWN => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let (hit_btn, hit_pill, address_bar) = {
                    let mut s = state.borrow_mut();
                    let hit = s.hit_test_button(x, y);
                    s.pressed = hit;
                    (hit, s.hit_test_pill(x, y), s.address_bar)
                };
                if hit_btn.is_some() {
                    unsafe { SetCapture(hwnd) };
                    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                } else if hit_pill {
                    let _ = unsafe { SetFocus(Some(address_bar)) };
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let clicked = {
                    let mut s = state.borrow_mut();
                    let was_pressed = s.pressed.take();
                    match was_pressed {
                        Some(idx) if s.hit_test_button(x, y) == Some(idx) => {
                            Some((s.main_hwnd, s.buttons[idx].id))
                        }
                        _ => None,
                    }
                };
                let _ = unsafe { ReleaseCapture() };
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                if let Some((main_hwnd, cmd_id)) = clicked {
                    let _ = unsafe {
                        PostMessageW(
                            Some(main_hwnd),
                            WM_COMMAND,
                            WPARAM(usize::from(cmd_id)),
                            LPARAM(0),
                        )
                    };
                }
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_HOVER_ANIM) };
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<ToolbarState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn address_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    dw_ref_data: usize,
) -> LRESULT {
    let main_hwnd = HWND(dw_ref_data as *mut core::ffi::c_void);

    match msg {
        WM_CHAR => {
            if wparam.0 == '\r' as usize || wparam.0 == '\n' as usize {
                // Suppress default Windows alert beep on single-line EDIT Enter key.
                return LRESULT(0);
            }
        }
        WM_KEYDOWN => {
            if wparam.0 == usize::from(VK_RETURN.0) {
                let _ =
                    unsafe { PostMessageW(Some(main_hwnd), WM_APP_NAVIGATE, WPARAM(0), LPARAM(0)) };
                return LRESULT(0);
            }
            let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0;
            let alt = unsafe { GetKeyState(i32::from(VK_MENU.0)) } < 0;
            if ctrl && !alt && wparam.0 == usize::from(b'L') {
                let _ = unsafe {
                    PostMessageW(Some(main_hwnd), WM_APP_FOCUS_ADDRESS, WPARAM(0), LPARAM(0))
                };
                return LRESULT(0);
            }
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            if let Ok(toolbar_hwnd) = unsafe { GetParent(hwnd) } {
                let _ = unsafe { InvalidateRect(Some(toolbar_hwnd), None, false) };
            }
        }
        WM_NCDESTROY => {
            let _ = unsafe {
                RemoveWindowSubclass(hwnd, Some(address_edit_subclass_proc), uid_subclass)
            };
        }
        _ => {}
    }

    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d3_layout_invariants() {
        let mut state = ToolbarState::new(
            HWND::default(),
            HWND::default(),
            HWND::default(),
            EffectiveTheme::Dark,
        );
        let h = state.update_layout(1200, 96);
        assert_eq!(h, 56);

        let nav_end = state.nav_island_rect[0] + state.nav_island_rect[2];
        let addr_start = state.pill_rect[0];
        let addr_end = state.pill_rect[0] + state.pill_rect[2];
        let act_start = state.actions_island_rect[0];

        assert!(addr_start - nav_end >= 10.0);
        assert!(act_start - addr_end >= 10.0);

        for btn in state.buttons {
            assert_eq!(btn.rect[2], 34.0);
            assert_eq!(btn.rect[3], 34.0);
        }

        let top_pad = state.nav_island_rect[1];
        let bottom_pad = h as f32 - (state.nav_island_rect[1] + state.nav_island_rect[3]);
        assert_eq!(top_pad, bottom_pad);
    }
}
