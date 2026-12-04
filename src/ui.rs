//! Native Win32 controls and CPU GDI drawing. GetMessage sleeps between real events.
mod appearance;
mod canvas;
mod controls;
mod instance;
mod placement;
mod presentation;
mod raster;
mod screenshot;
mod splash;
mod views;

use appearance::{Icons, Palette};
use presentation::{Page, Splash, TrayOpen, UpdateView};
pub use screenshot::screenshot;

use crate::{
    app::{Backend, Command, Event, Snapshot},
    dokan,
    error::Result,
    i18n::text,
    preferences::{self, Language, Preferences, Theme, WindowPlacement},
    updates,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ffi::c_void,
    path::PathBuf,
    ptr,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        LibraryLoader::GetModuleHandleW,
    },
    UI::{
        Controls::*,
        HiDpi::*,
        Input::KeyboardAndMouse::{EnableWindow, SetFocus, VK_ESCAPE, VK_RETURN, VK_SPACE},
        Shell::*,
        WindowsAndMessaging::*,
    },
};
use zeroize::Zeroizing;

const WAKE: u32 = WM_APP + 1;
const RESTORE: u32 = WM_APP + 2;
const TRAY: u32 = WM_APP + 3;
const EXIT: u32 = WM_APP + 4;
const TRAY_ICON_ID: u32 = 1;
const TRAY_KEY_SELECT: u32 = NIN_SELECT | 1;
const SS_LEFT: u32 = 0;
const SPLASH_TIMER: usize = 2;
// The scene follows the wall clock; this only sets how often it paints.
const SPLASH_FRAME_MS: u32 = 15;
const WINDOW_PLACEMENT_TIMER: usize = 3;
const PRIMARY: u16 = 100;
const OPEN_DRIVE: u16 = 101;
const CREATE: u16 = 102;
const OPEN: u16 = 103;
const FORGET: u16 = 104;
const SETTINGS: u16 = 105;
const BACK: u16 = 106;
const LIST: u16 = 110;
const SUBMIT: u16 = 120;
const PATH: u16 = 121;
const BROWSE: u16 = 122;
const PASSWORD: u16 = 123;
const CONFIRM: u16 = 124;
const DRIVE: u16 = 125;
const ACK: u16 = 126;
const LANGUAGE: u16 = 200;
const THEME: u16 = 201;
const REDUCED: u16 = 202;
const IDLE: u16 = 203;
const STARTUP: u16 = 204;
const CHECK: u16 = 205;
const DOWNLOAD: u16 = 206;
const RECOVERY: u16 = 207;
const QUIT: u16 = 208;
const LOCK_ALL: u16 = 209;
const TRAY_OPEN: u16 = 212;
const TRAY_SETTINGS: u16 = 213;
const SPLASH_LAUNCH: u16 = 210;
const SPLASH_TRAY: u16 = 211;
const MESSAGE: u16 = 900;
const EMPTY_TITLE: u16 = 901;
const EMPTY_HINT: u16 = 902;

#[derive(Clone, Copy)]
struct Placement {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
struct Control {
    hwnd: HWND,
    placement: Placement,
}
struct UiCell {
    state: RefCell<Ui>,
    pending_wake: Cell<bool>,
    pending_restore: Cell<bool>,
    closing: Cell<bool>,
}
struct Ui {
    hwnd: HWND,
    icon: HICON,
    small_icon: HICON,
    font: HFONT,
    title_font: HFONT,
    small_font: HFONT,
    background: HBRUSH,
    surface: HBRUSH,
    controls: BTreeMap<u16, Control>,
    next_label: u16,
    snapshot: Snapshot,
    drive_available: bool,
    backend: Option<Backend>,
    page: Page,
    splash: Option<Splash>,
    /// The page printed for the splash to reveal, while its controls stay hidden.
    workspace: Option<canvas::Surface>,
    /// The back buffer and backdrop that the splash keeps between frames.
    stage: splash::Stage,
    /// The splash needs the page printed once the window state is no longer borrowed.
    print_requested: bool,
    /// The page replaced the splash and paints at once, with all of its controls together.
    repaint_requested: bool,
    selected: usize,
    path: String,
    message: &'static str,
    message_error: bool,
    busy: bool,
    dirty: bool,
    return_home: bool,
    update: UpdateView,
    tray_added: bool,
    tray_tip: String,
    taskbar_message: u32,
    system_motion: bool,
    paints: u64,
    capture_mode: bool,
    last_placement: Option<WindowPlacement>,
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn class_name() -> Vec<u16> {
    wide("EncryptedVault.Main.0.1")
}

fn windows_animations_enabled() -> bool {
    let mut enabled = 1i32;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes a BOOL into the supplied storage.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        )
    };
    enabled != 0
}

