//! Shared paint for native controls. Their input and accessibility stay with Win32.

use super::{Ui, UiCell};
use std::mem::size_of;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::*,
    UI::{
        Controls::BST_CHECKED,
        Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled},
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub(super) const CONTROL_RADIUS: i32 = 8;

pub(super) fn fill(dc: HDC, area: RECT, color: u32) {
    // SAFETY: FillRect borrows the brush for this draw only.
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, &area, brush);
        DeleteObject(brush);
    }
}

pub(super) fn mix(first: u32, second: u32, amount: f32) -> u32 {
    [0, 8, 16].into_iter().fold(0, |color, shift| {
        let a = ((first >> shift) & 255) as f32;
        let b = ((second >> shift) & 255) as f32;
        color | (((a + (b - a) * amount).round() as u32) << shift)
    })
}

pub(super) fn rounded(dc: HDC, area: RECT, radius: i32, surface: u32, edge: u32, behind: u32) {
    let radius = radius
        .min((area.right - area.left) / 2)
        .min((area.bottom - area.top) / 2);
    if radius < 2 {
        fill(dc, area, surface);
        return;
    }
    for (inset, color) in [(0, edge), (1, surface)] {
        fill(
            dc,
            RECT {
                left: area.left + radius,
                top: area.top + inset,
                right: area.right - radius,
                bottom: area.bottom - inset,
            },
            color,
        );
        fill(
            dc,
            RECT {
                left: area.left + inset,
                top: area.top + radius,
                right: area.right - inset,
                bottom: area.bottom - radius,
            },
            color,
        );
    }

    // Only the four small corner tiles need subpixel coverage. The interior stays fast GDI fills.
    let mut corner = Vec::with_capacity((radius * radius) as usize);
    let far = radius - 1;
    let r = radius as f32;
    for y in 0..radius {
        for x in 0..radius {
            let distance = (r - x as f32 - 0.5).hypot(r - y as f32 - 0.5);
            let outer = (r + 0.5 - distance).clamp(0.0, 1.0);
            let inner = (r - 0.5 - distance).clamp(0.0, 1.0);
            let color = mix(mix(behind, edge, outer), surface, inner);
            corner.push(color.swap_bytes() >> 8);
        }
    }
    let mut pixels = vec![0; corner.len()];
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: radius,
            biHeight: -radius,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    for (right, bottom) in [(false, false), (true, false), (false, true), (true, true)] {
        for y in 0..radius {
            let y_src = if bottom { far - y } else { y };
            for x in 0..radius {
                let x_src = if right { far - x } else { x };
                pixels[(y * radius + x) as usize] = corner[(y_src * radius + x_src) as usize];
            }
        }
        let x = if right {
            area.right - radius
        } else {
            area.left
        };
        let y = if bottom {
            area.bottom - radius
        } else {
            area.top
        };
        // SAFETY: the top-down RGB tile and its descriptor are alive through the copy.
        unsafe {
            SetDIBitsToDevice(
                dc,
                x,
                y,
                radius as u32,
                radius as u32,
                0,
                0,
                0,
                radius as u32,
                pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Face {
    Combo = 1,
    Checkbox = 2,
}

pub(super) fn style(hwnd: HWND, face: Face) {
    // SAFETY: the child is owned by this UI thread. The subclass stores only the face ID.
    unsafe { SetWindowSubclass(hwnd, Some(paint_face), face as usize, 0) };
}

unsafe extern "system" fn paint_face(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: the child belongs to our parent HWND, whose UiCell outlives its controls.
    unsafe {
        if matches!(
            message,
            WM_PAINT | WM_PRINT | WM_PRINTCLIENT | WM_ERASEBKGND
        ) {
            let owner = GetWindowLongPtrW(GetParent(hwnd), GWLP_USERDATA) as *const UiCell;
            if let Some(owner) = owner.as_ref()
                && let Ok(ui) = owner.state.try_borrow()
            {
                if message == WM_ERASEBKGND {
                    return 1;
                }
                let paint = |dc| {
                    let mut area = RECT::default();
                    GetClientRect(hwnd, &mut area);
                    if id == Face::Combo as usize {
                        combo_face(&ui, hwnd, dc, area);
                    } else {
                        checkbox_face(&ui, hwnd, dc, area);
                    }
                };
                if message == WM_PAINT {
                    let mut context = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut context);
                    if !dc.is_null() {
                        paint(dc);
                    }
                    EndPaint(hwnd, &context);
                } else if wparam != 0 {
                    paint(wparam as HDC);
                }
                return 0;
            }
        }
        let result = DefSubclassProc(hwnd, message, wparam, lparam);
        if matches!(
            message,
            WM_SETFOCUS
                | WM_KILLFOCUS
                | WM_ENABLE
                | WM_LBUTTONUP
                | WM_KEYUP
                | BM_SETCHECK
                | CB_SETCURSEL
                | CB_SHOWDROPDOWN
        ) {
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
        result
    }
}

fn combo_face(ui: &Ui, hwnd: HWND, dc: HDC, mut area: RECT) {
    let p = ui.palette();
    // SAFETY: the native combo is live and returns the selected item's required buffer size.
    unsafe {
        let enabled = IsWindowEnabled(hwnd) != 0;
        let focus = GetFocus() == hwnd;
        let tone = if enabled { p.text } else { p.muted };
        rounded(
            dc,
            area,
            ui.scale(CONTROL_RADIUS),
            p.surface,
            if focus { p.accent } else { p.line },
            p.background,
        );
        let x = area.right - ui.scale(17);
        let y = (area.top + area.bottom) / 2;
        let width = ui.scale(4);
        line(
            dc,
            tone,
            ui.scale(1),
            &[
                POINT {
                    x: x - width,
                    y: y - 2,
                },
                POINT { x, y: y + 2 },
                POINT {
                    x: x + width,
                    y: y - 2,
                },
            ],
        );
        let index = SendMessageW(hwnd, CB_GETCURSEL, 0, 0);
        if index < 0 {
            return;
        }
        let length = SendMessageW(hwnd, CB_GETLBTEXTLEN, index as usize, 0);
        if length < 0 {
            return;
        }
        let mut label = vec![0u16; length as usize + 1];
        if SendMessageW(
            hwnd,
            CB_GETLBTEXT,
            index as usize,
            label.as_mut_ptr() as isize,
        ) < 0
        {
            return;
        }
        area.left += ui.scale(10);
        area.right -= ui.scale(32);
        SetBkMode(dc, TRANSPARENT as i32);
        let font = SelectObject(dc, ui.font);
        SetTextColor(dc, tone);
        DrawTextW(
            dc,
            label.as_ptr(),
            length as i32,
            &mut area,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(dc, font);
    }
}

fn checkbox_face(ui: &Ui, hwnd: HWND, dc: HDC, mut area: RECT) {
    let p = ui.palette();
    let size = ui.scale(16);
    let y = (area.bottom - size) / 2;
    let mark = RECT {
        left: 1,
        top: y,
        right: 1 + size,
        bottom: y + size,
    };
    fill(dc, area, p.background);
    // SAFETY: the control keeps the native checked/focus/disabled state and owns its label.
    unsafe {
        let enabled = IsWindowEnabled(hwnd) != 0;
        let selected = SendMessageW(hwnd, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
        let color = if selected && enabled {
            p.accent
        } else {
            p.surface
        };
        let edge = if GetFocus() == hwnd || selected && enabled {
            p.accent
        } else {
            p.line
        };
        rounded(dc, mark, ui.scale(4), color, edge, p.background);
        if selected {
            let pen = if enabled { p.accent_text } else { p.muted };
            line(
                dc,
                pen,
                ui.scale(2),
                &[
                    POINT {
                        x: mark.left + ui.scale(4),
                        y: y + ui.scale(8),
                    },
                    POINT {
                        x: mark.left + ui.scale(7),
                        y: y + ui.scale(11),
                    },
                    POINT {
                        x: mark.left + ui.scale(12),
                        y: y + ui.scale(5),
                    },
                ],
            );
        }
        let mut title = [0u16; 512];
        let length = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        let font = SelectObject(dc, ui.font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, if enabled { p.text } else { p.muted });
        area.left = mark.right + ui.scale(9);
        let mut needed = area;
        let flags = DT_WORDBREAK | DT_NOPREFIX;
        DrawTextW(dc, title.as_ptr(), length, &mut needed, flags | DT_CALCRECT);
        let text_height = needed.bottom - needed.top;
        area.top = ((area.bottom - text_height) / 2).max(0);
        DrawTextW(dc, title.as_ptr(), length, &mut area, flags);
        SelectObject(dc, font);
    }
}

fn line(dc: HDC, color: u32, width: i32, points: &[POINT]) {
    // SAFETY: restore the DC's previous pen before deleting the one owned by this draw.
    unsafe {
        let pen = CreatePen(PS_SOLID, width.max(1), color);
        let previous = SelectObject(dc, pen);
        Polyline(dc, points.as_ptr(), points.len() as i32);
        SelectObject(dc, previous);
        DeleteObject(pen);
    }
}
