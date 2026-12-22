#![windows_subsystem = "windows"]

mod app;
mod config;
mod error_page;
mod ui;
mod util;
mod webview;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use anyhow::{Context, Result};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, ExcludeClipRect, GetMonitorInfoW, GetWindowDC, MonitorFromWindow, ReleaseDC,
    UpdateWindow, COLOR_BTNFACE, HBRUSH, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F5, VK_LEFT, VK_RIGHT, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateAcceleratorTableW, CreateWindowExW, DefWindowProcW, DestroyAcceleratorTable,
    DispatchMessageW, GetAncestor, GetClientRect, GetMessageW, GetWindowLongPtrW, GetWindowRect,
    IsZoomed, LoadCursorW, MessageBoxW, PostQuitMessage, RegisterClassExW, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateAcceleratorW, TranslateMessage, ACCEL, CW_USEDEFAULT, FALT,
    FCONTROL, FSHIFT, FVIRTKEY, GA_ROOT, GWLP_USERDATA, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT,
    HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, MB_ICONERROR,
    MB_OK, MINMAXINFO, MSG, NCCALCSIZE_PARAMS, SIZE_MAXIMIZED, SIZE_RESTORED, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, WM_COMMAND, WM_CTLCOLOREDIT,
    WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_MOVE,
    WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST, WM_NCPAINT, WM_SETFOCUS, WM_SETTINGCHANGE, WM_SIZE,
    WNDCLASSEXW, WS_CLIPCHILDREN, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU,
    WS_THICKFRAME,
};

use app::{
    App, ID_ACCEL_BACK, ID_ACCEL_CLOSE_TAB, ID_ACCEL_FOCUS_ADDRESS, ID_ACCEL_FORWARD,
    ID_ACCEL_NEW_PRIVATE, ID_ACCEL_NEW_TAB, ID_ACCEL_NEXT_TAB, ID_ACCEL_PREV_TAB, ID_ACCEL_RELOAD,
    ID_ACCEL_TAB_BASE,
};
use config::Config;
use ui::draw::GdiPlusGuard;
use ui::tab_bar::{WM_APP_TAB_CLOSE, WM_APP_TAB_NEW, WM_APP_TAB_SWITCH};
use ui::toolbar::{WM_APP_FOCUS_ADDRESS, WM_APP_NAVIGATE};
use util::to_wide;

const WINDOW_CLASS_NAME: &str = "MynaBrowserWindow";

thread_local! {
    static WINDOW_COUNT: Cell<usize> = const { Cell::new(0) };
}

struct ComApartment;

impl ComApartment {
    fn init_sta() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .context("Failed to initialize COM STA apartment")?;
        Ok(Self)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn main() {
    if let Err(err) = run() {
        let title = to_wide("Myna - Fatal Error");
        let body = to_wide(&format!("{err:#}"));
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(body.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let _com = ComApartment::init_sta()?;
    let _gdiplus = GdiPlusGuard::startup()?;

    let icc = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_STANDARD_CLASSES,
    };
    let _ = unsafe { InitCommonControlsEx(&icc) };

    let config = Rc::new(RefCell::new(match Config::load_or_create() {
        Ok(cfg) => cfg,
        Err(err) => {
            let title = to_wide("Myna - Configuration Warning");
            let body = to_wide(&format!("{err:#}\n\nFalling back to default settings."));
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(body.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    MB_OK | MB_ICONERROR,
                );
            }
            Config::default()
        }
    }));

    let hinstance = unsafe { GetModuleHandleW(None) }.context("Failed to get module handle")?;
    let class_name = to_wide(WINDOW_CLASS_NAME);

    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance.into(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as *mut core::ffi::c_void),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };

    if unsafe { RegisterClassExW(&wc) } == 0 {
        anyhow::bail!("Failed to register Win32 window class");
    }

    let start_private = config.borrow().private_window_default;
    spawn_browser_window(hinstance, Rc::clone(&config), start_private)?;

