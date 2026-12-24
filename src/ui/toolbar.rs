use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Once;

use anyhow::{Context, Result};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, InvalidateRect, ScreenToClient,
    SelectObject, SetBkColor, SetTextColor, HBRUSH, HDC, HFONT, PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    EM_GETSEL, EM_SETCUEBANNER, EM_SETSEL, TOOLTIPS_CLASSW, TTF_SUBCLASS, TTF_TRANSPARENT,
    TTM_ADDTOOLW, TTM_DELTOOLW, TTM_NEWTOOLRECTW, TTS_NOPREFIX, TTTOOLINFOW, WM_MOUSELEAVE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus,
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE,
    VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetClientRect, GetMessageTime, GetParent, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowTextLengthW, IsZoomed, KillTimer, LoadCursorW, MoveWindow,
    PostMessageW, RegisterClassExW, SendMessageW, SetTimer, SetWindowLongPtrW, EN_CHANGE,
    GWLP_USERDATA, HMENU, HTCLIENT, HTTRANSPARENT, IDC_ARROW, SM_CXDOUBLECLK, SM_CYDOUBLECLK,
    WM_APP, WM_CHAR, WM_COMMAND, WM_CTLCOLOREDIT, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST,
    WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETFOCUS, WM_SETFONT, WM_TIMER, WNDCLASSEXW,
    WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_TABSTOP, WS_VISIBLE,
};

use crate::extensions::{deduplicate_extensions, resolve_extension_icon_path, ExtensionEntry};
use crate::omnibox::inline_completion_suffix;
use crate::ui::draw::{CachedBitmap, Glyph, GraphicsCanvas};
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
pub const ID_BTN_EXTENSIONS: u16 = 1008;
pub const ID_BTN_MEMORY: u16 = 1009;
pub const ID_BTN_BOOKMARK: u16 = 1010;
pub const ID_BTN_PINNED_BASE: u16 = 1100; // 1100..=1105
pub const ID_BTN_PINNED_OVERFLOW: u16 = 1110;
pub const ID_BTN_PINNED_CTX_BASE: u16 = 1120; // 1120..=1125
pub const MAX_PINNED_SLOTS: usize = 6;
const PINNED_TOOLTIP_UID_BASE: usize = 100;
const STAR_TOOLTIP_UID: usize = 99;

pub const WM_APP_NAVIGATE: u32 = WM_APP + 1;
pub const WM_APP_FOCUS_ADDRESS: u32 = WM_APP + 2;
pub const WM_APP_ADDRESS_CHANGED: u32 = WM_APP + 3;

const ADDRESS_SUBCLASS_ID: usize = 1;
const INLINE_COMPLETION_SUBCLASS_ID: usize = 3;
const ES_AUTOHSCROLL_STYLE: u32 = 0x0080;
const TIMER_HOVER_ANIM: usize = 1;
const HOVER_FRAME_MS: u32 = 16;
const HOVER_STEP: f32 = 16.0 / 120.0;

static REGISTER_TOOLBAR_CLASS: Once = Once::new();

const BUTTON_COUNT: usize = 7;
const IDX_EXTENSIONS: usize = 5;
const IDX_MENU: usize = 6;

#[derive(Clone, Copy)]
struct ButtonItem {
    id: u16,
    glyph: Glyph,
    is_accent: bool,
    rect: [f32; 4],
    enabled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolbarHit {
    Fixed(usize),
    Pinned(usize),
    Memory,
    Star,
}

struct PinnedSlot {
    id: String,
    cmd_id: u16,
    ctx_cmd_id: Option<u16>,
    enabled: bool,
    is_overflow: bool,
    rect: [f32; 4],
    tooltip: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct InlineCompletionState {
    typed: String,
    full: String,
    prefix_utf16: u32,
    full_utf16: u32,
}

struct ToolbarState {
    main_hwnd: HWND,
    toolbar_hwnd: HWND,
    address_bar: HWND,
    tooltip: HWND,
    effective: EffectiveTheme,
    edit_bg_brush: HBRUSH,
    dpi: u32,
    width: i32,
    height: i32,
    nav_island_rect: [f32; 4],
    pill_rect: [f32; 4],
    actions_island_rect: [f32; 4],
    memory_rect: [f32; 4],
    show_memory_indicator: bool,
    memory_limit_enabled: bool,
    memory_over_limit: bool,
    memory_label: String,
    lock_pos: [f32; 3],
    star_rect: [f32; 4],
    is_bookmarked: bool,
    star_hover_alpha: f32,
    star_tooltip_text: Vec<u16>,
    buttons: [ButtonItem; BUTTON_COUNT],
    pinned_slots: Vec<PinnedSlot>,
    icon_cache: HashMap<String, Option<CachedBitmap>>,
    pinned_tooltip_texts: Vec<Vec<u16>>,
    hovered: Option<ToolbarHit>,
    pressed: Option<ToolbarHit>,
    r_pressed: Option<usize>,
    hover_alpha: [f32; BUTTON_COUNT],
    pinned_hover_alpha: [f32; MAX_PINNED_SLOTS],
    memory_hover_alpha: f32,
    tracking_mouse: bool,
    suppress_edit_change: bool,
    inline_completion: Option<InlineCompletionState>,
    suppress_next_completion: bool,
    nav_state: NavigationState,
}

impl ToolbarState {
    fn new(
        main_hwnd: HWND,
        toolbar_hwnd: HWND,
        address_bar: HWND,
        tooltip: HWND,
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
                id: ID_BTN_EXTENSIONS,
                glyph: Glyph::Puzzle,
                is_accent: true,
                rect: [0.0; 4],
                enabled: true,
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
            tooltip,
            effective,
            edit_bg_brush,
            dpi: 96,
            width: 0,
            height: 0,
            nav_island_rect: [0.0; 4],
            pill_rect: [0.0; 4],
            actions_island_rect: [0.0; 4],
            memory_rect: [0.0; 4],
            show_memory_indicator: true,
            memory_limit_enabled: false,
            memory_over_limit: false,
            memory_label: "Myna · -- MB".to_string(),
            lock_pos: [0.0; 3],
            star_rect: [0.0; 4],
            is_bookmarked: false,
            star_hover_alpha: 0.0,
            star_tooltip_text: to_wide("Add bookmark (Ctrl+D)"),
            buttons,
            pinned_slots: Vec::new(),
            icon_cache: HashMap::new(),
            pinned_tooltip_texts: Vec::new(),
            hovered: None,
            pressed: None,
            r_pressed: None,
            hover_alpha: [0.0; BUTTON_COUNT],
            pinned_hover_alpha: [0.0; MAX_PINNED_SLOTS],
            memory_hover_alpha: 0.0,
            tracking_mouse: false,
            suppress_edit_change: false,
            inline_completion: None,
            suppress_next_completion: false,
            nav_state: NavigationState::default(),
        }
    }

