use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Once;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, FillRect, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, FF_DONTCARE, FW_NORMAL, HFONT, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, IsDialogMessageW, LoadCursorW, MessageBoxW, RegisterClassExW,
    SendMessageW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage,
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CBN_SELCHANGE, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, GWLP_USERDATA, HMENU, IDCANCEL, IDC_ARROW, IDOK, MB_ICONWARNING, MB_OK, MSG,
    SW_SHOW, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_ERASEBKGND, WM_NCDESTROY, WM_SETFONT, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_DISABLED, WS_EX_DLGMODALFRAME, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    WS_VSCROLL,
};

use crate::config::{Config, Theme};
use crate::ui::theme::{
    apply_control_dark_mode, apply_title_bar_dark_mode, EffectiveTheme, ThemeResources,
};
use crate::ui::window_dpi;
use crate::util::{get_window_text, set_window_text, to_wide};

const ID_EDIT_HOMEPAGE: u16 = 4001;
const ID_COMBO_SEARCH: u16 = 4002;
const ID_EDIT_CUSTOM_SEARCH: u16 = 4003;
const ID_COMBO_THEME: u16 = 4004;

const ES_AUTOHSCROLL_STYLE: u32 = 0x0080;

static REGISTER_CLASS: Once = Once::new();

struct DialogState {
    dlg: HWND,
    homepage_edit: HWND,
    search_combo: HWND,
    custom_search_edit: HWND,
    theme_combo: HWND,
    font: HFONT,
    theme: ThemeResources,
    base_config: Config,
    result: Option<Config>,
    done: bool,
}

impl Drop for DialogState {
    fn drop(&mut self) {
        if !self.font.0.is_null() {
            let _ = unsafe { DeleteObject(self.font.into()) };
        }
    }
}

/// Shows a native modal Win32 Settings dialog and returns the updated config on OK.
pub fn show_settings_dialog(
    owner: HWND,
    current: &Config,
    effective: EffectiveTheme,
) -> Option<Config> {
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        return None;
    };

    let class_name = w!("MynaSettingsDialog");
    REGISTER_CLASS.call_once(|| {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(dialog_wnd_proc),
            hInstance: hinstance.into(),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe { RegisterClassExW(&wc) };
    });

    let dpi = window_dpi(owner);
    let width = scale(460, dpi);
    let height = scale(310, dpi);

    let mut owner_rect = RECT::default();
    let _ = unsafe { GetWindowRect(owner, &mut owner_rect) };
    let x = owner_rect.left + ((owner_rect.right - owner_rect.left) - width) / 2;
    let y = owner_rect.top + ((owner_rect.bottom - owner_rect.top) - height) / 2;

    let title = to_wide("Settings");
    let Ok(dlg) = (unsafe {
        CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class_name,
            PCWSTR(title.as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            x,
            y,
            width,
            height,
            Some(owner),
            None,
            Some(hinstance.into()),
            None,
        )
    }) else {
        return None;
    };

    let font = create_dialog_font(dpi);
    let dark = effective.is_dark();
    apply_title_bar_dark_mode(dlg, dark);

    let margin = scale(16, dpi);
    let mut client = RECT::default();
    let _ = unsafe { GetClientRect(dlg, &mut client) };
    let cw = (client.right - client.left).max(scale(320, dpi));
    let ch = (client.bottom - client.top).max(scale(220, dpi));
    let content_w = cw - margin * 2;
    let label_h = scale(20, dpi);
    let input_h = scale(26, dpi);
    let row_gap = scale(10, dpi);

    let mut cur_y = margin;
    let _lbl_home = create_static(dlg, "Homepage:", margin, cur_y, content_w, label_h, font);
    cur_y += label_h + scale(2, dpi);
    let homepage_edit = create_edit(
        dlg,
        ID_EDIT_HOMEPAGE,
        margin,
        cur_y,
        content_w,
        input_h,
        false,
        font,
    );
    set_window_text(homepage_edit, &current.homepage);
    cur_y += input_h + row_gap;

    let _lbl_search = create_static(
        dlg,
        "Search engine:",
        margin,
        cur_y,
        content_w,
        label_h,
        font,
    );
    cur_y += label_h + scale(2, dpi);
    let search_combo = create_combobox(
        dlg,
        ID_COMBO_SEARCH,
        margin,
        cur_y,
        content_w,
        scale(140, dpi),
        font,
    );
    populate_search_combo(search_combo, &current.search_engine);
    cur_y += input_h + row_gap;

    let is_custom = search_combo_index(&current.search_engine) == 3;
    let _lbl_custom = create_static(
        dlg,
        "Custom search URL (use {query}):",
        margin,
        cur_y,
        content_w,
        label_h,
        font,
    );
    cur_y += label_h + scale(2, dpi);
    let custom_search_edit = create_edit(
        dlg,
        ID_EDIT_CUSTOM_SEARCH,
        margin,
        cur_y,
        content_w,
        input_h,
        !is_custom,
        font,
    );
    if is_custom {
        set_window_text(custom_search_edit, &current.search_engine);
    }
    cur_y += input_h + row_gap;

    let _lbl_theme = create_static(dlg, "Theme:", margin, cur_y, content_w, label_h, font);
    cur_y += label_h + scale(2, dpi);
    let theme_combo = create_combobox(
        dlg,
        ID_COMBO_THEME,
        margin,
        cur_y,
        content_w,
        scale(120, dpi),
        font,
    );
    populate_theme_combo(theme_combo, current.theme);

    let btn_w = scale(88, dpi);
    let btn_h = scale(28, dpi);
    let btn_y = ch - margin - btn_h;
    let cancel_x = cw - margin - btn_w;
    let ok_x = cancel_x - scale(8, dpi) - btn_w;
    let ok_btn = create_button(
        dlg,
        IDOK.0 as u16,
        "OK",
        ok_x,
        btn_y,
        btn_w,
        btn_h,
        true,
        font,
    );
    let cancel_btn = create_button(
        dlg,
        IDCANCEL.0 as u16,
        "Cancel",
        cancel_x,
        btn_y,
        btn_w,
        btn_h,
        false,
        font,
    );

    for ctrl in [
        homepage_edit,
        search_combo,
        custom_search_edit,
        theme_combo,
        ok_btn,
        cancel_btn,
    ] {
        apply_control_dark_mode(ctrl, dark);
    }

    let state = Rc::new(RefCell::new(DialogState {
        dlg,
        homepage_edit,
        search_combo,
        custom_search_edit,
        theme_combo,
        font,
        theme: ThemeResources::new(effective),
        base_config: current.clone(),
        result: None,
        done: false,
    }));

    let state_ptr = Box::into_raw(Box::new(Rc::clone(&state)));
    unsafe { SetWindowLongPtrW(dlg, GWLP_USERDATA, state_ptr as isize) };

    let _ = unsafe { EnableWindow(owner, false) };
    let _ = unsafe { ShowWindow(dlg, SW_SHOW) };
    let _ = unsafe { SetFocus(Some(homepage_edit)) };

    let mut msg = MSG::default();
    while !state.borrow().done {
        let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if res.0 <= 0 {
            break;
        }
        if !unsafe { IsDialogMessageW(dlg, &msg) }.as_bool() {
            let _ = unsafe { TranslateMessage(&msg) };
            unsafe { DispatchMessageW(&msg) };
        }
    }

    let _ = unsafe { EnableWindow(owner, true) };
    let _ = unsafe { SetForegroundWindow(owner) };
    let _ = unsafe { DestroyWindow(dlg) };

    let result = state.borrow_mut().result.take();
    result
}

