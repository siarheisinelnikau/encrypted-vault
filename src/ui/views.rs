//! Screen composition using the native control wrapper.

use super::{
    ACK, BROWSE, CHECK, CONFIRM, CREATE, DOWNLOAD, EMPTY_HINT, EMPTY_TITLE, FORGET, IDLE, LANGUAGE,
    LIST, MESSAGE, OPEN, OPEN_DRIVE, PASSWORD, PATH, PRIMARY, Placement, QUIT, RECOVERY, REDUCED,
    SPLASH_LAUNCH, SPLASH_TRAY, SS_LEFT, STARTUP, SUBMIT, THEME, Ui, UpdateView, wide,
};
use crate::{
    preferences::{Language, Theme},
    updates,
};
use windows_sys::Win32::{
    Graphics::Gdi::InvalidateRect,
    UI::{Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

const VAULT_LIST_TOP: i32 = 198;
const VAULT_ROW_HEIGHT: i32 = 72;

impl Ui {
    pub(super) fn vault_list_placement(
        &self,
        id: u16,
        mut position: Placement,
        client_height: i32,
    ) -> Placement {
        let count = self.snapshot.preferences.vaults.len();
        if self.page != super::Page::Home || count == 0 {
            return position;
        }
        // Keep the actions next to the list. Use whole rows and leave space for the footer.
        let rows = ((client_height - VAULT_LIST_TOP - 184) / VAULT_ROW_HEIGHT).max(1);
        let list_height = rows.min(count as i32) * VAULT_ROW_HEIGHT;
        let actions_top = VAULT_LIST_TOP + list_height + 16;
        match id {
            LIST => position.h = list_height,
            PRIMARY | OPEN_DRIVE | FORGET => position.y = actions_top,
            CREATE | OPEN => position.y = actions_top + 54,
            MESSAGE => position.y = actions_top + 108,
            _ => (),
        }
        position
    }

    pub(super) fn home(&mut self) {
        self.title("home_title");
        if self.snapshot.preferences.vaults.is_empty() {
            self.add(
                EMPTY_TITLE,
                "STATIC",
                self.t("empty_title"),
                SS_LEFT,
                Placement {
                    x: 52,
                    y: 254,
                    w: -104,
                    h: 36,
                },
                self.title_font,
            );
            self.add(
                EMPTY_HINT,
                "STATIC",
                self.t("empty_hint"),
                SS_LEFT,
                Placement {
                    x: 52,
                    y: 299,
                    w: -104,
                    h: 42,
                },
                self.font,
            );
            self.button(CREATE, "create", 52, 351, 222, 42);
            self.button(OPEN, "open_existing", 290, 351, 222, 42);
            return;
        }

        self.label(self.t("home_hint"), 28, 149, -56, 38, false);
        let list = self.add(
            LIST,
            "LISTBOX",
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | LBS_NOTIFY as u32
                | LBS_OWNERDRAWFIXED as u32
                | LBS_HASSTRINGS as u32
                | LBS_NOINTEGRALHEIGHT as u32,
            Placement {
                x: 28,
                y: VAULT_LIST_TOP,
                w: -56,
                h: VAULT_ROW_HEIGHT,
            },
            self.font,
        );
        unsafe {
            for vault in &self.snapshot.preferences.vaults {
                let state = if self.snapshot.mounted.contains_key(&vault.path) {
                    self.t("unlocked")
                } else {
                    self.t("locked")
                };
                let label = wide(&format!("{} · {}", vault.alias, state));
                SendMessageW(list, LB_ADDSTRING, 0, label.as_ptr() as isize);
            }
            self.selected = self
                .selected
                .min(self.snapshot.preferences.vaults.len() - 1);
            SendMessageW(list, LB_SETCURSEL, self.selected, 0);
            SendMessageW(
                list,
                LB_SETITEMHEIGHT,
                0,
                self.scale(VAULT_ROW_HEIGHT) as isize,
            );
        }

        let primary = if self.mounted_letter().is_some() {
            "lock"
        } else {
            "unlock"
        };
        self.button(PRIMARY, primary, 28, -154, -262, 44);
        self.button(OPEN_DRIVE, "open_drive", -218, -154, 190, 44);
        self.button(FORGET, "forget", -218, -154, 190, 44);
        self.button(CREATE, "create", 28, -96, 288, 38);
        self.button(OPEN, "open_existing", -324, -96, 296, 38);
    }

    pub(super) fn sync_home_actions(&self) {
        let mounted = self.mounted_letter().is_some();
        let label = wide(self.t(if mounted { "lock" } else { "unlock" }));
        let primary = self.handle(PRIMARY);
        // SAFETY: all three controls are owned by the UI thread and exist on the populated page.
        unsafe {
            SetWindowTextW(primary, label.as_ptr());
            for (id, show) in [(OPEN_DRIVE, mounted), (FORGET, !mounted)] {
                ShowWindow(self.handle(id), if show { SW_SHOWNA } else { SW_HIDE });
            }
            InvalidateRect(primary, std::ptr::null(), 0);
        }
    }

    fn path_field(&mut self, y: i32) {
        self.label(self.t("path_label"), 28, y, -56, 22, false);
        let value = self.path.clone();
        self.edit(PATH, &value, 28, y + 26, -212, false);
        self.button(BROWSE, "browse", -168, y + 26, 140, 36);
    }
    pub(super) fn add_page(&mut self, create: bool) {
        self.title(if create { "create_title" } else { "open_title" });
        self.label(
            &if create {
                format!("{}\n{}", self.t("create_hint"), self.t("single_writer"))
            } else {
                self.t("open_hint").into()
            },
            28,
            150,
            -56,
            56,
            true,
        );
        self.path_field(210);
        if create {
            self.label(self.t("password_label"), 28, 284, -56, 22, false);
            self.edit(PASSWORD, "", 28, 308, -56, true);
            self.label(self.t("confirm_label"), 28, 358, -56, 22, false);
            self.edit(CONFIRM, "", 28, 382, -56, true);
            self.label(self.t("drive_label"), 28, 432, -56, 22, false);
            self.drive_combo(456);
            self.label(self.t("recovery_warning"), 28, 500, -56, 40, true);
            self.checkbox(ACK, "confirm_ack", false, 544, 40);
        } else {
            self.label(self.t("recovery_text"), 28, 306, -56, 84, false);
            self.label(self.t("single_writer"), 28, 422, -56, 64, false);
        }
        self.button(
            SUBMIT,
            if create {
                "create_action"
            } else {
                "open_action"
            },
            28,
            -82,
            -56,
            42,
        );
    }
    pub(super) fn unlock_page(&mut self, index: usize) {
        self.title("unlock_title");
        if let Some(vault) = self.snapshot.preferences.vaults.get(index) {
            let alias = vault.alias.clone();
            let path = vault.path.to_string_lossy().into_owned();
            self.label(&alias, 28, 156, -56, 24, false);
            self.label(&path, 28, 186, -56, 54, true);
        }
        self.label(self.t("password_label"), 28, 252, -56, 22, false);
        self.edit(PASSWORD, "", 28, 278, -56, true);
        self.label(self.t("drive_label"), 28, 346, -56, 22, false);
        self.drive_combo(372);
        self.label(self.t("single_writer"), 28, 434, -56, 54, false);
        self.label(self.t("recovery_warning"), 28, 496, -56, 46, true);
        self.button(SUBMIT, "unlock_action", 28, -82, -56, 42);
    }
    pub(super) fn settings_page(&mut self) {
        self.title("settings");
        self.label(self.t("appearance"), 28, 149, -56, 22, false);
        self.label(self.t("language_label"), 28, 174, 280, 22, false);
        self.label(self.t("theme_label"), 340, 174, -368, 22, false);
        self.combo(
            LANGUAGE,
            &Language::ALL.map(|l| l.native_name().to_string()),
            Language::ALL
                .iter()
                .position(|l| *l == self.snapshot.preferences.language)
                .unwrap_or(0),
            28,
            196,
            280,
        );
        self.combo(
            THEME,
            &[self.t("light").into(), self.t("dark").into()],
            (self.snapshot.preferences.theme == Theme::Dark) as usize,
            340,
            196,
            -368,
        );
        self.checkbox(
            REDUCED,
            "reduced_motion",
            self.snapshot.preferences.reduced_motion,
            230,
            26,
        );
        self.checkbox(
            SPLASH_LAUNCH,
            "show_splash_on_launch",
            self.snapshot.preferences.show_splash_on_launch,
            256,
            26,
        );
        self.checkbox(
            SPLASH_TRAY,
            "show_splash_from_tray",
            self.snapshot.preferences.show_splash_from_tray,
            282,
            32,
        );
        self.label(self.t("drive_settings"), 28, 325, -56, 22, false);
        self.label(self.t("drive_label"), 28, 350, 168, 22, true);
        self.drive_combo(372);
        self.label(self.t("idle_label"), 228, 350, -256, 22, true);
        let idle_keys = [
            "never",
            "minutes_5",
            "minutes_15",
            "minutes_30",
            "minutes_60",
        ];
        self.combo(
            IDLE,
            &idle_keys.map(|k| self.t(k).into()),
            [0, 5, 15, 30, 60]
                .iter()
                .position(|v| *v == self.snapshot.preferences.idle_minutes)
                .unwrap_or(0),
            228,
            372,
            -256,
        );
        self.label(
            self.t(if self.drive_available {
                "runtime_ready"
            } else {
                "runtime_missing"
            }),
            28,
            410,
            -56,
            40,
            true,
        );
        self.label(
            &format!(
                "{}  ·  {} {}",
                self.t("updates_title"),
                self.t("version_label"),
                updates::VERSION
            ),
            28,
            455,
            -56,
            28,
            false,
        );
        self.checkbox(
            STARTUP,
            "startup_updates",
            self.snapshot.preferences.startup_updates,
            481,
            32,
        );
        self.button(CHECK, "check_updates", 28, 518, 276, 42);
        self.button(DOWNLOAD, "download_install", -340, 518, 312, 42);
        unsafe {
            if !matches!(self.update, UpdateView::Available(_)) || !self.snapshot.mounted.is_empty()
            {
                EnableWindow(self.handle(DOWNLOAD), 0);
            }
            if matches!(
                self.update,
                UpdateView::Checking | UpdateView::Downloading(_) | UpdateView::Ready
            ) {
                EnableWindow(self.handle(CHECK), 0);
            }
        }
        self.add(
            MESSAGE,
            "STATIC",
            &self.message_text(),
            SS_LEFT,
            Placement {
                x: 28,
                y: 571,
                w: -56,
                h: 72,
            },
            self.font,
        );
        self.button(RECOVERY, "recovery_title", 28, -72, 288, 38);
        self.button(QUIT, "quit", -188, -72, 160, 38);
    }
}
