//! Placement of the main Win32 window in the current monitor work area.

use crate::preferences::WindowPlacement;
use std::ptr;
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
        MonitorFromWindow,
    },
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            GetWindowRect, IsIconic, IsZoomed, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
        },
    },
};

const MIN_WIDTH: i32 = 680;
const MIN_HEIGHT: i32 = 760;

fn work_area(monitor: HMONITOR) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the desktop owns the monitor handle. The structure is writable for this call.
    if !monitor.is_null() && unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        Some(info.rcWork)
    } else {
        None
    }
}

fn window_work_area(hwnd: HWND) -> Option<RECT> {
    // SAFETY: hwnd belongs to the calling UI.
    work_area(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
}

fn window_bounds(hwnd: HWND) -> Option<RECT> {
    let mut bounds = RECT::default();
    // SAFETY: hwnd belongs to the calling UI and bounds is writable.
    if unsafe { GetWindowRect(hwnd, &mut bounds) } != 0 {
        Some(bounds)
    } else {
        None
    }
}

pub(super) fn workspace(saved: WindowPlacement) -> Option<RECT> {
    let bounds = RECT {
        left: saved.left,
        top: saved.top,
        right: saved.left.saturating_add(saved.width),
        bottom: saved.top.saturating_add(saved.height),
    };
    // SAFETY: the input is a rectangle in physical, signed screen coordinates.
    work_area(unsafe { MonitorFromRect(&bounds, MONITOR_DEFAULTTONEAREST) })
}

pub(super) fn remember(hwnd: HWND) -> Option<WindowPlacement> {
    // A zoomed window and a minimized window do not describe the user's normal bounds.
    if unsafe { IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 } {
        return None;
    }
    let bounds = window_bounds(hwnd)?;
    let work = window_work_area(hwnd)?;
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    Some(placement(bounds, work, dpi))
}

fn placement(bounds: RECT, work: RECT, dpi: u32) -> WindowPlacement {
    WindowPlacement {
        left: bounds.left,
        top: bounds.top,
        width: bounds.right - bounds.left,
        height: bounds.bottom - bounds.top,
        work_left: work.left,
        work_top: work.top,
        dpi,
    }
}

pub(super) fn minimum(hwnd: HWND) -> (i32, i32) {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let scaled = (MIN_WIDTH * dpi as i32 / 96, MIN_HEIGHT * dpi as i32 / 96);
    window_work_area(hwnd).map_or(scaled, |work| {
        (
            scaled.0.min(work.right - work.left),
            scaled.1.min(work.bottom - work.top),
        )
    })
}

pub(super) fn restore(hwnd: HWND, saved: Option<(WindowPlacement, RECT)>) {
    if let Some((saved, work)) = saved {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        set_bounds(hwnd, fit(saved, work, dpi));
    } else {
        constrain(hwnd);
    }
}

pub(super) fn constrain(hwnd: HWND) {
    let (Some(bounds), Some(work)) = (window_bounds(hwnd), window_work_area(hwnd)) else {
        return;
    };
    if bounds.left >= work.left
        && bounds.top >= work.top
        && bounds.right <= work.right
        && bounds.bottom <= work.bottom
    {
        return;
    }
    if unsafe { IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 } {
        return;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    set_bounds(hwnd, fit(placement(bounds, work, dpi), work, dpi));
}

fn fit(saved: WindowPlacement, work: RECT, dpi: u32) -> RECT {
    let scaled = |value: i64| {
        let old_dpi = i64::from(saved.dpi);
        (value * i64::from(dpi) + value.signum() * old_dpi / 2) / old_dpi
    };
    let extent = |logical_min, old_extent, desktop_extent| {
        let logical_min = i64::from(logical_min) * i64::from(dpi) / 96;
        let available = i64::from(desktop_extent);
        scaled(i64::from(old_extent)).clamp(logical_min.min(available), available) as i32
    };
    let width = extent(MIN_WIDTH, saved.width, work.right - work.left);
    let height = extent(MIN_HEIGHT, saved.height, work.bottom - work.top);
    let left = (i64::from(work.left) + scaled(i64::from(saved.left) - i64::from(saved.work_left)))
        .clamp(i64::from(work.left), i64::from(work.right - width)) as i32;
    let top = (i64::from(work.top) + scaled(i64::from(saved.top) - i64::from(saved.work_top)))
        .clamp(i64::from(work.top), i64::from(work.bottom - height)) as i32;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

fn set_bounds(hwnd: HWND, bounds: RECT) {
    // SAFETY: this only sizes the calling UI's normal window and leaves focus and Z order alone.
    unsafe {
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    fn edges(r: RECT) -> (i32, i32, i32, i32) {
        (r.left, r.top, r.right, r.bottom)
    }

    #[test]
    fn restores_on_a_negative_origin_with_changed_dpi() {
        let old_work = rect(-1920, 0, 0, 1040);
        let saved = placement(rect(-1800, 110, -1030, 910), old_work, 96);
        let work = rect(-2400, -180, 0, 1320);
        assert_eq!(edges(fit(saved, work, 144)), (-2220, -15, -1065, 1185));
    }

    #[test]
    fn detached_monitor_and_smaller_work_area_keep_the_title_visible() {
        let saved = placement(rect(-2250, 440, -950, 1840), rect(-2400, 0, 0, 2000), 120);
        let work = rect(52, 24, 852, 624);
        assert_eq!(edges(fit(saved, work, 96)), edges(work));
    }

    #[test]
    fn clamps_invalid_coordinates_inside_the_reserved_taskbar() {
        let saved = placement(
            rect(90_000, -42_000, 90_720, -41_200),
            rect(0, 0, 1920, 1080),
            96,
        );
        assert_eq!(
            edges(fit(saved, rect(48, 36, 1920, 1020), 96)),
            (1200, 36, 1920, 836)
        );
    }
}