fn get_state(hwnd: HWND) -> Option<Rc<RefCell<DialogState>>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<RefCell<DialogState>>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn dialog_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => {
            if let Some(state) = get_state(hwnd) {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut core::ffi::c_void);
                let mut rect = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut rect) };
                unsafe { FillRect(hdc, &rect, state.borrow().theme.bg_brush) };
                return LRESULT(1);
            }
        }
        WM_CTLCOLORSTATIC => {
            if let Some(state) = get_state(hwnd) {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut core::ffi::c_void);
                return state.borrow().theme.handle_ctlcolor_static(hdc);
            }
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            if let Some(state) = get_state(hwnd) {
                let hdc = windows::Win32::Graphics::Gdi::HDC(wparam.0 as *mut core::ffi::c_void);
                return state.borrow().theme.handle_ctlcolor_edit(hdc);
            }
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u16;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u16;
            if let Some(state) = get_state(hwnd) {
                if id == ID_COMBO_SEARCH && code == CBN_SELCHANGE as u16 {
                    let (combo, custom_edit) = {
                        let s = state.borrow();
                        (s.search_combo, s.custom_search_edit)
                    };
                    let idx = unsafe { SendMessageW(combo, CB_GETCURSEL, None, None) }.0;
                    let _ = unsafe { EnableWindow(custom_edit, idx == 3) };
                    return LRESULT(0);
                }

                if id == IDOK.0 as u16 {
                    handle_ok(&state);
                    return LRESULT(0);
                }

                if id == IDCANCEL.0 as u16 {
                    state.borrow_mut().done = true;
                    return LRESULT(0);
                }
            }
        }
        WM_CLOSE => {
            if let Some(state) = get_state(hwnd) {
                state.borrow_mut().done = true;
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut Rc<RefCell<DialogState>>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
        }
        _ => {}
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn handle_ok(state: &Rc<RefCell<DialogState>>) {
    let (dlg, homepage_edit, search_combo, custom_edit, theme_combo, mut cfg) = {
        let s = state.borrow();
        (
            s.dlg,
            s.homepage_edit,
            s.search_combo,
            s.custom_search_edit,
            s.theme_combo,
            s.base_config.clone(),
        )
    };

    let homepage = get_window_text(homepage_edit).trim().to_string();
    if homepage.is_empty() {
        warn_box(dlg, "Homepage cannot be empty.");
        let _ = unsafe { SetFocus(Some(homepage_edit)) };
        return;
    }

    let search_idx = unsafe { SendMessageW(search_combo, CB_GETCURSEL, None, None) }.0;
    let search_engine = match search_idx {
        0 => "duckduckgo".to_string(),
        1 => "google".to_string(),
        2 => "bing".to_string(),
        _ => {
            let custom = get_window_text(custom_edit).trim().to_string();
            if custom.is_empty() {
                warn_box(
                    dlg,
                    "Enter a custom search URL when 'Custom URL' is selected.",
                );
                let _ = unsafe { SetFocus(Some(custom_edit)) };
                return;
            }
            custom
        }
    };

    let theme_idx = unsafe { SendMessageW(theme_combo, CB_GETCURSEL, None, None) }.0;
    let theme = match theme_idx {
        1 => Theme::Light,
        2 => Theme::Dark,
        _ => Theme::System,
    };

    cfg.homepage = homepage;
    cfg.search_engine = search_engine;
    cfg.theme = theme;

    let mut s = state.borrow_mut();
    s.result = Some(cfg);
    s.done = true;
}

fn warn_box(parent: HWND, msg: &str) {
    let title = to_wide("Settings");
    let body = to_wide(msg);
    unsafe {
        MessageBoxW(
            Some(parent),
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONWARNING,
        );
    }
}

fn populate_search_combo(combo: HWND, current: &str) {
    for label in ["DuckDuckGo", "Google", "Bing", "Custom URL"] {
        let wide = to_wide(label);
        unsafe {
            SendMessageW(
                combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide.as_ptr() as isize)),
            );
        }
    }
    let idx = search_combo_index(current);
    unsafe {
        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(idx)), None);
    }
}

