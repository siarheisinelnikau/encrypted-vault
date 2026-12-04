//! Isolated render-save-exit using the application’s actual Win32 controls and GDI resources.

use super::{
    CONFIRM, Icons, PASSWORD, PATH, Page, Splash, Ui, UiCell, UpdateView,
    canvas::{GdiPlus, Surface},
    wide, window_proc,
};
use crate::{
    app::Snapshot,
    error::Result,
    preferences::{Language, Preferences, Theme},
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    path::PathBuf,
    ptr,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        LibraryLoader::GetModuleHandleW,
    },
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

/// Isolated, hidden-window render-save-exit mode. It never starts a controller, tray, network,
/// filesystem runtime or settings session. Requires a Windows desktop for native control printing.
pub fn screenshot(args: &[std::ffi::OsString]) -> Result<()> {
    use crate::{error::VaultError, preferences::RecentVault};
    if args.len() != 6 {
        return Err(VaultError::InvalidPath);
    }
    let output = PathBuf::from(&args[2]);
    if !output.is_absolute() || output.exists() {
        return Err(VaultError::InvalidPath);
    }
    let screen = args[3].to_str().ok_or(VaultError::InvalidPath)?;
    // Milliseconds into the splash: the door arriving, the charge once it is unlocked, the
    // door swinging open and the iris opening onto the page.
    let splash = match screen {
        "splash-start" => Some(0),
        "splash" => Some(800),
        "splash-open" => Some(1180),
        "splash-handoff" => Some(1400),
        _ => None,
    }
    .map(|ms| Splash::Capture(Duration::from_millis(ms)));
    let page = match screen {
        _ if splash.is_some() => Page::Home,
        "home" | "empty" => Page::Home,
        "settings" => Page::Settings,
        "create" => Page::Add(true),
        "open" => Page::Add(false),
        "unlock" => Page::Unlock(0),
        _ => return Err(VaultError::InvalidPath),
    };
    let locale = args[4].to_str().ok_or(VaultError::InvalidPath)?;
    let language = Language::ALL
        .into_iter()
        .find(|l| l.code() == locale)
        .ok_or(VaultError::InvalidPath)?;
    let theme = match args[5].to_str() {
        Some("light") => Theme::Light,
        Some("dark") => Theme::Dark,
        _ => return Err(VaultError::InvalidPath),
    };
    // Only capture-owned process exits on a deadline. Main returns immediately on success.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(8));
        std::process::exit(3);
    });
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32);
    }
    let _gdiplus = GdiPlus::start();
    let instance = unsafe { GetModuleHandleW(ptr::null()) };
    let icons = Icons::load(instance)?;
    let icon = icons.large;
    let small_icon = icons.small;
    let class = wide("EncryptedVault.IsolatedCapture");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hIcon: icon,
        lpszClassName: class.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    if unsafe { RegisterClassW(&wc) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut p = Preferences {
        language,
        theme,
        ..Default::default()
    };
    if screen != "empty" {
        p.vaults.push(RecentVault {
            alias: "Personal".into(),
            path: PathBuf::from("C:\\Vault fixtures\\Personal"),
        });
        p.vaults.push(RecentVault {
            alias: "Archive".into(),
            path: PathBuf::from("C:\\Vault fixtures\\Archive"),
        });
    }
    let ui = Box::new(UiCell {
        state: RefCell::new(Ui {
            hwnd: ptr::null_mut(),
            icon,
            small_icon,
            font: ptr::null_mut(),
            title_font: ptr::null_mut(),
            small_font: ptr::null_mut(),
            background: ptr::null_mut(),
            surface: ptr::null_mut(),
            controls: BTreeMap::new(),
            next_label: 1000,
            snapshot: Snapshot {
                preferences: p,
                mounted: BTreeMap::new(),
            },
            drive_available: false,
            backend: None,
            page,
            splash,
            workspace: None,
            stage: super::splash::Stage::default(),
            print_requested: false,
            repaint_requested: false,
            selected: 0,
            path: if screen == "open" {
                "C:\\Vault fixtures\\Personal"
            } else {
                "C:\\Vault fixtures\\New vault"
            }
            .into(),
            message: "security_note",
            message_error: false,
            busy: false,
            dirty: false,
            return_home: false,
            update: UpdateView::Idle,
            tray_added: false,
            tray_tip: String::new(),
            taskbar_message: 0,
            system_motion: false,
            paints: 0,
            capture_mode: true,
            last_placement: None,
        }),
        pending_wake: Cell::new(false),
        pending_restore: Cell::new(false),
        closing: Cell::new(false),
    });
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let width = (680 * dpi / 96) as i32;
    let height = (720 * dpi / 96) as i32;
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Encrypted Vault capture").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            width,
            height,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            &*ui as *const UiCell as _,
        )
    };
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    let result = capture_client(&ui, hwnd, &output);
    unsafe {
        DestroyWindow(hwnd);
    }
    {
        let state = ui.state.borrow();
        unsafe {
            for font in [state.font, state.title_font, state.small_font] {
                DeleteObject(font);
            }
            for brush in [state.background, state.surface] {
                DeleteObject(brush);
            }
            CoUninitialize();
        }
    }
    result
}

