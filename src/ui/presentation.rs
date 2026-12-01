//! View state and user-facing update status, independent of Win32 controls.

use crate::{i18n::text, preferences::Language, updates};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Page {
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

pub(super) const SPLASH_DURATION: Duration = Duration::from_millis(1320);

#[derive(Clone, Copy)]
pub(super) enum Splash {
    Live {
        destination: TrayOpen,
        animate: bool,
        first_frame: Option<Instant>,
    },
    Capture(Duration),
}

impl Splash {
    pub(super) fn live(destination: TrayOpen, animate: bool) -> Self {
        Self::Live {
            destination,
            animate,
            first_frame: None,
        }
    }

    pub(super) fn time(self, now: Instant) -> Duration {
        match self {
            Self::Live { animate: false, .. } => Duration::from_millis(880),
            Self::Live { first_frame, .. } => {
                first_frame.map_or(Duration::ZERO, |start| now - start)
            }
            Self::Capture(time) => time,
        }
    }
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
