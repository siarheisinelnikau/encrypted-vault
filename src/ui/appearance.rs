//! Resources, palette, and CPU drawing for the native window.

use super::{
    CHECK, CONFIRM, CREATE, DOWNLOAD, LIST, OPEN, OPEN_DRIVE, PASSWORD, PATH, PRIMARY, Page,
    SUBMIT, Ui, UpdateView,
    controls::{CONTROL_RADIUS, fill, mix, rounded},
    splash, wide,
};
use crate::{error::Result, preferences::Theme};
use std::{ptr, time::Instant};
use windows_sys::Win32::{
    Foundation::{HINSTANCE, RECT},
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::GetFocus, WindowsAndMessaging::*},
};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub(super) background: u32,
    pub(super) surface: u32,
    pub(super) text: u32,
    pub(super) muted: u32,
    pub(super) line: u32,
    pub(super) accent: u32,
    pub(super) accent_text: u32,
    pub(super) selected: u32,
    pub(super) error: u32,
}
const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}
impl Palette {
    pub(super) fn for_theme(theme: Theme) -> Self {
        match theme {
            Theme::Light => Self {
                background: rgb(246, 247, 249),
                surface: rgb(255, 255, 255),
                text: rgb(29, 37, 48),
                muted: rgb(74, 86, 102),
                line: rgb(210, 217, 225),
                accent: rgb(47, 65, 84),
                accent_text: rgb(255, 255, 255),
                selected: rgb(230, 236, 243),
                error: rgb(155, 44, 49),
            },
            Theme::Dark => Self {
                background: rgb(23, 27, 34),
                surface: rgb(32, 38, 47),
                text: rgb(235, 239, 244),
                muted: rgb(174, 185, 197),
                line: rgb(65, 76, 90),
                accent: rgb(177, 198, 219),
                accent_text: rgb(22, 33, 45),
                selected: rgb(46, 60, 78),
                error: rgb(255, 172, 170),
            },
        }
    }
}

pub(super) struct Icons {
    pub(super) large: HICON,
    pub(super) small: HICON,
}

impl Icons {
    pub(super) fn load(module: HINSTANCE) -> Result<Self> {
        // Win32 treats this pointer-shaped argument as the integer resource ID, not an address.
        let resource = ptr::without_provenance(1);
        // SAFETY: the module is live and compiled with the icon resource. LoadImageW returns
        // private icon handles because LR_SHARED is omitted.
        let icons = unsafe {
            let dpi = GetDpiForSystem();
            let tray = GetSystemMetricsForDpi(SM_CXSMICON, dpi).max(16);
            Self {
                large: LoadImageW(module, resource, IMAGE_ICON, 80, 80, LR_DEFAULTCOLOR) as HICON,
                small: LoadImageW(module, resource, IMAGE_ICON, tray, tray, LR_DEFAULTCOLOR)
                    as HICON,
            }
        };
        if icons.large.is_null() || icons.small.is_null() {
            return Err(std::io::Error::other("Could not load the application icon").into());
        }
        Ok(icons)
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        // SAFETY: these are private handles. Their window has been destroyed before this drop.
        unsafe {
            if !self.large.is_null() {
                DestroyIcon(self.large);
            }
            if !self.small.is_null() {
                DestroyIcon(self.small);
            }
        }
    }
}