    #[cfg_attr(not(debug_assertions), allow(unused_mut))]
    let mut accels = vec![
        ACCEL {
            fVirt: FCONTROL | FVIRTKEY,
            key: u16::from(b'L'),
            cmd: ID_ACCEL_FOCUS_ADDRESS,
        },
        ACCEL {
            fVirt: FCONTROL | FVIRTKEY,
            key: u16::from(b'R'),
            cmd: ID_ACCEL_RELOAD,
        },
        ACCEL {
            fVirt: FVIRTKEY,
            key: VK_F5.0,
            cmd: ID_ACCEL_RELOAD,
        },
        ACCEL {
            fVirt: FALT | FVIRTKEY,
            key: VK_LEFT.0,
            cmd: ID_ACCEL_BACK,
        },
        ACCEL {
            fVirt: FALT | FVIRTKEY,
            key: VK_RIGHT.0,
            cmd: ID_ACCEL_FORWARD,
        },
        ACCEL {
            fVirt: FCONTROL | FSHIFT | FVIRTKEY,
            key: u16::from(b'N'),
            cmd: ID_ACCEL_NEW_PRIVATE,
        },
        ACCEL {
            fVirt: FCONTROL | FVIRTKEY,
            key: u16::from(b'T'),
            cmd: ID_ACCEL_NEW_TAB,
        },
        ACCEL {
            fVirt: FCONTROL | FVIRTKEY,
            key: u16::from(b'W'),
            cmd: ID_ACCEL_CLOSE_TAB,
        },
        ACCEL {
            fVirt: FCONTROL | FVIRTKEY,
            key: VK_TAB.0,
            cmd: ID_ACCEL_NEXT_TAB,
        },
        ACCEL {
            fVirt: FCONTROL | FSHIFT | FVIRTKEY,
            key: VK_TAB.0,
            cmd: ID_ACCEL_PREV_TAB,
        },
    ];
    for digit in 0..9u16 {
        accels.push(ACCEL {
            fVirt: FCONTROL | FVIRTKEY,
            key: u16::from(b'1') + digit,
            cmd: ID_ACCEL_TAB_BASE + digit,
        });
    }
    #[cfg(debug_assertions)]
    {
        use app::ID_ACCEL_DEVTOOLS;
        use windows::Win32::UI::Input::KeyboardAndMouse::VK_F12;
        accels.push(ACCEL {
            fVirt: FVIRTKEY,
            key: VK_F12.0,
            cmd: ID_ACCEL_DEVTOOLS,
        });
    }

    let haccel = unsafe { CreateAcceleratorTableW(&accels) }
        .context("Failed to create accelerator table")?;

    let mut msg = MSG::default();
    loop {
        let res = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if res.0 <= 0 {
            break;
        }
        let target = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
        let is_accel =
            !target.0.is_null() && unsafe { TranslateAcceleratorW(target, haccel, &msg) } != 0;
        if !is_accel {
            let _ = unsafe { TranslateMessage(&msg) };
            unsafe { DispatchMessageW(&msg) };
        }
    }

    let _ = unsafe { DestroyAcceleratorTable(haccel) };
    Ok(())
}