fn capture_client(ui: &UiCell, hwnd: HWND, path: &std::path::Path) -> Result<()> {
    use crate::error::VaultError;
    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect) };
    let (width, height) = (rect.right, rect.bottom);
    if width <= 0 || height <= 0 || width > 4096 || height > 4096 {
        return Err(VaultError::TooLarge);
    }
    let splash = ui.state.borrow().showing_splash();
    if splash {
        // The splash reveals the printed page while its controls stay hidden.
        let workspace = print_workspace(ui, hwnd);
        ui.state.borrow_mut().workspace = workspace;
    }
    let surface = Surface::new(width, height).ok_or_else(std::io::Error::last_os_error)?;
    unsafe {
        SendMessageW(
            hwnd,
            WM_PRINTCLIENT,
            surface.dc() as usize,
            PRF_CLIENT as isize,
        )
    };
    if !splash {
        print_controls(ui, hwnd, surface.dc());
    }
    let mut rgba = surface.pixels().to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    crate::capture::save_png(path, width as u32, height as u32, &rgba)
}

/// Prints the page as it shows without the splash: the window background and every control the
/// page shows, including controls that stay hidden while the splash plays over them.
pub(super) fn print_workspace(cell: &UiCell, hwnd: HWND) -> Option<Surface> {
    let mut client = RECT::default();
    unsafe { GetClientRect(hwnd, &mut client) };
    let surface = Surface::new(client.right, client.bottom)?;
    cell.state
        .try_borrow()
        .ok()?
        .draw_workspace_background(surface.dc(), client);
    print_controls(cell, hwnd, surface.dc());
    Some(surface)
}

/// Prints each control the page shows at its place in the client area. No borrow of the window
/// state is held while a control prints, so owner-drawn controls can paint through the parent.
fn print_controls(cell: &UiCell, hwnd: HWND, dc: HDC) {
    let controls = cell.state.borrow().shown_controls();
    for (id, control) in controls {
        // SAFETY: the controls are live children of hwnd and the DC belongs to the caller.
        unsafe {
            let mut bounds = RECT::default();
            GetWindowRect(control, &mut bounds);
            let mut origin = POINT {
                x: bounds.left,
                y: bounds.top,
            };
            ScreenToClient(hwnd, &mut origin);
            let saved = SaveDC(dc);
            SetViewportOrgEx(dc, origin.x, origin.y, ptr::null_mut());
            IntersectClipRect(
                dc,
                0,
                0,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
            );
            SendMessageW(
                control,
                WM_PRINT,
                dc as usize,
                (PRF_NONCLIENT | PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND) as isize,
            );
            if [PATH, PASSWORD, CONFIRM].contains(&id) {
                print_edit(
                    &cell.state.borrow(),
                    id,
                    dc,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                );
            }
            RestoreDC(dc, saved);
        }
    }
}

fn print_edit(ui: &Ui, id: u16, dc: HDC, width: i32, height: i32) {
    let mut bounds = RECT {
        right: width,
        bottom: height,
        ..Default::default()
    };
    // Print the real edit fixture into the native text area. The parent paints the field frame.
    unsafe {
        FillRect(dc, &bounds, ui.surface);
        if id == PATH {
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, ui.palette().text);
            SelectObject(dc, ui.font);
            DrawTextW(
                dc,
                wide(&ui.input(id)).as_ptr(),
                -1,
                &mut bounds,
                DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
    }
}