fn search_combo_index(search_engine: &str) -> usize {
    match search_engine.trim().to_ascii_lowercase().as_str() {
        "" | "duckduckgo" | "ddg" => 0,
        "google" => 1,
        "bing" => 2,
        _ => 3,
    }
}

fn populate_theme_combo(combo: HWND, current: Theme) {
    for label in ["System", "Light", "Dark"] {
        let wide = to_wide(label);
        unsafe {
            SendMessageW(
                combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(wide.as_ptr() as isize)),
            );
        }
    }
    let idx = match current {
        Theme::System => 0,
        Theme::Light => 1,
        Theme::Dark => 2,
    };
    unsafe {
        SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(idx)), None);
    }
}

fn scale(px: i32, dpi: u32) -> i32 {
    (px * dpi as i32) / 96
}

fn create_dialog_font(dpi: u32) -> HFONT {
    let height = -((14 * dpi as i32) / 96);
    let face = to_wide("Segoe UI");
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            PCWSTR(face.as_ptr()),
        )
    }
}

fn set_font(hwnd: HWND, font: HFONT) {
    if !font.0.is_null() {
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
}

fn create_static(parent: HWND, text: &str, x: i32, y: i32, w: i32, h: i32, font: HFONT) -> HWND {
    let cls = to_wide("STATIC");
    let txt = to_wide(text);
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls.as_ptr()),
            PCWSTR(txt.as_ptr()),
            WS_CHILD | WS_VISIBLE,
            x,
            y,
            w,
            h,
            Some(parent),
            None,
            None,
            None,
        )
    }
    .unwrap_or_default();
    set_font(hwnd, font);
    hwnd
}

#[allow(clippy::too_many_arguments)]
fn create_edit(
    parent: HWND,
    id: u16,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    disabled: bool,
    font: HFONT,
) -> HWND {
    let cls = to_wide("EDIT");
    let empty = to_wide("");
    let mut style = (WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER).0 | ES_AUTOHSCROLL_STYLE;
    if disabled {
        style |= WS_DISABLED.0;
    }
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls.as_ptr()),
            PCWSTR(empty.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(usize::from(id) as *mut core::ffi::c_void)),
            None,
            None,
        )
    }
    .unwrap_or_default();
    set_font(hwnd, font);
    hwnd
}

fn create_combobox(parent: HWND, id: u16, x: i32, y: i32, w: i32, h: i32, font: HFONT) -> HWND {
    let cls = to_wide("COMBOBOX");
    let empty = to_wide("");
    let style = (WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL).0 | (CBS_DROPDOWNLIST as u32);
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls.as_ptr()),
            PCWSTR(empty.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(usize::from(id) as *mut core::ffi::c_void)),
            None,
            None,
        )
    }
    .unwrap_or_default();
    set_font(hwnd, font);
    hwnd
}

#[allow(clippy::too_many_arguments)]
fn create_button(
    parent: HWND,
    id: u16,
    label: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    is_default: bool,
    font: HFONT,
) -> HWND {
    let cls = to_wide("BUTTON");
    let txt = to_wide(label);
    let btn_style = if is_default {
        BS_DEFPUSHBUTTON as u32
    } else {
        BS_PUSHBUTTON as u32
    };
    let style = (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | btn_style;
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls.as_ptr()),
            PCWSTR(txt.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(usize::from(id) as *mut core::ffi::c_void)),
            None,
            None,
        )
    }
    .unwrap_or_default();
    set_font(hwnd, font);
    hwnd
}
