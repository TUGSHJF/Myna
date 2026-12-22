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
use windows::Win32::Graphics::Gdi::{UpdateWindow, COLOR_BTNFACE, HBRUSH, HDC};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F5, VK_LEFT, VK_RIGHT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateAcceleratorTableW, CreateWindowExW, DefWindowProcW, DestroyAcceleratorTable,
    DispatchMessageW, GetAncestor, GetMessageW, GetWindowLongPtrW, LoadCursorW, MessageBoxW,
    PostQuitMessage, RegisterClassExW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateAcceleratorW, TranslateMessage, ACCEL, CW_USEDEFAULT, FALT, FCONTROL, FSHIFT,
    FVIRTKEY, GA_ROOT, GWLP_USERDATA, IDC_ARROW, MB_ICONERROR, MB_OK, MINMAXINFO, MSG,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOW, WM_COMMAND, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_MOVE, WM_NCDESTROY, WM_SETFOCUS,
    WM_SETTINGCHANGE, WM_SIZE, WNDCLASSEXW, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW,
};

use app::{
    App, ID_ACCEL_BACK, ID_ACCEL_FOCUS_ADDRESS, ID_ACCEL_FORWARD, ID_ACCEL_NEW_PRIVATE,
    ID_ACCEL_RELOAD,
};
use config::Config;
use ui::draw::GdiPlusGuard;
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
    ];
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
    let initial_title = to_wide(if is_private { "Myna (Private)" } else { "Myna" });

    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(class_name.as_ptr()),
            PCWSTR(initial_title.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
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
        WM_GETMINMAXINFO => {
            let info = lparam.0 as *mut MINMAXINFO;
            if !info.is_null() {
                let dpi = ui::window_dpi(hwnd);
                unsafe {
                    (*info).ptMinTrackSize.x = (640 * dpi as i32) / 96;
                    (*info).ptMinTrackSize.y = (420 * dpi as i32) / 96;
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SIZE => {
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