impl Ui {
    fn t(&self, key: &str) -> &'static str {
        text(self.snapshot.preferences.language, key)
    }
    fn palette(&self) -> Palette {
        Palette::for_theme(self.snapshot.preferences.theme)
    }
    fn scale(&self, n: i32) -> i32 {
        ((n as i64 * unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i64 + 48) / 96) as i32
    }
    fn dpi_scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }
    fn logical_size(&self) -> (i32, i32) {
        let mut r = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut r);
        }
        (self.unscale(r.right), self.unscale(r.bottom))
    }
    fn unscale(&self, n: i32) -> i32 {
        (n as i64 * 96 / unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i64) as i32
    }
    fn visible(&self) -> bool {
        self.capture_mode || unsafe { IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0 }
    }
    fn showing_splash(&self) -> bool {
        self.splash.is_some()
    }
    fn handle(&self, id: u16) -> HWND {
        self.controls.get(&id).map_or(ptr::null_mut(), |c| c.hwnd)
    }
    fn selected_vault(&self) -> Option<&crate::preferences::RecentVault> {
        self.snapshot.preferences.vaults.get(self.selected)
    }
    fn mounted_letter(&self) -> Option<char> {
        self.selected_vault()
            .and_then(|v| self.snapshot.mounted.get(&v.path))
            .copied()
    }

    fn add(
        &mut self,
        id: u16,
        class: &str,
        label: &str,
        style: u32,
        placement: Placement,
        font: HFONT,
    ) -> HWND {
        let class = wide(class);
        let label = wide(label);
        let bounds = self.child_rect(id, placement);
        let control = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                label.as_ptr(),
                WS_CHILD | style,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                self.hwnd,
                id as usize as _,
                GetModuleHandleW(ptr::null()),
                ptr::null(),
            )
        };
        unsafe {
            SendMessageW(control, WM_SETFONT, font as usize, 0);
        }
        self.controls.insert(
            id,
            Control {
                hwnd: control,
                placement,
            },
        );
        control
    }
    fn label(&mut self, label: &str, x: i32, y: i32, w: i32, h: i32, small: bool) {
        let id = self.next_label;
        self.next_label += 1;
        self.add(
            id,
            "STATIC",
            label,
            SS_LEFT,
            Placement { x, y, w, h },
            if small { self.small_font } else { self.font },
        );
    }
    fn title(&mut self, key: &str) {
        let id = self.next_label;
        self.next_label += 1;
        self.add(
            id,
            "STATIC",
            self.t(key),
            SS_LEFT,
            Placement {
                x: 28,
                y: 108,
                w: -56,
                h: 36,
            },
            self.title_font,
        );
    }
    fn button(&mut self, id: u16, key: &str, x: i32, y: i32, w: i32, h: i32) {
        let handle = self.add(
            id,
            "BUTTON",
            self.t(key),
            WS_TABSTOP | BS_OWNERDRAW as u32,
            Placement { x, y, w, h },
            self.font,
        );
        if (self.busy || matches!(self.update, UpdateView::Downloading(_) | UpdateView::Ready))
            && ![BACK, SETTINGS, RECOVERY].contains(&id)
        {
            unsafe {
                EnableWindow(handle, 0);
            }
        }
    }
    fn edit(&mut self, id: u16, value: &str, x: i32, y: i32, w: i32, secret: bool) {
        let handle = self.add(
            id,
            "EDIT",
            value,
            WS_TABSTOP | ES_AUTOHSCROLL as u32 | if secret { ES_PASSWORD as u32 } else { 0 },
            Placement { x, y, w, h: 36 },
            self.font,
        );
        unsafe {
            SendMessageW(
                handle,
                EM_SETLIMITTEXT,
                if secret { 1024 } else { 32760 },
                0,
            );
            if secret {
                SendMessageW(handle, EM_SETPASSWORDCHAR, 0x2022, 0);
            }
            if self.busy {
                EnableWindow(handle, 0);
            }
        }
    }
    fn checkbox(&mut self, id: u16, key: &str, checked: bool, y: i32, h: i32) {
        let handle = self.add(
            id,
            "BUTTON",
            self.t(key),
            WS_TABSTOP | BS_AUTOCHECKBOX as u32 | BS_MULTILINE as u32,
            Placement {
                x: 28,
                y,
                w: -56,
                h,
            },
            self.font,
        );
        controls::style(handle, controls::Face::Checkbox);
        unsafe {
            SendMessageW(handle, BM_SETCHECK, checked as usize, 0);
            if self.busy {
                EnableWindow(handle, 0);
            }
        }
    }
    fn combo(&mut self, id: u16, values: &[String], selected: usize, x: i32, y: i32, w: i32) {
        let handle = self.add(
            id,
            "COMBOBOX",
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | CBS_DROPDOWNLIST as u32
                | CBS_HASSTRINGS as u32
                | CBS_OWNERDRAWFIXED as u32,
            Placement { x, y, w, h: 240 },
            self.font,
        );
        controls::style(handle, controls::Face::Combo);
        unsafe {
            for value in values {
                let value = wide(value);
                SendMessageW(handle, CB_ADDSTRING, 0, value.as_ptr() as isize);
            }
            SendMessageW(handle, CB_SETCURSEL, selected, 0);
            for item in [usize::MAX, 0] {
                SendMessageW(handle, CB_SETITEMHEIGHT, item, self.scale(28) as isize);
            }
            if self.busy {
                EnableWindow(handle, 0);
            }
        }
    }
    fn drive_combo(&mut self, y: i32) {
        let letters = if self.page == Page::Settings {
            ('D'..='Z').collect()
        } else if self.capture_mode {
            vec!['V', 'W']
        } else {
            dokan::available_letters()
        };
        let selected = letters
            .iter()
            .position(|l| *l == self.snapshot.preferences.preferred_letter)
            .unwrap_or(0);
        let values: Vec<_> = letters.into_iter().map(|l| format!("{l}:\\")).collect();
        self.combo(DRIVE, &values, selected, 28, y, 168);
    }
    fn rebuild(&mut self) {
        if !self.visible() {
            self.dirty = true;
            return;
        }
        self.build_controls();
    }
    fn clear_controls(&mut self) {
        self.clear_secrets();
        for (_, control) in std::mem::take(&mut self.controls) {
            unsafe {
                DestroyWindow(control.hwnd);
            }
        }
    }
    /// Builds the page's controls. While the splash plays they stay hidden under it.
    fn build_controls(&mut self) {
        self.clear_secrets();
        let previous = std::mem::take(&mut self.controls);
        self.next_label = 1000;
        self.button(
            if self.page == Page::Home {
                SETTINGS
            } else {
                BACK
            },
            if self.page == Page::Home {
                "settings"
            } else {
                "back"
            },
            -180,
            28,
            152,
            36,
        );
        match self.page {
            Page::Home => self.home(),
            Page::Add(create) => self.add_page(create),
            Page::Unlock(index) => self.unlock_page(index),
            Page::Settings => self.settings_page(),
        }
        if self.page != Page::Settings {
            self.add(
                MESSAGE,
                "STATIC",
                &self.message_text(),
                SS_LEFT,
                Placement {
                    x: 28,
                    y: if self.page == Page::Home { 450 } else { -130 },
                    w: -56,
                    h: 48,
                },
                self.font,
            );
        }
        self.label(self.t("footer_tray"), 28, -30, -56, 20, true);
        self.layout(Some(&previous));
        for control in previous.into_values() {
            unsafe { DestroyWindow(control.hwnd) };
        }
        self.dirty = false;
        self.workspace = None;
        unsafe { InvalidateRect(self.hwnd, ptr::null(), 0) };
    }

    /// Whether the page shows this control; the drive actions depend on the selected vault.
    fn shows(&self, id: u16) -> bool {
        let mounted = self.mounted_letter().is_some();
        !((id == OPEN_DRIVE && !mounted) || (id == FORGET && mounted))
    }

    fn shown_controls(&self) -> Vec<(u16, HWND)> {
        self.controls
            .iter()
            .filter(|&(&id, _)| self.shows(id))
            .map(|(&id, control)| (id, control.hwnd))
            .collect()
    }

    fn control_rect(&self, r: Placement) -> RECT {
        let (cw, ch) = self.logical_size();
        let x = if r.x < 0 { cw + r.x } else { r.x };
        let y = if r.y < 0 { ch + r.y } else { r.y };
        let width = if r.w < 0 { cw + r.w } else { r.w };
        let height = if r.h < 0 { ch + r.h } else { r.h };
        let left = self.scale(x);
        let top = self.scale(y);
        RECT {
            left,
            top,
            right: left + self.scale(width.max(1)),
            bottom: top + self.scale(height.max(1)),
        }
    }

    fn child_rect(&self, id: u16, r: Placement) -> RECT {
        let (_, client_height) = self.logical_size();
        let placement = self.vault_list_placement(id, r, client_height);
        let mut bounds = self.control_rect(placement);
        if matches!(id, PATH | PASSWORD | CONFIRM) {
            let x = self.scale(10).min((bounds.right - bounds.left - 1) / 2);
            let y = self.scale(8).min((bounds.bottom - bounds.top - 1) / 2);
            unsafe { InflateRect(&mut bounds, -x, -y) };
        }
        bounds
    }

    fn layout(&self, previous: Option<&BTreeMap<u16, Control>>) {
        let mut positions =
            Vec::with_capacity(self.controls.len() + previous.map_or(0, BTreeMap::len));
        if let Some(previous) = previous {
            positions.extend(previous.values().map(|control| {
                (
                    control.hwnd,
                    RECT::default(),
                    SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW,
                )
            }));
        }
        for (&id, control) in &self.controls {
            let visibility = if previous.is_none() {
                0
            } else if self.showing_splash() || !self.shows(id) {
                SWP_HIDEWINDOW
            } else {
                SWP_SHOWWINDOW
            };
            positions.push((
                control.hwnd,
                self.child_rect(id, control.placement),
                SWP_NOZORDER | SWP_NOACTIVATE | visibility,
            ));
        }
        // SAFETY: all handles are live children of this window. Apply their changes together.
        unsafe {
            let mut batch = BeginDeferWindowPos(positions.len() as i32);
            for &(hwnd, r, flags) in &positions {
                if batch.is_null() {
                    break;
                }
                batch = DeferWindowPos(
                    batch,
                    hwnd,
                    ptr::null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    flags,
                );
            }
            if !batch.is_null() && EndDeferWindowPos(batch) != 0 {
                return;
            }
            for (hwnd, r, flags) in positions {
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    flags,
                );
            }
        }
    }

    fn set_message(&mut self, key: &'static str, error: bool) {
        self.message = key;
        self.message_error = error;
        self.refresh_message();
    }
    fn message_text(&self) -> String {
        if !self.message_error
            && (self.page == Page::Settings
                || (self.page == Page::Home && matches!(self.update, UpdateView::Available(_))))
        {
            self.update.status(
                self.snapshot.preferences.language,
                !self.snapshot.mounted.is_empty(),
            )
        } else {
            self.t(self.message).into()
        }
    }
    fn refresh_message(&mut self) {
        if !self.visible() {
            self.dirty = true;
            return;
        }
        let control = self.handle(MESSAGE);
        if control.is_null() {
            return;
        }
        self.workspace = None;
        unsafe {
            SetWindowTextW(control, wide(&self.message_text()).as_ptr());
            InvalidateRect(control, ptr::null(), 1);
        }
    }
    fn input(&self, id: u16) -> String {
        let handle = self.handle(id);
        if handle.is_null() {
            return String::new();
        }
        let length = unsafe { GetWindowTextLengthW(handle) }.max(0) as usize;
        let mut value = vec![0u16; length + 1];
        unsafe {
            GetWindowTextW(handle, value.as_mut_ptr(), value.len() as i32);
        }
        String::from_utf16_lossy(&value[..length])
    }
    fn secret(&self, id: u16) -> Zeroizing<String> {
        let handle = self.handle(id);
        let mut value = Zeroizing::new(vec![0u16; 1025]);
        let length = unsafe { GetWindowTextW(handle, value.as_mut_ptr(), value.len() as i32) }
            .max(0) as usize;
        Zeroizing::new(String::from_utf16_lossy(&value[..length]))
    }
    fn clear_secrets(&self) {
        unsafe {
            for id in [PASSWORD, CONFIRM] {
                let handle = self.handle(id);
                if !handle.is_null() {
                    SetWindowTextW(handle, wide("").as_ptr());
                    SendMessageW(handle, EM_EMPTYUNDOBUFFER, 0, 0);
                }
            }
        }
    }
    fn check(&self, id: u16) -> bool {
        unsafe { SendMessageW(self.handle(id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
    }
    fn choice(&self, id: u16) -> usize {
        unsafe { SendMessageW(self.handle(id), CB_GETCURSEL, 0, 0).max(0) as usize }
    }
    fn drive(&self) -> Option<char> {
        let mut buffer = [0u16; 16];
        unsafe {
            SendMessageW(
                self.handle(DRIVE),
                WM_GETTEXT,
                buffer.len(),
                buffer.as_mut_ptr() as isize,
            );
        }
        char::from_u32(buffer[0] as u32).filter(|c| ('D'..='Z').contains(c))
    }
    fn dispatch(&mut self, command: Command, return_home: bool) {
        let Some(backend) = &self.backend else {
            return;
        };
        if backend.commands.try_send(command).is_err() {
            self.set_message("queue_full", true);
            return;
        }
        self.busy = true;
        self.return_home = return_home;
        self.set_message("busy", false);
        unsafe {
            for (id, c) in &self.controls {
                if *id < 900 && ![BACK, SETTINGS, RECOVERY].contains(id) {
                    EnableWindow(c.hwnd, 0);
                }
            }
        }
    }
    fn submit(&mut self) {
        if self.busy {
            return;
        }
        match self.page {
            Page::Add(create) => {
                let path = self.input(PATH);
                self.path = path.clone();
                let path = PathBuf::from(path.trim());
                if !path.is_absolute() {
                    self.set_message("error_path", true);
                    return;
                }
                let alias = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if alias.is_empty() || alias.chars().count() > 80 {
                    self.set_message("error_alias", true);
                    return;
                }
                if create {
                    let password = self.secret(PASSWORD);
                    let confirm = self.secret(CONFIRM);
                    if password.chars().count() < 12 {
                        self.set_message("error_password_short", true);
                        return;
                    }
                    if *password != *confirm {
                        self.set_message("error_password_mismatch", true);
                        return;
                    }
                    if !self.check(ACK) {
                        self.set_message("error_ack", true);
                        return;
                    }
                    let Some(letter) = self.drive() else {
                        self.set_message("error_drive", true);
                        return;
                    };
                    self.clear_secrets();
                    self.dispatch(
                        Command::Create {
                            path,
                            alias,
                            password,
                            letter,
                        },
                        true,
                    );
                } else {
                    self.dispatch(Command::Remember { path, alias }, true);
                }
            }
            Page::Unlock(index) => {
                let Some(vault) = self.snapshot.preferences.vaults.get(index) else {
                    return;
                };
                let path = vault.path.clone();
                let password = self.secret(PASSWORD);
                let Some(letter) = self.drive() else {
                    self.set_message("error_drive", true);
                    return;
                };
                self.clear_secrets();
                self.dispatch(
                    Command::Unlock {
                        path,
                        password,
                        letter,
                    },
                    true,
                );
            }
            _ => (),
        }
    }
    fn save_settings(&mut self) {
        if self.busy {
            return;
        }
        let mut p = self.snapshot.preferences.clone();
        p.language = Language::ALL[self.choice(LANGUAGE).min(5)];
        p.theme = if self.choice(THEME) == 1 {
            Theme::Dark
        } else {
            Theme::Light
        };
        p.reduced_motion = self.check(REDUCED);
        p.show_splash_on_launch = self.check(SPLASH_LAUNCH);
        p.show_splash_from_tray = self.check(SPLASH_TRAY);
        p.startup_updates = self.check(STARTUP);
        p.idle_minutes = [0, 5, 15, 30, 60][self.choice(IDLE).min(4)];
        if let Some(letter) = self.drive() {
            p.preferred_letter = letter;
        }
        self.dispatch(Command::Save(p), false);
    }
    fn navigate(&mut self, page: Page) {
        self.clear_secrets();
        if page == Page::Settings {
            self.drive_available = dokan::runtime_present();
        }
        self.path = String::new();
        self.page = page;
        self.message = "security_note";
        self.message_error = false;
        self.rebuild();
        unsafe {
            if matches!(page, Page::Unlock(_)) {
                SetFocus(self.handle(PASSWORD));
            } else if matches!(page, Page::Add(_)) {
                SetFocus(self.handle(PATH));
            }
        }
    }
    fn command(&mut self, id: u16, notification: u16) {
        if matches!(self.update, UpdateView::Downloading(_) | UpdateView::Ready)
            && ![BACK, SETTINGS, RECOVERY, QUIT].contains(&id)
        {
            return;
        }
        if [LANGUAGE, THEME, IDLE, DRIVE].contains(&id)
            && notification == CBN_SELCHANGE as u16
            && self.page == Page::Settings
        {
            self.save_settings();
            return;
        }
        if [REDUCED, SPLASH_LAUNCH, SPLASH_TRAY, STARTUP].contains(&id)
            && notification == BN_CLICKED as u16
            && self.page == Page::Settings
        {
            self.save_settings();
            return;
        }
        match id {
            1 => self.submit(),
            2 => {
                if self.page == Page::Home {
                    unsafe {
                        PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                    }
                } else {
                    self.navigate(Page::Home);
                }
            }
            SETTINGS => self.navigate(Page::Settings),
            BACK => self.navigate(Page::Home),
            CREATE => self.navigate(Page::Add(true)),
            OPEN => self.navigate(Page::Add(false)),
            PRIMARY => {
                if self.busy {
                    return;
                }
                if let Some(vault) = self.selected_vault() {
                    if self.mounted_letter().is_some() {
                        self.dispatch(Command::Lock(vault.path.clone()), false);
                    } else {
                        self.navigate(Page::Unlock(self.selected));
                    }
                }
            }
            OPEN_DRIVE => {
                if let Some(letter) = self.mounted_letter() {
                    let result = unsafe {
                        ShellExecuteW(
                            self.hwnd,
                            wide("open").as_ptr(),
                            wide(&format!("{letter}:\\")).as_ptr(),
                            ptr::null(),
                            ptr::null(),
                            SW_SHOWNORMAL,
                        )
                    };
                    if result as isize <= 32 {
                        self.set_message("error_mount", true);
                    }
                }
            }
            FORGET => {
                if !self.busy
                    && let Some(vault) = self.selected_vault()
                {
                    self.dispatch(Command::Forget(vault.path.clone()), false);
                }
            }
            SUBMIT => self.submit(),
            BROWSE => self.browse(),
            LIST if notification == LBN_SELCHANGE as u16 => {
                self.selected =
                    unsafe { SendMessageW(self.handle(LIST), LB_GETCURSEL, 0, 0) }.max(0) as usize;
                self.sync_home_actions();
            }
            CHECK => {
                if !matches!(
                    self.update,
                    UpdateView::Checking | UpdateView::Downloading(_) | UpdateView::Ready
                ) {
                    self.update = UpdateView::Checking;
                    self.message_error = false;
                    if let Some(backend) = &self.backend {
                        backend.check_updates(false);
                    }
                    self.rebuild();
                }
            }
            DOWNLOAD => {
                if self.busy || !self.snapshot.mounted.is_empty() {
                    self.set_message("install_lock_first", true);
                    return;
                }
                if let UpdateView::Available(available) = &self.update {
                    match std::env::current_exe() {
                        Ok(target) => {
                            if let Some(backend) = &self.backend {
                                backend.download(available.clone(), target);
                            }
                            self.update = UpdateView::Downloading(0);
                            self.message_error = false;
                            self.rebuild();
                        }
                        Err(_) => self.set_message("error_update", true),
                    }
                }
            }
            RECOVERY => unsafe {
                MessageBoxW(
                    self.hwnd,
                    wide(self.t("recovery_text")).as_ptr(),
                    wide(self.t("recovery_title")).as_ptr(),
                    MB_OK | MB_ICONINFORMATION,
                );
            },
            QUIT => {
                if !self.busy {
                    self.save_window();
                    self.dispatch(Command::Quit, false);
                }
            }
            LOCK_ALL if !self.busy => self.dispatch(Command::LockAll, false),
            _ => (),
        }
    }
    fn browse(&mut self) {
        let mut display = [0u16; 260];
        let title = wide(self.t("folder_picker"));
        let info = BROWSEINFOW {
            hwndOwner: self.hwnd,
            pidlRoot: ptr::null_mut(),
            pszDisplayName: display.as_mut_ptr(),
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            lpfn: None,
            lParam: 0,
            iImage: 0,
        };
        let item = unsafe { SHBrowseForFolderW(&info) };
        if item.is_null() {
            return;
        }
        let mut path = [0u16; 260];
        let ok = unsafe { SHGetPathFromIDListW(item, path.as_mut_ptr()) };
        unsafe {
            CoTaskMemFree(item as _);
        }
        if ok != 0 {
            let length = path.iter().position(|c| *c == 0).unwrap_or(path.len());
            let mut path = PathBuf::from(String::from_utf16_lossy(&path[..length]));
            if self.page == Page::Add(true) {
                path = path.join("Encrypted Vault");
            }
            self.path = path.to_string_lossy().into_owned();
            unsafe {
                SetWindowTextW(self.handle(PATH), wide(&self.path).as_ptr());
            }
        }
    }
    /// Returns true once the window can exit and a relaunch should wait for a new owner.
    fn drain(&mut self) -> bool {
        let mut events = Vec::new();
        if let Some(backend) = &self.backend {
            while let Ok(event) = backend.events.try_recv() {
                events.push(event);
            }
        }
        let mut rebuild = false;
        for event in events {
            match event {
                Event::Started { drive_available } => {
                    self.drive_available = drive_available;
                    if !self.message_error && !drive_available {
                        self.message = "runtime_missing";
                    }
                    self.update_tray();
                    if matches!(self.update, UpdateView::Idle)
                        && updates::startup_check_enabled(&self.snapshot.preferences)
                        && let Some(backend) = &self.backend
                    {
                        self.update = UpdateView::Checking;
                        backend.check_updates(true);
                    }
                }
                Event::Finished {
                    snapshot,
                    message,
                    error,
                } => {
                    let newly_added =
                        snapshot.preferences.vaults.len() > self.snapshot.preferences.vaults.len();
                    let theme_changed =
                        snapshot.preferences.theme != self.snapshot.preferences.theme;
                    self.snapshot = snapshot;
                    self.busy = false;
                    self.message = message;
                    self.message_error = error;
                    if self.return_home && (!error || newly_added) {
                        self.page = Page::Home;
                        self.selected = self.snapshot.preferences.vaults.len().saturating_sub(1);
                    }
                    self.return_home = false;
                    if theme_changed && self.visible() {
                        self.setup_resources();
                    }
                    self.update_tray();
                    rebuild = true;
                }
                Event::UpdateChecked(result, silent) => {
                    self.update = match result {
                        Ok(Some(a)) => UpdateView::Available(a),
                        Ok(None) => UpdateView::Current,
                        Err(_) => UpdateView::Failed,
                    };
                    if !silent {
                        self.message_error = false;
                    }
                }
                Event::DownloadProgress(p) => self.update = UpdateView::Downloading(p),
                Event::Downloaded(result) => match result {
                    Ok(staged) => {
                        if !self.snapshot.mounted.is_empty() || self.busy {
                            self.message = "install_lock_first";
                            self.message_error = true;
                            self.update = UpdateView::Failed;
                        } else if updates::spawn_installer(&staged).is_ok() {
                            self.update = UpdateView::Ready;
                            return true;
                        } else {
                            self.message = "error_update";
                            self.message_error = true;
                            self.update = UpdateView::Failed;
                        }
                    }
                    Err(_) => {
                        self.update = UpdateView::Failed;
                        self.message = "error_update";
                        self.message_error = true;
                    }
                },
                Event::QuitAllowed => return true,
            }
        }
        if rebuild {
            self.rebuild();
        } else {
            self.refresh_message();
            if self.page == Page::Settings && self.visible() {
                self.refresh_update_buttons();
            }
        }
        false
    }
    fn refresh_update_buttons(&self) {
        unsafe {
            EnableWindow(
                self.handle(CHECK),
                (!matches!(
                    self.update,
                    UpdateView::Checking | UpdateView::Downloading(_) | UpdateView::Ready
                ) && !self.busy) as i32,
            );
            EnableWindow(
                self.handle(DOWNLOAD),
                (matches!(self.update, UpdateView::Available(_))
                    && self.snapshot.mounted.is_empty()
                    && !self.busy) as i32,
            );
        }
    }
    fn update_tray(&mut self) {
        if self.capture_mode {
            return;
        }
        let tip = format!(
            "Encrypted Vault · {} {}",
            self.snapshot.mounted.len(),
            self.t("unlocked")
        );
        if self.tray_added && tip == self.tray_tip {
            return;
        }
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.hwnd;
        data.uID = TRAY_ICON_ID;
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = TRAY;
        data.hIcon = self.small_icon;
        for (dst, src) in data.szTip.iter_mut().take(127).zip(tip.encode_utf16()) {
            *dst = src;
        }
        let ok =
            unsafe { Shell_NotifyIconW(if self.tray_added { NIM_MODIFY } else { NIM_ADD }, &data) };
        if ok != 0 {
            if !self.tray_added {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                // The original callback format remains valid if the Shell declines this version.
                unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) };
            }
            self.tray_added = true;
            self.tray_tip = tip;
        }
    }
    fn show_window(&self) {
        let reopening = !self.visible();
        unsafe {
            ShowWindow(
                self.hwnd,
                if IsIconic(self.hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            SetForegroundWindow(self.hwnd);
        }
        if reopening {
            placement::constrain(self.hwnd);
        }
    }
    fn restore(&mut self, open: TrayOpen) {
        self.show_window();
        if self.dirty {
            self.setup_resources();
        }
        self.open_view(open);
    }
    fn open_view(&mut self, open: TrayOpen) {
        match open {
            TrayOpen::Current => {
                if self.dirty {
                    self.build_controls();
                }
            }
            TrayOpen::Home => self.navigate(Page::Home),
            TrayOpen::Settings => self.navigate(Page::Settings),
        }
    }
    fn open_from_tray(&mut self, open: TrayOpen) {
        if self.showing_splash() {
            // Some Shell versions deliver both a button event and a select notification.
            if !matches!(open, TrayOpen::Current) {
                self.open_view(open);
            }
            self.show_window();
        } else if !self.visible()
            && self.snapshot.preferences.show_splash_from_tray
            && self.motion_enabled()
        {
            self.setup_resources();
            self.clear_controls();
            self.dirty = true;
            self.splash = Some(Splash::LIVE);
            self.show_window();
            // The page is laid out at once, hidden until the iris of the splash reveals it.
            self.open_view(open);
            unsafe { InvalidateRect(self.hwnd, ptr::null(), 0) };
        } else if self.visible() && matches!(open, TrayOpen::Current) {
            self.show_window();
        } else {
            self.restore(open);
        }
    }
    fn can_save_window(&self) -> bool {
        !self.capture_mode && self.visible() && !self.showing_splash()
    }
    fn save_window(&mut self) {
        unsafe { KillTimer(self.hwnd, WINDOW_PLACEMENT_TIMER) };
        if self.can_save_window()
            && let Some(bounds) = placement::remember(self.hwnd)
            && self.last_placement != Some(bounds)
            && let Some(backend) = &self.backend
            && backend
                .commands
                .try_send(Command::SaveWindow(bounds))
                .is_ok()
        {
            self.last_placement = Some(bounds);
        }
    }
    fn motion_enabled(&self) -> bool {
        self.system_motion && !self.snapshot.preferences.reduced_motion
    }
    fn splash_painted(&mut self) {
        if let Some(Splash::Live { first_frame, .. }) = &mut self.splash
            && first_frame.is_none()
        {
            // Submit the first real GDI frame before starting the visible clock.
            unsafe { GdiFlush() };
            *first_frame = Some(Instant::now());
            // One finite timer drives the scene. The steady workspace has no animation timer.
            if unsafe { SetTimer(self.hwnd, SPLASH_TIMER, SPLASH_FRAME_MS, None) } == 0 {
                self.finish_splash();
            }
        }
    }
    fn end_splash(&mut self) -> bool {
        if self.splash.take().is_none() {
            return false;
        }
        unsafe { KillTimer(self.hwnd, SPLASH_TIMER) };
        self.workspace = None;
        self.stage = splash::Stage::default();
        self.print_requested = false;
        true
    }
    /// Interrupts the splash; the page is built again when the window next shows.
    fn stop_splash(&mut self) {
        if self.end_splash() {
            self.dirty = true;
        }
    }
    /// Ends the splash and shows the page it revealed.
    fn finish_splash(&mut self) {
        if !self.end_splash() {
            return;
        }
        if self.dirty {
            self.build_controls();
        } else {
            self.layout(Some(&BTreeMap::new()));
            unsafe { InvalidateRect(self.hwnd, ptr::null(), 0) };
        }
        self.repaint_requested = true;
    }
    /// A click or a key runs the ending of the splash at once.
    fn dismiss_splash(&mut self) {
        let Some(splash) = &mut self.splash else {
            return;
        };
        if !splash.started() {
            self.finish_splash();
            return;
        }
        splash.dismiss(Instant::now());
        if self.workspace.is_none() {
            self.print_requested = true;
        }
    }
    fn tray_menu(&mut self) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            for (id, key) in [
                (TRAY_OPEN, "tray_open"),
                (LOCK_ALL, "lock_all"),
                (TRAY_SETTINGS, "settings"),
                (QUIT, "quit"),
            ] {
                AppendMenuW(menu, MF_STRING, id as usize, wide(self.t(key)).as_ptr());
            }
            let identifier = NOTIFYICONIDENTIFIER {
                cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_ICON_ID,
                ..std::mem::zeroed()
            };
            let mut icon = RECT::default();
            let mut point = POINT::default();
            if Shell_NotifyIconGetRect(&identifier, &mut icon) >= 0 {
                point = POINT {
                    x: icon.left,
                    y: icon.top,
                };
            } else {
                GetCursorPos(&mut point);
            }
            SetForegroundWindow(self.hwnd);
            let id = TrackPopupMenuEx(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                self.hwnd,
                ptr::null(),
            ) as u16;
            DestroyMenu(menu);
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            if id != 0 {
                PostMessageW(self.hwnd, WM_COMMAND, usize::from(id), 0);
            }
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Every callback is panic-contained; owned store state lives on another thread.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        dispatch_window(hwnd, message, wparam, lparam)
    }))
    .unwrap_or(0);
    let pointer = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const UiCell;
    if let Some(cell) = unsafe { pointer.as_ref() } {
        // Modal native menus/dialogs can pump messages reentrantly. Defer one wake until the
        // outermost callback releases state; never spin by repeatedly reposting inside a dialog.
        if cell.state.try_borrow().is_ok() {
            if cell.pending_wake.replace(false) {
                unsafe {
                    PostMessageW(hwnd, WAKE, 0, 0);
                }
            }
            if cell.pending_restore.replace(false) {
                unsafe {
                    PostMessageW(hwnd, RESTORE, 0, 0);
                }
            }
            // Owner-drawn controls print through this window procedure, so the page is printed
            // only while no callback holds the window state.
            let print = cell
                .state
                .try_borrow_mut()
                .is_ok_and(|mut ui| std::mem::take(&mut ui.print_requested));
            let repaint = cell
                .state
                .try_borrow_mut()
                .is_ok_and(|mut ui| std::mem::take(&mut ui.repaint_requested));
            if repaint {
                // The window and its controls paint in one pass, so no frame shows a control
                // before it has drawn itself over the last frame of the splash.
                unsafe {
                    RedrawWindow(
                        hwnd,
                        ptr::null(),
                        ptr::null_mut(),
                        RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_UPDATENOW,
                    )
                };
            }
            if print {
                let workspace = screenshot::print_workspace(cell, hwnd);
                if let Ok(mut ui) = cell.state.try_borrow_mut()
                    && ui.showing_splash()
                {
                    ui.workspace = workspace;
                    unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                }
            }
        }
    }
    result
}
unsafe fn dispatch_window(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if message == EXIT {
        unsafe {
            DestroyWindow(hwnd);
        }
        return 0;
    }
    if message == WM_NCCREATE {
        let create = unsafe { &*(lparam as *const CREATESTRUCTW) };
        let state = create.lpCreateParams as *const UiCell;
        unsafe {
            (&*state).state.borrow_mut().hwnd = hwnd;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
        }
    }
    let pointer = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const UiCell;
    if pointer.is_null() {
        if message == RESTORE {
            return instance::RETRY_ACTIVATION;
        }
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    let cell = unsafe { &*pointer };
    if message == RESTORE && cell.closing.get() {
        return instance::RETRY_ACTIVATION;
    }
    // The native caption and system commands can enter a nested move, resize or menu loop.
    // DefWindowProc also emits WM_SIZE and WM_MOVE synchronously from WM_WINDOWPOSCHANGED.
    match message {
        WM_SYSCOMMAND => {
            if matches!(wparam as u32 & 0xfff0, SC_MINIMIZE | SC_MAXIMIZE)
                && let Ok(mut ui) = cell.state.try_borrow_mut()
            {
                ui.save_window();
            }
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        WM_WINDOWPOSCHANGED => {
            let result = unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            let flags = unsafe { (*(lparam as *const WINDOWPOS)).flags };
            if flags & (SWP_NOMOVE | SWP_NOSIZE) != (SWP_NOMOVE | SWP_NOSIZE)
                && cell.state.try_borrow().is_ok_and(|ui| ui.can_save_window())
            {
                // Commit once the geometry settles, including moves made by Windows Snap.
                unsafe { SetTimer(hwnd, WINDOW_PLACEMENT_TIMER, 275, None) };
            }
            return result;
        }
        _ => (),
    }
    let Ok(mut guard) = cell.state.try_borrow_mut() else {
        if message == WAKE {
            cell.pending_wake.set(true);
        }
        if message == RESTORE {
            cell.pending_restore.set(true);
            return 0;
        }
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    let ui = &mut *guard;
    if message == ui.taskbar_message && ui.taskbar_message != 0 {
        ui.tray_added = false;
        ui.update_tray();
        return 0;
    }
    match message {
        WM_CREATE => {
            if !ui.dirty {
                ui.setup_resources();
                ui.build_controls();
            }
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as u16;
            let notification = ((wparam >> 16) & 0xffff) as u16;
            if matches!(id, PATH | PASSWORD | CONFIRM)
                && [EN_SETFOCUS as u16, EN_KILLFOCUS as u16].contains(&notification)
                && let Some(field) = ui.controls.get(&id)
            {
                let rect = ui.control_rect(field.placement);
                unsafe { InvalidateRect(hwnd, &rect, 0) };
            }
            match (id, lparam) {
                (TRAY_OPEN, 0) => ui.open_from_tray(TrayOpen::Home),
                (TRAY_SETTINGS, 0) => ui.open_from_tray(TrayOpen::Settings),
                _ => ui.command(id, notification),
            }
            0
        }
        WAKE => {
            if ui.drain() {
                cell.closing.set(true);
                unsafe { PostMessageW(hwnd, EXIT, 0, 0) };
            }
            0
        }
        RESTORE => {
            ui.restore(TrayOpen::Current);
            0
        }
        TRAY => {
            let packed = lparam as u32;
            let event = packed & 0xffff;
            let icon = packed >> 16;
            // Version 4 places the icon ID in lParam; legacy notifications use wParam.
            match (event, icon) {
                (WM_LBUTTONUP | NIN_SELECT | TRAY_KEY_SELECT, TRAY_ICON_ID) => {
                    ui.open_from_tray(TrayOpen::Current);
                }
                (WM_LBUTTONUP, 0) if wparam == TRAY_ICON_ID as usize => {
                    ui.open_from_tray(TrayOpen::Current);
                }
                (WM_CONTEXTMENU, TRAY_ICON_ID) => ui.tray_menu(),
                (WM_RBUTTONUP | WM_CONTEXTMENU, 0) if wparam == TRAY_ICON_ID as usize => {
                    ui.tray_menu();
                }
                _ => (),
            }
            0
        }
        WM_LBUTTONDOWN if ui.showing_splash() => {
            ui.dismiss_splash();
            0
        }
        WM_KEYDOWN
            if ui.showing_splash()
                && [VK_ESCAPE, VK_RETURN, VK_SPACE].contains(&(wparam as u16)) =>
        {
            ui.dismiss_splash();
            0
        }
        WM_CLOSE => {
            ui.save_window();
            ui.stop_splash();
            if ui.tray_added {
                unsafe { ShowWindow(hwnd, SW_HIDE) };
                ui.clear_secrets();
                ui.dirty = true;
            } else {
                ui.dispatch(Command::Quit, false);
            }
            0
        }
        WM_SIZE => {
            if wparam == SIZE_MINIMIZED as usize {
                ui.stop_splash();
            } else if ui.visible() {
                if ui.dirty {
                    ui.setup_resources();
                    ui.build_controls();
                } else {
                    ui.layout(None);
                }
            }
            0
        }
        WM_SETTINGCHANGE => {
            ui.system_motion = windows_animations_enabled();
            if !ui.motion_enabled() {
                ui.finish_splash();
            }
            0
        }
        WM_SHOWWINDOW => {
            if wparam == 0 {
                ui.stop_splash();
            }
            0
        }
        WM_DPICHANGED => {
            let rect = unsafe { &*(lparam as *const RECT) };
            unsafe {
                SetWindowPos(
                    hwnd,
                    ptr::null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            if ui.visible() {
                ui.setup_resources();
                ui.build_controls();
            } else {
                ui.dirty = true;
            }
            0
        }
        WM_GETMINMAXINFO => {
            let info = unsafe { &mut *(lparam as *mut MINMAXINFO) };
            let (x, y) = placement::minimum(hwnd);
            info.ptMinTrackSize = POINT { x, y };
            0
        }
        WM_NCHITTEST if !ui.showing_splash() => {
            let hit = unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            if hit != HTCLIENT as isize {
                return hit;
            }
            let mut cursor = POINT {
                x: i32::from(lparam as i16),
                y: i32::from((lparam >> 16) as i16),
            };
            let mut client = RECT::default();
            unsafe {
                ScreenToClient(hwnd, &mut cursor);
                GetClientRect(hwnd, &mut client);
            }
            // Settings and Back are live controls at the right of the header.
            if (0..client.right - ui.scale(190)).contains(&cursor.x)
                && (0..ui.scale(92)).contains(&cursor.y)
            {
                return HTCAPTION as isize;
            }
            hit
        }
        WM_EXITSIZEMOVE | WM_TIMER
            if message == WM_EXITSIZEMOVE || wparam == WINDOW_PLACEMENT_TIMER =>
        {
            ui.save_window();
            0
        }
        WM_TIMER if wparam == SPLASH_TIMER => {
            if !ui.visible() {
                ui.stop_splash();
            } else if let Some(splash) = ui.splash {
                if splash.finished(Instant::now()) {
                    ui.finish_splash();
                } else {
                    unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                }
            }
            0
        }
        WM_PAINT => {
            if ui.visible() {
                match ui.paint() {
                    Some(true) => ui.splash_painted(),
                    // Without a drawing surface the splash shows the page at once.
                    Some(false) => ui.finish_splash(),
                    None => (),
                }
            } else {
                unsafe {
                    ValidateRect(hwnd, ptr::null());
                }
            }
            0
        }
        WM_PRINTCLIENT => {
            if ui.visible() {
                ui.draw_background(wparam as HDC);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_DRAWITEM => {
            if ui.visible() {
                ui.draw_item(unsafe { &*(lparam as *const DRAWITEMSTRUCT) });
            }
            1
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let dc = wparam as HDC;
            let p = ui.palette();
            let id = unsafe { GetDlgCtrlID(lparam as HWND) } as u16;
            let error = id == MESSAGE && ui.message_error;
            let on_card = [EMPTY_TITLE, EMPTY_HINT].contains(&id);
            unsafe {
                SetTextColor(dc, if error { p.error } else { p.text });
                SetBkColor(dc, if on_card { p.surface } else { p.background });
                SetBkMode(dc, TRANSPARENT as i32);
            }
            (if on_card { ui.surface } else { ui.background }) as isize
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = wparam as HDC;
            let p = ui.palette();
            let vault_list = message == WM_CTLCOLORLISTBOX
                && unsafe { GetDlgCtrlID(lparam as HWND) } == i32::from(LIST);
            unsafe {
                SetTextColor(dc, p.text);
                SetBkColor(dc, if vault_list { p.background } else { p.surface });
            }
            (if vault_list {
                ui.background
            } else {
                ui.surface
            }) as isize
        }
        WM_DESTROY => {
            ui.stop_splash();
            ui.clear_secrets();
            unsafe {
                KillTimer(hwnd, WINDOW_PLACEMENT_TIMER);
                if ui.tray_added {
                    let mut data: NOTIFYICONDATAW = std::mem::zeroed();
                    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                    data.hWnd = hwnd;
                    data.uID = TRAY_ICON_ID;
                    Shell_NotifyIconW(NIM_DELETE, &data);
                }
                PostQuitMessage(0);
            }
            0
        }
        WM_NCDESTROY => unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, message, wparam, lparam)
        },
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

pub fn run() -> Result<()> {
    run_with_visibility(false)
}

pub fn run_in_tray() -> Result<()> {
    run_with_visibility(true)
}

fn run_with_visibility(start_in_tray: bool) -> Result<()> {
    let Some(_instance) = instance::acquire(!start_in_tray)? else {
        return Ok(());
    };
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32);
    }
    let settings = preferences::config_path()?;
    let window_placement = WindowPlacement::load(&settings);
    let restored =
        window_placement.and_then(|saved| placement::workspace(saved).map(|work| (saved, work)));
    let (preferences, initial_message, initial_error) = match Preferences::load(&settings) {
        Ok(p) => (p, "security_note", false),
        Err(_) => (
            Preferences {
                startup_updates: false,
                ..Preferences::default()
            },
            "error_preferences",
            true,
        ),
    };
    let instance = unsafe { GetModuleHandleW(ptr::null()) };
    let icons = Icons::load(instance)?;
    let icon = icons.large;
    let small_icon = icons.small;
    let class = class_name();
    let window_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hIcon: icon,
        hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
        lpszClassName: class.as_ptr(),
        ..unsafe { std::mem::zeroed() }
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // The splash draws with GDI+; it stays running until the window has gone.
    let _gdiplus = canvas::GdiPlus::start();
    let system_motion = windows_animations_enabled();
    let splash = (!start_in_tray
        && preferences.show_splash_on_launch
        && system_motion
        && !preferences.reduced_motion)
        .then_some(Splash::LIVE);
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
                preferences,
                mounted: BTreeMap::new(),
            },
            drive_available: false,
            backend: None,
            page: Page::Home,
            splash,
            workspace: None,
            stage: splash::Stage::default(),
            print_requested: false,
            repaint_requested: false,
            selected: 0,
            path: String::new(),
            message: initial_message,
            message_error: initial_error,
            busy: false,
            dirty: start_in_tray,
            return_home: false,
            update: UpdateView::Idle,
            tray_added: false,
            tray_tip: String::new(),
            taskbar_message: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
            system_motion,
            paints: 0,
            capture_mode: false,
            last_placement: window_placement,
        }),
        pending_wake: Cell::new(false),
        pending_restore: Cell::new(false),
        closing: Cell::new(false),
    });
    let dpi = unsafe { GetDpiForSystem() }.max(96);
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: (680 * dpi / 96) as i32,
        bottom: (720 * dpi / 96) as i32,
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut rect, WS_OVERLAPPEDWINDOW, 0, 0, dpi);
    }
    let (x, y, width, height) = restored.map_or(
        (
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
        ),
        |(_, work)| {
            (
                work.left,
                work.top,
                (rect.right - rect.left).min(work.right - work.left),
                (rect.bottom - rect.top).min(work.bottom - work.top),
            )
        },
    );
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            class.as_ptr(),
            wide("Encrypted Vault").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            &*ui as *const UiCell as *const c_void,
        )
    };
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    placement::restore(hwnd, restored);
    let wake_hwnd = hwnd as usize;
    {
        let mut state = ui.state.borrow_mut();
        state.last_placement = window_placement.or_else(|| placement::remember(hwnd));
        state.backend = Some(Backend::start(
            state.snapshot.preferences.clone(),
            settings,
            move || unsafe {
                PostMessageW(wake_hwnd as HWND, WAKE, 0, 0);
            },
        ));
    }
    unsafe {
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small_icon as isize);
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, icon as isize);
        if !start_in_tray {
            ShowWindow(hwnd, SW_SHOW);
            UpdateWindow(hwnd);
        }
    }
    let mut message = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) };
        if result <= 0 {
            break;
        }
        let showing_splash = ui.state.borrow().showing_splash();
        if showing_splash || unsafe { IsDialogMessageW(hwnd, &message) } == 0 {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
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
    Ok(())
}