fn spawn_browser_window(
    hinstance: HMODULE,
    config: Rc<RefCell<Config>>,
    is_private: bool,
) -> Result<()> {
    let class_name = to_wide(WINDOW_CLASS_NAME);
    let initial_title = to_wide(if is_private {
        "New Tab - Myna (Private)"
    } else {
        "New Tab - Myna"
    });

    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(initial_title.as_ptr()),
            WS_POPUP
                | WS_THICKFRAME
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | WS_SYSMENU
                | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1200,
            800,
            None,
            None,
            Some(hinstance.into()),
            None,
        )
    }
    .context("Failed to create browser window")?;

    let config_for_spawn = Rc::clone(&config);
    let on_new_window: Rc<dyn Fn(bool)> = Rc::new(move |private| {
        if let Err(err) = spawn_browser_window(hinstance, Rc::clone(&config_for_spawn), private) {
            let title = to_wide("Myna - Error");
            let body = to_wide(&format!("{err:#}"));
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(body.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    });

    let app = App::create(hwnd, config, is_private, on_new_window)?;
    let app_ptr = Box::into_raw(Box::new(Rc::clone(&app)));
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, app_ptr as isize) };

    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };

    WINDOW_COUNT.with(|c| c.set(c.get() + 1));

    let _ = unsafe { ShowWindow(hwnd, SW_SHOW) };
    let _ = unsafe { UpdateWindow(hwnd) };
    app.focus_address_bar();
    Ok(())
}