impl Ui {
    pub(super) fn setup_resources(&mut self) {
        unsafe {
            for font in [self.font, self.title_font, self.small_font] {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
            for brush in [self.background, self.surface] {
                if !brush.is_null() {
                    DeleteObject(brush);
                }
            }
            let name = wide("Segoe UI");
            self.font = CreateFontW(
                -self.scale(15),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32,
                name.as_ptr(),
            );
            self.title_font = CreateFontW(
                -self.scale(24),
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32,
                name.as_ptr(),
            );
            self.small_font = CreateFontW(
                -self.scale(13),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32,
                name.as_ptr(),
            );
            self.workspace = None;
            self.background = CreateSolidBrush(self.palette().background);
            self.surface = CreateSolidBrush(self.palette().surface);
            let dark: i32 = (self.snapshot.preferences.theme == Theme::Dark) as i32;
            DwmSetWindowAttribute(self.hwnd, 20, &dark as *const _ as _, 4);
        }
    }

    /// Paints the window. For a splash frame, answers whether it reached the window.
    pub(super) fn paint(&mut self) -> Option<bool> {
        unsafe {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(self.hwnd, &mut paint);
            let area = paint.rcPaint;
            let splash = if !dc.is_null() && area.left < area.right && area.top < area.bottom {
                self.draw_background(dc)
            } else {
                None
            };
            EndPaint(self.hwnd, &paint);
            splash
        }
    }
    /// Draws the splash or the page background. For a splash frame, answers whether it drew.
    pub(super) fn draw_background(&mut self, dc: HDC) -> Option<bool> {
        let mut rect = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut rect) };
        self.paints += 1;
        if let Some(playback) = self.splash {
            let now = Instant::now();
            let scale = self.dpi_scale();
            let scene = splash::Scene::new(
                playback.time(now).as_secs_f32() * 1000.0,
                playback.dismissal(now),
                rect.right as f32 / scale,
                rect.bottom as f32 / scale,
            );
            if scene.needs_workspace()
                && self
                    .workspace
                    .as_ref()
                    .is_none_or(|page| (page.width, page.height) != (rect.right, rect.bottom))
            {
                self.print_requested = true;
            }
            let mut stage = std::mem::take(&mut self.stage);
            let painted = splash::paint(self, &mut stage, dc, rect, &scene);
            self.stage = stage;
            return Some(painted);
        }
        self.draw_workspace_background(dc, rect);
        None
    }

    pub(super) fn draw_workspace_background(&self, dc: HDC, rect: RECT) {
        unsafe {
            FillRect(dc, &rect, self.background);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, self.palette().text);
            SelectObject(dc, self.title_font);
            DrawIconEx(
                dc,
                self.scale(28),
                self.scale(28),
                self.icon,
                self.scale(40),
                self.scale(40),
                0,
                ptr::null_mut(),
                DI_NORMAL,
            );
            let mut title = RECT {
                left: self.scale(84),
                top: self.scale(22),
                right: rect.right - self.scale(196),
                bottom: self.scale(56),
            };
            let value = wide(self.t("app_title"));
            DrawTextW(
                dc,
                value.as_ptr(),
                -1,
                &mut title,
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            SelectObject(dc, self.small_font);
            SetTextColor(dc, self.palette().muted);
            let mut subtitle = RECT {
                left: self.scale(84),
                top: self.scale(58),
                right: rect.right - self.scale(28),
                bottom: self.scale(82),
            };
            let value = wide(self.t("tagline"));
            DrawTextW(
                dc,
                value.as_ptr(),
                -1,
                &mut subtitle,
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            let pen = CreatePen(PS_SOLID, 1, self.palette().line);
            let old = SelectObject(dc, pen);
            MoveToEx(dc, self.scale(28), self.scale(94), ptr::null_mut());
            LineTo(dc, rect.right - self.scale(28), self.scale(94));
            SelectObject(dc, old);
            DeleteObject(pen);
            for id in [PATH, PASSWORD, CONFIRM] {
                if let Some(field) = self.controls.get(&id) {
                    let p = self.palette();
                    rounded(
                        dc,
                        self.control_rect(field.placement),
                        self.scale(CONTROL_RADIUS),
                        p.surface,
                        if GetFocus() == field.hwnd {
                            p.accent
                        } else {
                            p.line
                        },
                        p.background,
                    );
                }
            }
            if self.page == Page::Home && self.snapshot.preferences.vaults.is_empty() {
                self.draw_empty_panel(dc, rect.right);
            }
        }
    }

    fn draw_empty_panel(&self, dc: HDC, width: i32) {
        let palette = self.palette();
        rounded(
            dc,
            RECT {
                left: self.scale(28),
                top: self.scale(168),
                right: width - self.scale(28),
                bottom: self.scale(423),
            },
            self.scale(12),
            palette.surface,
            palette.line,
            palette.background,
        );
        // SAFETY: the window owns the DC and icon for the duration of this paint.
        unsafe {
            DrawIconEx(
                dc,
                self.scale(52),
                self.scale(190),
                self.icon,
                self.scale(48),
                self.scale(48),
                0,
                ptr::null_mut(),
                DI_NORMAL,
            );
        }
    }

    fn is_primary(&self, id: u16) -> bool {
        match self.page {
            Page::Home if self.snapshot.preferences.vaults.is_empty() => id == CREATE,
            Page::Home if self.mounted_letter().is_some() => id == OPEN_DRIVE,
            Page::Home => id == PRIMARY,
            Page::Settings if matches!(self.update, UpdateView::Available(_)) => id == DOWNLOAD,
            Page::Settings => id == CHECK,
            _ => id == SUBMIT,
        }
    }
    pub(super) fn draw_item(&self, item: &DRAWITEMSTRUCT) {
        if item.CtlType == ODT_COMBOBOX {
            self.draw_combo(item);
            return;
        }
        unsafe {
            let p = self.palette();
            let dc = item.hDC;
            let mut r = item.rcItem;
            if item.CtlID == LIST as u32 {
                let Some(vault) = self.snapshot.preferences.vaults.get(item.itemID as usize) else {
                    return;
                };
                let selected = item.itemState & ODS_SELECTED != 0;
                fill(dc, r, p.background);
                let mut row = r;
                InflateRect(&mut row, -self.scale(1), -self.scale(3));
                rounded(
                    dc,
                    row,
                    self.scale(CONTROL_RADIUS),
                    if selected { p.selected } else { p.surface },
                    if item.itemState & ODS_FOCUS != 0 {
                        p.accent
                    } else {
                        p.line
                    },
                    p.background,
                );
                SetBkMode(dc, TRANSPARENT as i32);
                DrawIconEx(
                    dc,
                    r.left + self.scale(14),
                    r.top + self.scale(18),
                    self.icon,
                    self.scale(24),
                    self.scale(24),
                    0,
                    ptr::null_mut(),
                    DI_NORMAL,
                );
                let mut title = RECT {
                    left: r.left + self.scale(54),
                    top: r.top + self.scale(12),
                    right: r.right - self.scale(168),
                    bottom: r.top + self.scale(36),
                };
                SelectObject(dc, self.font);
                SetTextColor(dc, p.text);
                DrawTextW(
                    dc,
                    wide(&vault.alias).as_ptr(),
                    -1,
                    &mut title,
                    DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                let state = if let Some(letter) = self.snapshot.mounted.get(&vault.path) {
                    format!("{} · {letter}:", self.t("unlocked"))
                } else {
                    self.t("locked").into()
                };
                let mut status = RECT {
                    left: r.right - self.scale(170),
                    top: r.top + self.scale(12),
                    right: r.right - self.scale(14),
                    bottom: r.top + self.scale(36),
                };
                SetTextColor(dc, if selected { p.text } else { p.muted });
                DrawTextW(
                    dc,
                    wide(&state).as_ptr(),
                    -1,
                    &mut status,
                    DT_SINGLELINE | DT_RIGHT | DT_END_ELLIPSIS,
                );
                let mut path = RECT {
                    left: r.left + self.scale(54),
                    top: r.top + self.scale(40),
                    right: r.right - self.scale(14),
                    bottom: r.bottom - self.scale(6),
                };
                SelectObject(dc, self.small_font);
                SetTextColor(dc, p.muted);
                DrawTextW(
                    dc,
                    wide(&vault.path.to_string_lossy()).as_ptr(),
                    -1,
                    &mut path,
                    DT_SINGLELINE | DT_PATH_ELLIPSIS,
                );
            } else {
                let primary = self.is_primary(item.CtlID as u16);
                let disabled = item.itemState & ODS_DISABLED != 0;
                let pressed = item.itemState & ODS_SELECTED != 0;
                let focused = item.itemState & ODS_FOCUS != 0;
                let empty_card = self.page == Page::Home
                    && self.snapshot.preferences.vaults.is_empty()
                    && matches!(item.CtlID as u16, CREATE | OPEN);
                let behind = if empty_card { p.surface } else { p.background };
                let focus_tone = if primary { p.accent_text } else { p.accent };
                let body = if disabled {
                    mix(behind, p.line, 0.3)
                } else if primary {
                    p.accent
                } else if empty_card {
                    p.background
                } else {
                    p.surface
                };
                let body = if pressed {
                    mix(body, focus_tone, 0.15)
                } else {
                    body
                };
                let edge = if focused {
                    if primary {
                        mix(body, focus_tone, 0.58)
                    } else {
                        p.accent
                    }
                } else if primary && !disabled {
                    body
                } else {
                    p.line
                };
                rounded(dc, r, self.scale(CONTROL_RADIUS), body, edge, behind);
                let mut label = [0u16; 512];
                GetWindowTextW(item.hwndItem, label.as_mut_ptr(), label.len() as i32);
                SetBkMode(dc, TRANSPARENT as i32);
                SelectObject(dc, self.font);
                SetTextColor(
                    dc,
                    if disabled {
                        p.muted
                    } else if primary {
                        p.accent_text
                    } else {
                        p.text
                    },
                );
                r.left += self.scale(10);
                r.right -= self.scale(10);
                DrawTextW(
                    dc,
                    label.as_ptr(),
                    -1,
                    &mut r,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
        }
    }

    fn draw_combo(&self, item: &DRAWITEMSTRUCT) {
        let mut bounds = item.rcItem;
        let palette = self.palette();
        let selected = item.itemState & ODS_SELECTED != 0;
        // SAFETY: DRAWITEMSTRUCT comes from the current native control callback. CB_GETLBTEXT
        // writes into an owned buffer sized by CB_GETLBTEXTLEN, including its terminator.
        unsafe {
            let brush = CreateSolidBrush(if selected {
                palette.selected
            } else {
                palette.surface
            });
            FillRect(item.hDC, &bounds, brush);
            DeleteObject(brush);
            if item.itemID == u32::MAX {
                return;
            }
            let index = item.itemID as usize;
            let length = SendMessageW(item.hwndItem, CB_GETLBTEXTLEN, index, 0);
            if length < 0 {
                return;
            }
            let mut label = vec![0u16; length as usize + 1];
            if SendMessageW(
                item.hwndItem,
                CB_GETLBTEXT,
                index,
                label.as_mut_ptr() as isize,
            ) < 0
            {
                return;
            }
            bounds.left += self.scale(6);
            bounds.right -= self.scale(4);
            SetBkMode(item.hDC, TRANSPARENT as i32);
            SelectObject(item.hDC, self.font);
            SetTextColor(
                item.hDC,
                if item.itemState & ODS_DISABLED != 0 {
                    palette.muted
                } else {
                    palette.text
                },
            );
            DrawTextW(
                item.hDC,
                label.as_ptr(),
                length as i32,
                &mut bounds,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            if item.itemState & ODS_FOCUS != 0 {
                DrawFocusRect(item.hDC, &item.rcItem);
            }
        }
    }
}