    fn set_pinned_extensions(&mut self, entries: &[ExtensionEntry]) {
        let (deduped, _) = deduplicate_extensions(entries);
        let pinned: Vec<&ExtensionEntry> = deduped.iter().filter(|e| e.pinned).collect();
        self.pinned_slots.clear();

        let (visible_entries, has_overflow) = if pinned.len() > MAX_PINNED_SLOTS {
            (&pinned[..MAX_PINNED_SLOTS - 1], true)
        } else {
            (pinned.as_slice(), false)
        };

        for (slot_idx, entry) in visible_entries.iter().enumerate() {
            if !self.icon_cache.contains_key(&entry.id) {
                let bmp = resolve_extension_icon_path(entry)
                    .and_then(|path| CachedBitmap::from_file(&path));
                self.icon_cache.insert(entry.id.clone(), bmp);
            }
            let tooltip = if entry.enabled {
                format!("{} — {}", entry.name, entry.version)
            } else {
                "Disabled".to_string()
            };
            self.pinned_slots.push(PinnedSlot {
                id: entry.id.clone(),
                cmd_id: ID_BTN_PINNED_BASE + slot_idx as u16,
                ctx_cmd_id: Some(ID_BTN_PINNED_CTX_BASE + slot_idx as u16),
                enabled: entry.enabled,
                is_overflow: false,
                rect: [0.0; 4],
                tooltip,
            });
        }

        if has_overflow {
            self.pinned_slots.push(PinnedSlot {
                id: String::new(),
                cmd_id: ID_BTN_PINNED_OVERFLOW,
                ctx_cmd_id: None,
                enabled: true,
                is_overflow: true,
                rect: [0.0; 4],
                tooltip: "More extensions (Ctrl+Shift+E)".to_string(),
            });
        }

        // Prune removed/unpinned bitmaps if cache grows beyond active set.
        let active_ids: Vec<String> = self
            .pinned_slots
            .iter()
            .filter(|s| !s.is_overflow)
            .map(|s| s.id.clone())
            .collect();
        self.icon_cache.retain(|k, _| active_ids.contains(k));

        self.hovered = None;
        self.pressed = None;
        self.r_pressed = None;
        self.pinned_hover_alpha = [0.0; MAX_PINNED_SLOTS];

        let w = self.width;
        let dpi = self.dpi;
        if w > 0 {
            self.update_layout(w, dpi);
        }
        self.rebuild_pinned_tooltips();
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
                if self.hovered == Some(ToolbarHit::Fixed(i)) {
                    self.hovered = None;
                }
                if self.pressed == Some(ToolbarHit::Fixed(i)) {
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

        // Right actions island: [Memory?] [Puzzle] [pinned...] [☰].
        let act_pad_x = scale(6, dpi);
        let act_gap = scale(6, dpi);
        let mem_h = scale(28, dpi);
        let mem_w = if self.show_memory_indicator {
            if self.memory_limit_enabled || self.memory_over_limit {
                scale(132, dpi)
            } else {
                scale(112, dpi)
            }
        } else {
            0
        };
        let mem_extra = if self.show_memory_indicator {
            mem_w + act_gap
        } else {
            0
        };
        let total_act_buttons = 2 + self.pinned_slots.len() as i32;
        let act_w = act_pad_x * 2
            + mem_extra
            + btn_size * total_act_buttons
            + act_gap * (total_act_buttons - 1);
        let min_pill_w = scale(200, dpi);
        let act_x = (client_width - pad_x - act_w).max(nav_x + nav_w + island_gap * 2 + min_pill_w);
        self.actions_island_rect = [act_x as f32, pad_top as f32, act_w as f32, island_h as f32];
        let mut ax = act_x + act_pad_x;
        if self.show_memory_indicator {
            let mem_y = pad_top + (island_h - mem_h) / 2;
            self.memory_rect = [ax as f32, mem_y as f32, mem_w as f32, mem_h as f32];
            ax += mem_w + act_gap;
        } else {
            self.memory_rect = [0.0; 4];
        }
        self.buttons[IDX_EXTENSIONS].rect =
            [ax as f32, btn_y as f32, btn_size as f32, btn_size as f32];
        ax += btn_size + act_gap;
        for slot in &mut self.pinned_slots {
            slot.rect = [ax as f32, btn_y as f32, btn_size as f32, btn_size as f32];
            ax += btn_size + act_gap;
        }
        self.buttons[IDX_MENU].rect = [ax as f32, btn_y as f32, btn_size as f32, btn_size as f32];
        self.sync_tooltip_rect();

        // Center address island: stretch cleanly between nav and actions islands (D.3 layout).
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

        let star_size = scale(30, dpi);
        let star_x = pill_x + pill_w - scale(8, dpi) - star_size;
        let star_y = pad_top + (island_h - star_size) / 2;
        self.star_rect = [
            star_x as f32,
            star_y as f32,
            star_size as f32,
            star_size as f32,
        ];
        self.sync_star_tooltip_rect();

        let edit_x = pill_x + scale(40, dpi);
        let edit_w = (star_x - scale(6, dpi) - edit_x).max(scale(60, dpi));
        let edit_h = scale(20, dpi);
        let edit_y = pad_top + (island_h - edit_h) / 2 + scale(1, dpi);
        let _ = unsafe { MoveWindow(self.address_bar, edit_x, edit_y, edit_w, edit_h, true) };

        toolbar_height
    }

    fn sync_star_tooltip_rect(&self) {
        if self.tooltip.0.is_null() {
            return;
        }
        let [sx, sy, sw, sh] = self.star_rect;
        let ti = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
            hwnd: self.toolbar_hwnd,
            uId: STAR_TOOLTIP_UID,
            rect: RECT {
                left: sx.round() as i32,
                top: sy.round() as i32,
                right: (sx + sw).round() as i32,
                bottom: (sy + sh).round() as i32,
            },
            lpszText: PWSTR(self.star_tooltip_text.as_ptr() as *mut u16),
            ..Default::default()
        };
        unsafe {
            SendMessageW(
                self.tooltip,
                TTM_NEWTOOLRECTW,
                Some(WPARAM(0)),
                Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
            );
            SendMessageW(
                self.tooltip,
                windows::Win32::UI::Controls::TTM_UPDATETIPTEXTW,
                Some(WPARAM(0)),
                Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
            );
        }
    }

