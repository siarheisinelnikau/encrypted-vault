//! View state and user-facing update status, independent of Win32 controls.

use crate::{i18n::text, preferences::Language, updates};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Page {
    Splash,
    Home,
    Add(bool),
    Unlock(usize),
    Settings,
}

#[derive(Clone, Copy)]
pub(super) enum TrayOpen {
    Current,
    Home,
    Settings,
}
#[derive(Clone)]
pub(super) enum UpdateView {
    Idle,
    Checking,
    Current,
    Available(updates::Available),
    Downloading(u8),
    Failed,
    Ready,
}

impl UpdateView {
    pub(super) fn status(&self, language: Language, drives_mounted: bool) -> String {
        let t = |key| text(language, key);
        match self {
            UpdateView::Idle => t("update_idle").into(),
            UpdateView::Checking => t("update_checking").into(),
            UpdateView::Current => t("update_current").into(),
            UpdateView::Available(a) => format!(
                "{} {}{}",
                t("update_available"),
                a.version,
                if !drives_mounted {
                    String::new()
                } else {
                    format!("\n{}", t("install_lock_first"))
                }
            ),
            UpdateView::Downloading(p) => format!("{} {p}%", t("update_downloading")),
            UpdateView::Failed => t("update_failed").into(),
            UpdateView::Ready => t("update_ready").into(),
        }
    }
}