fn get_app(hwnd: HWND) -> Option<Rc<App>> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Rc<App>;
    if ptr.is_null() {
        None
    } else {
        Some(Rc::clone(unsafe { &*ptr }))
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                if unsafe { IsZoomed(hwnd) }.as_bool() {
                    let params = unsafe { &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS) };
                    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
                    let mut mi = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
                        let dpi = ui::window_dpi(hwnd);
                        let inset = (6 * dpi as i32) / 96;
                        let work = effective_maximized_work_area(mi);
                        params.rgrc[0] = maximized_client_rect(work, inset);
                    }
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_NCPAINT => {
            if unsafe { IsZoomed(hwnd) }.as_bool() {
                if let Some(app) = get_app(hwnd) {
                    paint_maximized_inset(hwnd, app.effective_theme());
                    return LRESULT(0);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_NCHITTEST => hit_test_borderless(hwnd, lparam),
        WM_GETMINMAXINFO => {
            let info = lparam.0 as *mut MINMAXINFO;
            if !info.is_null() {
                apply_minmax_constraints(hwnd, unsafe { &mut *info });
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SIZE => {
            let kind = wparam.0 as u32;
            if kind == SIZE_MAXIMIZED || kind == SIZE_RESTORED {
                ui::theme::apply_rounded_window_corners(hwnd);
            }
            if let Some(app) = get_app(hwnd) {
                app.layout();
            }
            LRESULT(0)
        }
        WM_MOVE => {
            if let Some(app) = get_app(hwnd) {
                app.on_window_moved();
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = u32::from((wparam.0 & 0xFFFF) as u16);
            let rect_ptr = lparam.0 as *const RECT;
            if !rect_ptr.is_null() {
                let rect = unsafe { *rect_ptr };
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
            }
            if let Some(app) = get_app(hwnd) {
                app.on_dpi_changed(new_dpi);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => {
            if let Some(app) = get_app(hwnd) {
                return app.erase_background(HDC(wparam.0 as *mut core::ffi::c_void));
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CTLCOLOREDIT => {
            if let Some(app) = get_app(hwnd) {
                return app.handle_ctlcolor_edit(HDC(wparam.0 as *mut core::ffi::c_void));
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CTLCOLORSTATIC => {
            if let Some(app) = get_app(hwnd) {
                return app.handle_ctlcolor_static(HDC(wparam.0 as *mut core::ffi::c_void));
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETTINGCHANGE => {
            if ui::theme::is_immersive_color_set_change(lparam) {
                if let Some(app) = get_app(hwnd) {
                    app.on_system_theme_changed();
                }
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            if let Some(app) = get_app(hwnd) {
                app.focus_webview();
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u16;
            if let Some(app) = get_app(hwnd) {
                app.handle_command(id);
            }
            LRESULT(0)
        }
        WM_APP_NAVIGATE => {
            if let Some(app) = get_app(hwnd) {
                app.navigate_from_address_bar();
            }
            LRESULT(0)
        }
        WM_APP_FOCUS_ADDRESS => {
            if let Some(app) = get_app(hwnd) {
                app.focus_address_bar();
            }
            LRESULT(0)
        }
        WM_APP_TAB_SWITCH => {
            if let Some(app) = get_app(hwnd) {
                app.switch_to_tab(wparam.0 as u64);
            }
            LRESULT(0)
        }
        WM_APP_TAB_CLOSE => {
            if let Some(app) = get_app(hwnd) {
                app.close_tab(wparam.0 as u64);
            }
            LRESULT(0)
        }
        WM_APP_TAB_NEW => {
            if let Some(app) = get_app(hwnd) {
                app.new_homepage_tab();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(app) = get_app(hwnd) {
                app.close();
            }
            let remaining = WINDOW_COUNT.with(|c| {
                let next = c.get().saturating_sub(1);
                c.set(next);
                next
            });
            if remaining == 0 {
                unsafe { PostQuitMessage(0) };
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let ptr = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut Rc<App>;
            if !ptr.is_null() {
                drop(unsafe { Box::from_raw(ptr) });
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn effective_maximized_work_area(mi: MONITORINFO) -> RECT {
    let mut work = mi.rcWork;
    // Leave a 2px bottom edge when Auto-Hide sets rcWork == rcMonitor so Windows
    // does not treat our WS_POPUP window as exclusive fullscreen over the taskbar.
    if work.left == mi.rcMonitor.left
        && work.top == mi.rcMonitor.top
        && work.right == mi.rcMonitor.right
        && work.bottom == mi.rcMonitor.bottom
    {
        work.bottom = (work.bottom - 2).max(work.top + 1);
    }
    work
}

fn apply_minmax_constraints(hwnd: HWND, info: &mut MINMAXINFO) {
    let dpi = ui::window_dpi(hwnd);
    info.ptMinTrackSize.x = (640 * dpi as i32) / 96;
    info.ptMinTrackSize.y = (420 * dpi as i32) / 96;

    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut mi) }.as_bool() {
        let work = effective_maximized_work_area(mi);
        info.ptMaxPosition.x = work.left - mi.rcMonitor.left;
        info.ptMaxPosition.y = work.top - mi.rcMonitor.top;
        info.ptMaxSize.x = work.right - work.left;
        info.ptMaxSize.y = work.bottom - work.top;
    }
}

fn maximized_client_rect(work: RECT, inset: i32) -> RECT {
    RECT {
        left: work.left + inset,
        top: work.top + inset,
        right: (work.right - inset).max(work.left + inset + 1),
        bottom: (work.bottom - inset).max(work.top + inset + 1),
    }
}

fn paint_maximized_inset(hwnd: HWND, effective: ui::theme::EffectiveTheme) {
    let mut win_rect = RECT::default();
    let mut cli_rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_err()
        || unsafe { GetClientRect(hwnd, &mut cli_rect) }.is_err()
    {
        return;
    }
    let mut cli_origin = windows::Win32::Foundation::POINT { x: 0, y: 0 };
    if !unsafe { ClientToScreen(hwnd, &mut cli_origin) }.as_bool() {
        return;
    }
    let hdc = unsafe { GetWindowDC(Some(hwnd)) };
    if hdc.0.is_null() {
        return;
    }

    let left = cli_origin.x - win_rect.left;
    let top = cli_origin.y - win_rect.top;
    let right = left + (cli_rect.right - cli_rect.left);
    let bottom = top + (cli_rect.bottom - cli_rect.top);
    unsafe { ExcludeClipRect(hdc, left, top, right, bottom) };

    let win_w = (win_rect.right - win_rect.left).max(1) as f32;
    let win_h = (win_rect.bottom - win_rect.top).max(1) as f32;
    if let Some(canvas) = ui::draw::GraphicsCanvas::from_hdc(hdc) {
        let palette = ui::theme_palette::palette_for(effective);
        canvas.fill_rect_gradient([0.0, 0.0, win_w, win_h], &palette.toolbar_gradient);
    }

    unsafe { ReleaseDC(Some(hwnd), hdc) };
}

fn hit_test_borderless(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let pt_x = (lparam.0 & 0xFFFF) as i16 as i32;
    let pt_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    let mut win_rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut win_rect) }.is_err() {
        return LRESULT(HTCLIENT as isize);
    }
    let dpi = ui::window_dpi(hwnd);
    let border = (6 * dpi as i32) / 96;
    let caption_h = (ui::tab_bar::TAB_BAR_HEIGHT * dpi as i32) / 96;
    let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
    LRESULT(hit_test_rect(pt_x, pt_y, win_rect, border, caption_h, zoomed) as isize)
}

fn hit_test_rect(
    pt_x: i32,
    pt_y: i32,
    rect: RECT,
    border: i32,
    caption_height: i32,
    is_zoomed: bool,
) -> u32 {
    if is_zoomed {
        return HTCLIENT;
    }

    let on_left = pt_x >= rect.left && pt_x < rect.left + border;
    let on_right = pt_x <= rect.right && pt_x > rect.right - border;
    let on_top = pt_y >= rect.top && pt_y < rect.top + border;
    let on_bottom = pt_y <= rect.bottom && pt_y > rect.bottom - border;

    match (on_left, on_top, on_right, on_bottom) {
        (true, true, _, _) => return HTTOPLEFT,
        (_, true, true, _) => return HTTOPRIGHT,
        (true, _, _, true) => return HTBOTTOMLEFT,
        (_, _, true, true) => return HTBOTTOMRIGHT,
        (true, _, _, _) => return HTLEFT,
        (_, _, true, _) => return HTRIGHT,
        (_, true, _, _) => return HTTOP,
        (_, _, _, true) => return HTBOTTOM,
        _ => {}
    }

    if pt_y >= rect.top && pt_y < rect.top + caption_height {
        HTCAPTION
    } else {
        HTCLIENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borderless_hit_test_handles_edges_corners_and_caption() {
        let r = RECT {
            left: 100,
            top: 50,
            right: 1100,
            bottom: 850,
        };
        assert_eq!(hit_test_rect(101, 51, r, 6, 36, false), HTTOPLEFT);
        assert_eq!(hit_test_rect(1099, 51, r, 6, 36, false), HTTOPRIGHT);
        assert_eq!(hit_test_rect(101, 849, r, 6, 36, false), HTBOTTOMLEFT);
        assert_eq!(hit_test_rect(1099, 849, r, 6, 36, false), HTBOTTOMRIGHT);
        assert_eq!(hit_test_rect(500, 52, r, 6, 36, false), HTTOP);
        assert_eq!(hit_test_rect(500, 70, r, 6, 36, false), HTCAPTION);
        assert_eq!(hit_test_rect(500, 70, r, 6, 36, true), HTCLIENT);
        assert_eq!(hit_test_rect(500, 200, r, 6, 36, false), HTCLIENT);
    }

    #[test]
    fn maximized_inset_uses_work_area_with_taskbar_gap() {
        // Intentionally inset from rcWork (not rcMonitor) and constrain WM_GETMINMAXINFO
        // to rcWork so the maximized WS_POPUP frame stops above the taskbar and keeps
        // taskbar clicks, hover, Auto-Hide, and Aero Peek working.
        let mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1032,
            },
            dwFlags: 0,
        };
        let work = effective_maximized_work_area(mi);
        let r = maximized_client_rect(work, 6);
        assert_eq!(r.left - work.left, 6);
        assert_eq!(r.top - work.top, 6);
        assert_eq!(work.right - r.right, 6);
        assert_eq!(work.bottom - r.bottom, 6);
    }

    #[test]
    fn auto_hide_work_area_preserves_bottom_edge_clearance() {
        let full = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: full,
            rcWork: full,
            dwFlags: 0,
        };
        let work = effective_maximized_work_area(mi);
        assert_eq!(work.bottom, 1078);
    }
}