    fn sync_tooltip_rect(&self) {
        if self.tooltip.0.is_null() {
            return;
        }
        let update_one = |uid: usize, rect: [f32; 4]| {
            let ti = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                hwnd: self.toolbar_hwnd,
                uId: uid,
                rect: RECT {
                    left: rect[0].round() as i32,
                    top: rect[1].round() as i32,
                    right: (rect[0] + rect[2]).round() as i32,
                    bottom: (rect[1] + rect[3]).round() as i32,
                },
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    self.tooltip,
                    TTM_NEWTOOLRECTW,
                    Some(WPARAM(0)),
                    Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
                );
            }
        };
        update_one(1, self.buttons[IDX_EXTENSIONS].rect);
        for (idx, slot) in self.pinned_slots.iter().enumerate() {
            update_one(PINNED_TOOLTIP_UID_BASE + idx, slot.rect);
        }
    }

    fn rebuild_pinned_tooltips(&mut self) {
        if self.tooltip.0.is_null() {
            return;
        }
        for idx in 0..MAX_PINNED_SLOTS {
            let ti = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                hwnd: self.toolbar_hwnd,
                uId: PINNED_TOOLTIP_UID_BASE + idx,
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    self.tooltip,
                    TTM_DELTOOLW,
                    Some(WPARAM(0)),
                    Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
                );
            }
        }
        self.pinned_tooltip_texts.clear();

        let hinst = unsafe { GetModuleHandleW(None) }
            .map(|m| m.into())
            .unwrap_or_default();
        for (idx, slot) in self.pinned_slots.iter().enumerate() {
            let wide = to_wide(&slot.tooltip);
            let ti = TTTOOLINFOW {
                cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                uFlags: TTF_SUBCLASS | TTF_TRANSPARENT,
                hwnd: self.toolbar_hwnd,
                uId: PINNED_TOOLTIP_UID_BASE + idx,
                hinst,
                rect: RECT {
                    left: slot.rect[0].round() as i32,
                    top: slot.rect[1].round() as i32,
                    right: (slot.rect[0] + slot.rect[2]).round() as i32,
                    bottom: (slot.rect[1] + slot.rect[3]).round() as i32,
                },
                lpszText: PWSTR(wide.as_ptr() as *mut u16),
                ..Default::default()
            };
            unsafe {
                SendMessageW(
                    self.tooltip,
                    TTM_ADDTOOLW,
                    Some(WPARAM(0)),
                    Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
                );
            }
            self.pinned_tooltip_texts.push(wide);
        }
    }

    fn hit_test_button(&self, x: f32, y: f32) -> Option<ToolbarHit> {
        let [sx, sy, sw, sh] = self.star_rect;
        if sw > 0.0 && x >= sx && x <= sx + sw && y >= sy && y <= sy + sh {
            return Some(ToolbarHit::Star);
        }
        if self.show_memory_indicator {
            let [mx, my, mw, mh] = self.memory_rect;
            if mw > 0.0 && x >= mx && x <= mx + mw && y >= my && y <= my + mh {
                return Some(ToolbarHit::Memory);
            }
        }
        for (i, btn) in self.buttons.iter().enumerate() {
            if !btn.enabled {
                continue;
            }
            let [bx, by, bw, bh] = btn.rect;
            if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
                return Some(ToolbarHit::Fixed(i));
            }
        }
        for (i, slot) in self.pinned_slots.iter().enumerate() {
            if !slot.enabled {
                continue;
            }
            let [bx, by, bw, bh] = slot.rect;
            if x >= bx && x <= bx + bw && y >= by && y <= by + bh {
                return Some(ToolbarHit::Pinned(i));
            }
        }
        None
    }

    fn hit_test_pinned_any(&self, x: f32, y: f32) -> Option<usize> {
        for (i, slot) in self.pinned_slots.iter().enumerate() {
            if slot.is_overflow {
                continue;
            }
            let [bx, by, bw, bh] = slot.rect;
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
            let target = if self.hovered == Some(ToolbarHit::Fixed(i)) && self.buttons[i].enabled {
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
        for i in 0..MAX_PINNED_SLOTS {
            let enabled = self.pinned_slots.get(i).is_some_and(|s| s.enabled);
            let target = if self.hovered == Some(ToolbarHit::Pinned(i)) && enabled {
                1.0
            } else {
                0.0
            };
            let current = self.pinned_hover_alpha[i];
            if (current - target).abs() <= HOVER_STEP {
                self.pinned_hover_alpha[i] = target;
            } else if current < target {
                self.pinned_hover_alpha[i] = (current + HOVER_STEP).min(1.0);
                animating = true;
            } else {
                self.pinned_hover_alpha[i] = (current - HOVER_STEP).max(0.0);
                animating = true;
            }
        }
        let mem_target = if self.show_memory_indicator && self.hovered == Some(ToolbarHit::Memory) {
            1.0
        } else {
            0.0
        };
        if (self.memory_hover_alpha - mem_target).abs() <= HOVER_STEP {
            self.memory_hover_alpha = mem_target;
        } else if self.memory_hover_alpha < mem_target {
            self.memory_hover_alpha = (self.memory_hover_alpha + HOVER_STEP).min(1.0);
            animating = true;
        } else {
            self.memory_hover_alpha = (self.memory_hover_alpha - HOVER_STEP).max(0.0);
            animating = true;
        }
        let star_target = if self.hovered == Some(ToolbarHit::Star) {
            1.0
        } else {
            0.0
        };
        if (self.star_hover_alpha - star_target).abs() <= HOVER_STEP {
            self.star_hover_alpha = star_target;
        } else if self.star_hover_alpha < star_target {
            self.star_hover_alpha = (self.star_hover_alpha + HOVER_STEP).min(1.0);
            animating = true;
        } else {
            self.star_hover_alpha = (self.star_hover_alpha - HOVER_STEP).max(0.0);
            animating = true;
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

        // Full candy gradient background + glass 1px top highlight + subtle 1px bottom border.
        canvas.fill_rect_gradient(
            [0.0, 0.0, width as f32, height as f32],
            &palette.toolbar_gradient,
        );
        canvas.draw_line(
            0.0,
            0.5,
            width as f32,
            0.5,
            palette.toolbar_top_highlight,
            1.0,
        );
        canvas.draw_line(
            0.0,
            height as f32 - 0.5,
            width as f32,
            height as f32 - 0.5,
            palette.toolbar_bottom_border,
            1.0,
        );

        // Draw floating nav island & actions island backgrounds with 1px highlight & bottom inner shadow.
        for island in [self.nav_island_rect, self.actions_island_rect] {
            canvas.rounded_rect_fill(island, island_radius, &[palette.pill_bg]);
            canvas.rounded_rect_stroke(island, island_radius, palette.pill_border, 1.0 * dpi_scale);
            draw_island_depth(&canvas, island, island_radius, palette);
        }

        if self.show_memory_indicator && self.memory_rect[2] > 0.0 {
            let [mx, my, mw, mh] = self.memory_rect;
            let radius = mh * 0.5;
            let is_pressed = self.pressed == Some(ToolbarHit::Memory);
            let alpha = self.memory_hover_alpha;
            let pill_gradient = if self.memory_over_limit {
                &palette.warn_gradient
            } else {
                &palette.accent_gradient
            };
            canvas.rounded_rect_fill(self.memory_rect, radius, pill_gradient);
            if is_pressed {
                canvas.rounded_rect_fill(self.memory_rect, radius, &[palette.btn_pressed]);
            } else if alpha > 0.01 {
                canvas.rounded_rect_fill(
                    self.memory_rect,
                    radius,
                    &[scale_alpha(0x36FF_FFFF, alpha)],
                );
                canvas.rounded_rect_stroke(
                    [mx + 1.0, my + 1.0, mw - 2.0, mh - 2.0],
                    radius - 1.0,
                    scale_alpha(palette.hover_glow, alpha),
                    1.25 * dpi_scale,
                );
            }
            let pad_x = 8.0 * dpi_scale;
            let gsize = 13.0 * dpi_scale;
            let gy = my + (mh - gsize) * 0.5;
            canvas.draw_glyph(
                Glyph::Activity,
                mx + pad_x,
                gy,
                gsize,
                palette.icon_on_accent,
            );
            let mut text_x = mx + pad_x + gsize + 5.0 * dpi_scale;
            if self.memory_limit_enabled {
                let lsize = 11.0 * dpi_scale;
                let ly = my + (mh - lsize) * 0.5;
                canvas.draw_glyph(
                    Glyph::Shield,
                    text_x,
                    ly,
                    lsize,
                    scale_alpha(palette.icon_on_accent, 0.90),
                );
                text_x += lsize + 4.0 * dpi_scale;
            }
            let text_w = (mx + mw - pad_x - text_x).max(0.0);
            canvas.draw_text_styled(
                &self.memory_label,
                [text_x, my, text_w, mh],
                10.0 * dpi_scale,
                palette.icon_on_accent,
                true,
                false,
            );
        }

        // Draw nav buttons (inside nav island) and fixed accent buttons (inside actions island).
        for (i, btn) in self.buttons.iter().enumerate() {
            let [bx, by, bw, bh] = btn.rect;
            let radius = bh * 0.5;
            let alpha = self.hover_alpha[i];
            let is_pressed = self.pressed == Some(ToolbarHit::Fixed(i)) && btn.enabled;

            if btn.is_accent {
                canvas.rounded_rect_fill(btn.rect, radius, &palette.accent_gradient);
                if is_pressed {
                    canvas.rounded_rect_fill(btn.rect, radius, &[palette.btn_pressed]);
                } else if alpha > 0.01 {
                    canvas.rounded_rect_fill(btn.rect, radius, &[scale_alpha(0x36FF_FFFF, alpha)]);
                    canvas.rounded_rect_stroke(
                        [bx + 1.0, by + 1.0, bw - 2.0, bh - 2.0],
                        radius - 1.0,
                        scale_alpha(palette.hover_glow, alpha),
                        1.25 * dpi_scale,
                    );
                }
                let gsize = 18.0 * dpi_scale;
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
                let gsize = 18.0 * dpi_scale;
                canvas.draw_glyph(
                    btn.glyph,
                    bx + (bw - gsize) * 0.5,
                    by + (bh - gsize) * 0.5,
                    gsize,
                    icon_color,
                );
            }
        }

        // Draw pinned extension buttons between [Puzzle] and [☰].
        for (i, slot) in self.pinned_slots.iter().enumerate() {
            let [bx, by, bw, bh] = slot.rect;
            let radius = bh * 0.5;
            let alpha = self.pinned_hover_alpha[i];
            let is_pressed = self.pressed == Some(ToolbarHit::Pinned(i)) && slot.enabled;
            let opacity = if slot.enabled { 1.0 } else { 0.40 };

            let bg_stops = if slot.enabled {
                palette.accent_gradient
            } else {
                [
                    scale_alpha(palette.accent_gradient[0], opacity),
                    scale_alpha(palette.accent_gradient[1], opacity),
                    scale_alpha(palette.accent_gradient[2], opacity),
                ]
            };
            canvas.rounded_rect_fill(slot.rect, radius, &bg_stops);

            if is_pressed {
                canvas.rounded_rect_fill(slot.rect, radius, &[palette.btn_pressed]);
            } else if alpha > 0.01 {
                canvas.rounded_rect_fill(slot.rect, radius, &[scale_alpha(0x36FF_FFFF, alpha)]);
                canvas.rounded_rect_stroke(
                    [bx + 1.0, by + 1.0, bw - 2.0, bh - 2.0],
                    radius - 1.0,
                    scale_alpha(palette.hover_glow, alpha),
                    1.25 * dpi_scale,
                );
            }

            let fg_color = if slot.enabled {
                palette.icon_on_accent
            } else {
                scale_alpha(palette.icon_on_accent, opacity)
            };
            let gsize = 18.0 * dpi_scale;
            let gx = bx + (bw - gsize) * 0.5;
            let gy = by + (bh - gsize) * 0.5;
            if slot.is_overflow {
                canvas.draw_text_styled("...", slot.rect, 15.0 * dpi_scale, fg_color, true, true);
            } else if let Some(Some(bmp)) = self.icon_cache.get(&slot.id) {
                canvas.draw_bitmap(bmp, [gx, gy, gsize, gsize], opacity);
            } else {
                canvas.draw_glyph(Glyph::Puzzle, gx, gy, gsize, fg_color);
            }
        }

        // Draw center address island + focus glow + 16x16 lock glyph.
        let [px, py, pw, ph] = self.pill_rect;
        let focused = unsafe { GetFocus() } == self.address_bar;
        if focused {
            canvas.rounded_rect_stroke(
                [px - 1.5, py - 1.5, pw + 3.0, ph + 3.0],
                island_radius + 1.5,
                scale_alpha(palette.address_focus_border, 0.38),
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

        // Draw right-aligned 30x30 bookmark star button inside the address pill (16x16 glyph).
        let [sx, sy, sw, sh] = self.star_rect;
        if sw > 0.0 {
            let sr = sh * 0.5;
            if self.pressed == Some(ToolbarHit::Star) {
                canvas.rounded_rect_fill(self.star_rect, sr, &[palette.btn_pressed]);
            } else if self.is_bookmarked {
                canvas.rounded_rect_fill(self.star_rect, sr, &palette.accent_gradient);
            }
            if self.star_hover_alpha > 0.01 {
                if !self.is_bookmarked {
                    canvas.rounded_rect_fill(
                        self.star_rect,
                        sr,
                        &[scale_alpha(palette.hover_glow, self.star_hover_alpha)],
                    );
                }
                canvas.rounded_rect_stroke(
                    [sx + 0.5, sy + 0.5, sw - 1.0, sh - 1.0],
                    sr - 0.5,
                    scale_alpha(palette.hover_glow, self.star_hover_alpha),
                    1.2 * dpi_scale,
                );
            }
            let star_glyph = if self.is_bookmarked {
                "\u{2605}"
            } else {
                "\u{2606}"
            };
            let star_fg = if self.is_bookmarked {
                palette.icon_on_accent
            } else {
                palette.icon_neutral
            };
            canvas.draw_text_styled(
                star_glyph,
                [sx, sy - 1.0 * dpi_scale, sw, sh + 1.0 * dpi_scale],
                16.0 * dpi_scale,
                star_fg,
                false,
                true,
            );
        }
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

        let tooltip = create_extensions_tooltip(hwnd, hinstance.into());
        let state = Rc::new(RefCell::new(ToolbarState::new(
            parent,
            hwnd,
            address_bar,
            tooltip,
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

    pub fn address_bar_hwnd(&self) -> HWND {
        self.address_bar
    }

    pub fn address_pill_screen_rect(&self) -> RECT {
        self.rect_to_screen(self.state.borrow().pill_rect)
    }

    pub fn set_address_text(&self, url: &str, force: bool) {
        if !force && unsafe { GetFocus() } == self.address_bar {
            return;
        }
        {
            let mut s = self.state.borrow_mut();
            s.inline_completion = None;
            s.suppress_next_completion = false;
            s.suppress_edit_change = true;
        }
        set_window_text(self.address_bar, url);
        self.state.borrow_mut().suppress_edit_change = false;
    }

    /// Installs the inline-completion subclass above the autocomplete subclass so
    /// Right/End, Escape, Backspace, and Delete coordinate cleanly with the dropdown.
    pub fn install_inline_completion_subclass(&self) {
        let _ = unsafe {
            SetWindowSubclass(
                self.address_bar,
                Some(inline_completion_subclass_proc),
                INLINE_COMPLETION_SUBCLASS_ID,
                self.hwnd.0 as usize,
            )
        };
    }

    /// Returns the user-typed prefix if inline completion is currently active and matches
    /// the EDIT's selection, or the full EDIT text otherwise.
    pub fn typed_address_text(&self) -> String {
        let current = self.address_text();
        let active = self.state.borrow().inline_completion.clone();
        if let Some(comp) = active {
            let (sel_start, sel_end) = edit_get_sel(self.address_bar);
            if current == comp.full && sel_start == comp.prefix_utf16 && sel_end == comp.full_utf16
            {
                return comp.typed;
            }
            self.state.borrow_mut().inline_completion = None;
        }
        current
    }

    /// Synchronizes Chrome-style inline completion in the address bar EDIT with `top_match_title`.
    pub fn sync_inline_completion(&self, top_match_title: Option<&str>, allow_apply: bool) {
        if unsafe { GetFocus() } != self.address_bar {
            let mut s = self.state.borrow_mut();
            s.inline_completion = None;
            s.suppress_next_completion = false;
            return;
        }

        let current = self.address_text();
        let (was_active, suppressed) = {
            let s = self.state.borrow();
            (s.inline_completion.clone(), s.suppress_next_completion)
        };

        if suppressed {
            return;
        }

        // Determine the typed prefix and verify the caret/selection allows updating completion.
        let typed = if let Some(comp) = &was_active {
            let (sel_start, sel_end) = edit_get_sel(self.address_bar);
            if current == comp.full && sel_start == comp.prefix_utf16 && sel_end == comp.full_utf16
            {
                comp.typed.clone()
            } else {
                self.state.borrow_mut().inline_completion = None;
                return;
            }
        } else {
            if !allow_apply {
                return;
            }
            let current_u16 = utf16_len(&current);
            let (sel_start, sel_end) = edit_get_sel(self.address_bar);
            if sel_start != current_u16 || sel_end != current_u16 {
                return;
            }
            current.clone()
        };

        let next_comp = top_match_title.and_then(|match_title| {
            let suffix = inline_completion_suffix(&typed, match_title)?;
            let full = format!("{typed}{suffix}");
            let prefix_utf16 = utf16_len(&typed);
            let full_utf16 = utf16_len(&full);
            Some(InlineCompletionState {
                typed,
                full,
                prefix_utf16,
                full_utf16,
            })
        });

        match next_comp {
            Some(comp) => {
                if current == comp.full
                    && edit_get_sel(self.address_bar) == (comp.prefix_utf16, comp.full_utf16)
                {
                    self.state.borrow_mut().inline_completion = Some(comp);
                    return;
                }
                {
                    let mut s = self.state.borrow_mut();
                    s.suppress_edit_change = true;
                    s.inline_completion = Some(comp.clone());
                }
                set_window_text(self.address_bar, &comp.full);
                unsafe {
                    SendMessageW(
                        self.address_bar,
                        EM_SETSEL,
                        Some(WPARAM(comp.prefix_utf16 as usize)),
                        Some(LPARAM(comp.full_utf16 as isize)),
                    );
                }
                self.state.borrow_mut().suppress_edit_change = false;
            }
            None => {
                if let Some(comp) = was_active {
                    {
                        let mut s = self.state.borrow_mut();
                        s.suppress_edit_change = true;
                        s.inline_completion = None;
                    }
                    set_window_text(self.address_bar, &comp.typed);
                    unsafe {
                        SendMessageW(
                            self.address_bar,
                            EM_SETSEL,
                            Some(WPARAM(comp.prefix_utf16 as usize)),
                            Some(LPARAM(comp.prefix_utf16 as isize)),
                        );
                    }
                    self.state.borrow_mut().suppress_edit_change = false;
                }
            }
        }
    }

    pub fn focus_address_bar(&self) {
        {
            let mut s = self.state.borrow_mut();
            s.inline_completion = None;
            s.suppress_next_completion = false;
        }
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

    /// Focuses the address bar with an empty selection (caret placed at end) when opening or
    /// navigating to a New Tab. If `only_if_unfocused` is true, avoids disturbing existing typing.
    pub fn focus_address_bar_at_end(&self, only_if_unfocused: bool) {
        let has_focus = unsafe { GetFocus() } == self.address_bar;
        if only_if_unfocused && has_focus {
            return;
        }
        {
            let mut s = self.state.borrow_mut();
            s.inline_completion = None;
            s.suppress_next_completion = false;
        }
        if !has_focus {
            let _ = unsafe { SetFocus(Some(self.address_bar)) };
        }
        let len = unsafe { GetWindowTextLengthW(self.address_bar) }.max(0) as usize;
        unsafe {
            SendMessageW(
                self.address_bar,
                EM_SETSEL,
                Some(WPARAM(len)),
                Some(LPARAM(len as isize)),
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

    /// Updates pinned extension icons shown between `[Puzzle]` and `[☰]`.
    pub fn set_pinned_extensions(&self, entries: &[ExtensionEntry]) {
        self.state.borrow_mut().set_pinned_extensions(entries);
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Returns the screen rectangle of the `☰` Menu button.
    pub fn menu_button_screen_rect(&self) -> RECT {
        self.rect_to_screen(self.state.borrow().buttons[IDX_MENU].rect)
    }

    /// Returns the screen rectangle of the Memory indicator pill.
    pub fn memory_button_screen_rect(&self) -> RECT {
        self.rect_to_screen(self.state.borrow().memory_rect)
    }

    /// Updates bookmark star button state and tooltip ("Add bookmark" / "Remove bookmark").
    pub fn set_bookmarked(&self, bookmarked: bool) {
        {
            let mut s = self.state.borrow_mut();
            s.is_bookmarked = bookmarked;
            s.star_tooltip_text = to_wide(if bookmarked {
                "Remove bookmark (Ctrl+D)"
            } else {
                "Add bookmark (Ctrl+D)"
            });
            s.sync_star_tooltip_rect();
        }
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Updates memory indicator visibility, label, and memory-limit warning state.
    /// Returns true if toolbar width allocation changed and needs re-layout.
    pub fn set_memory_indicator(
        &self,
        visible: bool,
        label: Option<&str>,
        limit_enabled: bool,
        over_limit: bool,
    ) -> bool {
        let layout_changed = {
            let mut s = self.state.borrow_mut();
            let old_wide = s.memory_limit_enabled || s.memory_over_limit;
            let new_wide = limit_enabled || over_limit;
            let changed = s.show_memory_indicator != visible || (visible && old_wide != new_wide);
            s.show_memory_indicator = visible;
            s.memory_limit_enabled = limit_enabled;
            s.memory_over_limit = over_limit;
            if let Some(text) = label {
                s.memory_label = text.to_string();
            }
            if !visible {
                if s.hovered == Some(ToolbarHit::Memory) {
                    s.hovered = None;
                }
                if s.pressed == Some(ToolbarHit::Memory) {
                    s.pressed = None;
                }
                s.memory_hover_alpha = 0.0;
            }
            changed
        };
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        layout_changed
    }

    /// Returns the screen rectangle of the Puzzle Extensions button.
    pub fn extensions_button_screen_rect(&self) -> RECT {
        self.rect_to_screen(self.state.borrow().buttons[IDX_EXTENSIONS].rect)
    }

    /// Returns the screen rectangle of a pinned extension slot or overflow button.
    pub fn pinned_button_screen_rect(&self, slot_idx: usize) -> Option<RECT> {
        let rect = self
            .state
            .borrow()
            .pinned_slots
            .get(slot_idx)
            .map(|s| s.rect)?;
        Some(self.rect_to_screen(rect))
    }

    fn rect_to_screen(&self, [bx, by, bw, bh]: [f32; 4]) -> RECT {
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

fn create_extensions_tooltip(
    parent: HWND,
    hinstance: windows::Win32::Foundation::HINSTANCE,
) -> HWND {
    let Ok(tooltip) = (unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            TOOLTIPS_CLASSW,
            w!(""),
            WS_POPUP | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(TTS_NOPREFIX),
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(hinstance),
            None,
        )
    }) else {
        return HWND::default();
    };

    let tip = w!("Extensions (Ctrl+Shift+E)");
    let ti = TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_SUBCLASS | TTF_TRANSPARENT,
        hwnd: parent,
        uId: 1,
        hinst: hinstance,
        lpszText: PWSTR(tip.as_ptr() as *mut u16),
        ..Default::default()
    };
    unsafe {
        SendMessageW(
            tooltip,
            TTM_ADDTOOLW,
            Some(WPARAM(0)),
            Some(LPARAM(&ti as *const TTTOOLINFOW as isize)),
        );
    }
    let star_tip = w!("Add bookmark (Ctrl+D)");
    let star_ti = TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_SUBCLASS | TTF_TRANSPARENT,
        hwnd: parent,
        uId: STAR_TOOLTIP_UID,
        hinst: hinstance,
        lpszText: PWSTR(star_tip.as_ptr() as *mut u16),
        ..Default::default()
    };
    unsafe {
        SendMessageW(
            tooltip,
            TTM_ADDTOOLW,
            Some(WPARAM(0)),
            Some(LPARAM(&star_ti as *const TTTOOLINFOW as isize)),
        );
    }
    tooltip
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
        WM_COMMAND => {
            let ctl_id = (wparam.0 & 0xFFFF) as u16;
            let notify = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if ctl_id == ID_EDIT_ADDRESS && notify == EN_CHANGE {
                if let Some(state) = get_state(hwnd) {
                    let main_hwnd = {
                        let s = state.borrow();
                        if s.suppress_edit_change {
                            None
                        } else {
                            Some(s.main_hwnd)
                        }
                    };
                    if let Some(main_hwnd) = main_hwnd {
                        let _ = unsafe {
                            PostMessageW(
                                Some(main_hwnd),
                                WM_APP_ADDRESS_CHANGED,
                                WPARAM(0),
                                LPARAM(0),
                            )
                        };
                    }
                }
                return LRESULT(0);
            }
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
                    match (was_pressed, s.hit_test_button(x, y)) {
                        (Some(ToolbarHit::Fixed(idx)), Some(ToolbarHit::Fixed(hit)))
                            if idx == hit =>
                        {
                            Some((s.main_hwnd, s.buttons[idx].id))
                        }
                        (Some(ToolbarHit::Pinned(idx)), Some(ToolbarHit::Pinned(hit)))
                            if idx == hit =>
                        {
                            Some((s.main_hwnd, s.pinned_slots[idx].cmd_id))
                        }
                        (Some(ToolbarHit::Memory), Some(ToolbarHit::Memory)) => {
                            Some((s.main_hwnd, ID_BTN_MEMORY))
                        }
                        (Some(ToolbarHit::Star), Some(ToolbarHit::Star)) => {
                            Some((s.main_hwnd, ID_BTN_BOOKMARK))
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
        WM_RBUTTONDOWN => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let mut s = state.borrow_mut();
                s.r_pressed = s.hit_test_pinned_any(x, y);
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            if let Some(state) = get_state(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as f32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
                let clicked = {
                    let mut s = state.borrow_mut();
                    let was = s.r_pressed.take();
                    match (was, s.hit_test_pinned_any(x, y)) {
                        (Some(idx), Some(hit)) if idx == hit => s
                            .pinned_slots
                            .get(idx)
                            .and_then(|slot| slot.ctx_cmd_id.map(|cmd| (s.main_hwnd, cmd))),
                        _ => None,
                    }
                };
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

thread_local! {
    static LAST_DBLCLICK: Cell<Option<(usize, i32, i32, i32)>> = const { Cell::new(None) };
    static SUPPRESS_TRIPLE_UP: Cell<usize> = const { Cell::new(0) };
}

fn should_select_all_on_click(was_focused: bool, is_triple_click: bool) -> bool {
    !was_focused || is_triple_click
}

fn utf16_len(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn edit_get_sel(hwnd: HWND) -> (u32, u32) {
    let mut start: u32 = 0;
    let mut end: u32 = 0;
    unsafe {
        SendMessageW(
            hwnd,
            EM_GETSEL,
            Some(WPARAM(&mut start as *mut u32 as usize)),
            Some(LPARAM(&mut end as *mut u32 as isize)),
        );
    }
    (start, end)
}

unsafe extern "system" fn inline_completion_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    dw_ref_data: usize,
) -> LRESULT {
    let toolbar_hwnd = HWND(dw_ref_data as *mut core::ffi::c_void);

    match msg {
        WM_CHAR => {
            if wparam.0 >= 0x20 {
                if let Some(state) = get_state(toolbar_hwnd) {
                    state.borrow_mut().suppress_next_completion = false;
                }
            }
        }
        WM_KEYDOWN => {
            let vk = wparam.0;
            if vk == usize::from(VK_RIGHT.0) || vk == usize::from(VK_END.0) {
                if let Some(state) = get_state(toolbar_hwnd) {
                    let active = {
                        let s = state.borrow();
                        s.inline_completion.clone()
                    };
                    if let Some(comp) = active {
                        let current = get_window_text(hwnd);
                        let (sel_start, sel_end) = edit_get_sel(hwnd);
                        if current == comp.full
                            && sel_start == comp.prefix_utf16
                            && sel_end == comp.full_utf16
                        {
                            {
                                let mut s = state.borrow_mut();
                                s.inline_completion = None;
                                s.suppress_next_completion = false;
                            }
                            unsafe {
                                SendMessageW(
                                    hwnd,
                                    EM_SETSEL,
                                    Some(WPARAM(comp.full_utf16 as usize)),
                                    Some(LPARAM(comp.full_utf16 as isize)),
                                );
                            }
                            return LRESULT(0);
                        }
                        state.borrow_mut().inline_completion = None;
                    }
                }
            } else if vk == usize::from(VK_ESCAPE.0) {
                if let Some(state) = get_state(toolbar_hwnd) {
                    let active = state.borrow_mut().inline_completion.take();
                    if let Some(comp) = active {
                        let current = get_window_text(hwnd);
                        if current == comp.full {
                            state.borrow_mut().suppress_edit_change = true;
                            set_window_text(hwnd, &comp.typed);
                            unsafe {
                                SendMessageW(
                                    hwnd,
                                    EM_SETSEL,
                                    Some(WPARAM(comp.prefix_utf16 as usize)),
                                    Some(LPARAM(comp.prefix_utf16 as isize)),
                                );
                            }
                            let mut s = state.borrow_mut();
                            s.suppress_edit_change = false;
                            s.suppress_next_completion = true;
                        }
                    }
                }
            } else if vk == usize::from(VK_BACK.0) || vk == usize::from(VK_DELETE.0) {
                if let Some(state) = get_state(toolbar_hwnd) {
                    let active = state.borrow_mut().inline_completion.take();
                    if let Some(comp) = active {
                        let current = get_window_text(hwnd);
                        let (sel_start, sel_end) = edit_get_sel(hwnd);
                        if current == comp.full
                            && sel_start == comp.prefix_utf16
                            && sel_end == comp.full_utf16
                        {
                            state.borrow_mut().suppress_edit_change = true;
                            set_window_text(hwnd, &comp.typed);
                            unsafe {
                                SendMessageW(
                                    hwnd,
                                    EM_SETSEL,
                                    Some(WPARAM(comp.prefix_utf16 as usize)),
                                    Some(LPARAM(comp.prefix_utf16 as isize)),
                                );
                            }
                            let mut s = state.borrow_mut();
                            s.suppress_edit_change = false;
                            s.suppress_next_completion = vk == usize::from(VK_DELETE.0);
                        }
                    } else if vk == usize::from(VK_DELETE.0) {
                        state.borrow_mut().suppress_next_completion = true;
                    }
                }
            }
        }
        WM_LBUTTONDOWN | WM_SETFOCUS => {
            if let Some(state) = get_state(toolbar_hwnd) {
                let mut s = state.borrow_mut();
                s.inline_completion = None;
                s.suppress_next_completion = false;
            }
        }
        WM_KILLFOCUS => {
            if let Some(state) = get_state(toolbar_hwnd) {
                let mut s = state.borrow_mut();
                s.inline_completion = None;
                s.suppress_next_completion = false;
            }
        }
        WM_NCDESTROY => {
            let _ = unsafe {
                RemoveWindowSubclass(hwnd, Some(inline_completion_subclass_proc), uid_subclass)
            };
        }
        _ => {}
    }

    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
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
    let hwnd_key = hwnd.0 as usize;

    match msg {
        WM_CHAR => {
            // Suppress Windows alert beep on Enter and Ctrl+A inside single-line EDIT.
            if wparam.0 == '\r' as usize || wparam.0 == '\n' as usize || wparam.0 == 0x01 {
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
            let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
            if ctrl && !alt && wparam.0 == usize::from(b'L') {
                let _ = unsafe {
                    PostMessageW(Some(main_hwnd), WM_APP_FOCUS_ADDRESS, WPARAM(0), LPARAM(0))
                };
                return LRESULT(0);
            }
            if ctrl && !alt && !shift && wparam.0 == usize::from(b'A') {
                unsafe {
                    SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1isize)));
                }
                return LRESULT(0);
            }
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let time = unsafe { GetMessageTime() };
            LAST_DBLCLICK.with(|cell| cell.set(Some((hwnd_key, time, x, y))));
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let now = unsafe { GetMessageTime() };
            let is_triple = LAST_DBLCLICK.with(|cell| {
                let Some((prev_hwnd, prev_t, px, py)) = cell.get() else {
                    return false;
                };
                if prev_hwnd != hwnd_key {
                    return false;
                }
                let max_dt = unsafe { GetDoubleClickTime() } as i64;
                let dt = (now as i64) - (prev_t as i64);
                let dx_max = unsafe { GetSystemMetrics(SM_CXDOUBLECLK) }.max(4);
                let dy_max = unsafe { GetSystemMetrics(SM_CYDOUBLECLK) }.max(4);
                dt >= 0 && dt <= max_dt && (x - px).abs() <= dx_max && (y - py).abs() <= dy_max
            });
            let was_focused = unsafe { GetFocus() } == hwnd;
            if should_select_all_on_click(was_focused, is_triple) {
                if is_triple {
                    LAST_DBLCLICK.with(|cell| cell.set(None));
                }
                SUPPRESS_TRIPLE_UP.with(|cell| cell.set(hwnd_key));
                if !was_focused {
                    let _ = unsafe { SetFocus(Some(hwnd)) };
                }
                unsafe {
                    SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1isize)));
                }
                return LRESULT(0);
            }
        }
        WM_LBUTTONUP => {
            let suppressed = SUPPRESS_TRIPLE_UP.with(|cell| {
                if cell.get() == hwnd_key {
                    cell.set(0);
                    true
                } else {
                    false
                }
            });
            if suppressed {
                return LRESULT(0);
            }
        }
        WM_SETFOCUS => {
            unsafe {
                SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1isize)));
            }
            if let Ok(toolbar_hwnd) = unsafe { GetParent(hwnd) } {
                let _ = unsafe { InvalidateRect(Some(toolbar_hwnd), None, false) };
            }
        }
        WM_KILLFOCUS => {
            if let Ok(toolbar_hwnd) = unsafe { GetParent(hwnd) } {
                let _ = unsafe { InvalidateRect(Some(toolbar_hwnd), None, false) };
            }
        }
        WM_NCDESTROY => {
            LAST_DBLCLICK.with(|cell| {
                if cell.get().is_some_and(|(h, ..)| h == hwnd_key) {
                    cell.set(None);
                }
            });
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
        assert_eq!(state.star_rect[2], 30.0);
        assert!(
            state.buttons[IDX_EXTENSIONS].rect[0] > state.memory_rect[0] + state.memory_rect[2]
        );

        for btn in state.buttons {
            assert_eq!(btn.rect[2], 34.0);
            assert_eq!(btn.rect[3], 34.0);
        }

        let top_pad = state.nav_island_rect[1];
        let bottom_pad = h as f32 - (state.nav_island_rect[1] + state.nav_island_rect[3]);
        assert_eq!(top_pad, bottom_pad);
    }

    #[test]
    fn pinned_extensions_cap_at_six_with_overflow_and_preserve_order() {
        let mut state = ToolbarState::new(
            HWND::default(),
            HWND::default(),
            HWND::default(),
            HWND::default(),
            EffectiveTheme::Dark,
        );
        let entries: Vec<ExtensionEntry> = (0..8)
            .map(|i| ExtensionEntry {
                id: format!("ext-{i}"),
                name: format!("Ext {i}"),
                version: "1.0.0".to_string(),
                enabled: i != 1,
                pinned: i < 7,
                has_popup: true,
                has_options: false,
                popup_path: Some("popup.html".to_string()),
                options_path: None,
                path: format!("Extensions/ext-{i}/"),
            })
            .collect();

        state.set_pinned_extensions(&entries);
        assert_eq!(state.pinned_slots.len(), MAX_PINNED_SLOTS);
        assert!(!state.pinned_slots[0].is_overflow);
        assert!(!state.pinned_slots[1].enabled);
        assert_eq!(state.pinned_slots[1].tooltip, "Disabled");
        assert!(state.pinned_slots[5].is_overflow);

        state.update_layout(1200, 96);
        let ext_right =
            state.buttons[IDX_EXTENSIONS].rect[0] + state.buttons[IDX_EXTENSIONS].rect[2];
        assert!(state.pinned_slots[0].rect[0] > ext_right);
        let last_pinned_right = state.pinned_slots[5].rect[0] + state.pinned_slots[5].rect[2];
        assert!(state.buttons[IDX_MENU].rect[0] > last_pinned_right);
    }

    #[test]
    fn calling_set_pinned_extensions_twice_rebuilds_without_duplicates() {
        let mut state = ToolbarState::new(
            HWND::default(),
            HWND::default(),
            HWND::default(),
            HWND::default(),
            EffectiveTheme::Light,
        );
        let entry = ExtensionEntry {
            id: "meta-id".to_string(),
            name: "Meta Business Suite".to_string(),
            version: "1.0.0".to_string(),
            enabled: true,
            pinned: true,
            has_popup: true,
            has_options: false,
            popup_path: Some("popup.html".to_string()),
            options_path: None,
            path: "Extensions/meta-business-suite/".to_string(),
        };
        let dup_entry = ExtensionEntry {
            id: "meta-id-2".to_string(),
            path: "Extensions/meta-business-suite-1/".to_string(),
            ..entry.clone()
        };

        state.set_pinned_extensions(std::slice::from_ref(&entry));
        assert_eq!(state.pinned_slots.len(), 1);

        state.set_pinned_extensions(&[entry, dup_entry]);
        assert_eq!(state.pinned_slots.len(), 1);
        assert_eq!(state.pinned_slots[0].tooltip, "Meta Business Suite — 1.0.0");
    }

    #[test]
    fn address_bar_stretches_between_islands_and_memory_pill_toggles_actions_width() {
        let mut state = ToolbarState::new(
            HWND::default(),
            HWND::default(),
            HWND::default(),
            HWND::default(),
            EffectiveTheme::Light,
        );
        state.update_layout(1200, 96);
        let nav_end = state.nav_island_rect[0] + state.nav_island_rect[2];
        let act_start = state.actions_island_rect[0];
        assert_eq!(state.pill_rect[0], nav_end + 12.0);
        assert_eq!(state.pill_rect[0] + state.pill_rect[2], act_start - 12.0);
        let shown_w = state.actions_island_rect[2];
        assert_eq!(state.memory_rect[3], 28.0);
        assert!(state.memory_rect[2] > 0.0);

        state.show_memory_indicator = false;
        state.update_layout(1200, 96);
        let hidden_w = state.actions_island_rect[2];
        assert_eq!(state.memory_rect[2], 0.0);
        assert!(shown_w > hidden_w);
        assert!(state.pill_rect[2] > 800.0);

        state.show_memory_indicator = true;
        state.memory_limit_enabled = true;
        state.memory_over_limit = true;
        state.update_layout(1200, 96);
        assert!(state.actions_island_rect[2] > shown_w);
    }

    #[test]
    fn selects_all_only_on_unfocused_click_or_triple_click() {
        assert!(should_select_all_on_click(false, false));
        assert!(!should_select_all_on_click(true, false));
        assert!(should_select_all_on_click(true, true));
    }
}
