//! View state and user-facing update status, independent of Win32 controls.

use super::splash::{DISMISS_MS, DURATION_MS};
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

/// The clock of the startup scene. It starts with the first frame that reaches the window and
/// follows the wall clock, so a late paint skips frames instead of stretching the scene.
#[derive(Clone, Copy)]
pub(super) enum Splash {
    Live {
        first_frame: Option<Instant>,
        /// A click or a key asked for the ending at this time.
        dismissed: Option<Instant>,
    },
    Capture(Duration),
}

impl Splash {
    pub(super) const LIVE: Self = Self::Live {
        first_frame: None,
        dismissed: None,
    };

    pub(super) fn started(self) -> bool {
        matches!(
            self,
            Self::Live {
                first_frame: Some(_),
                ..
            }
        )
    }

    pub(super) fn time(self, now: Instant) -> Duration {
        match self {
            Self::Live { first_frame, .. } => {
                first_frame.map_or(Duration::ZERO, |start| now.saturating_duration_since(start))
            }
            Self::Capture(time) => time,
        }
    }

    /// Runs the ending from now on; a later request does not restart it.
    pub(super) fn dismiss(&mut self, now: Instant) {
        if let Self::Live {
            dismissed: dismissed @ None,
            ..
        } = self
        {
            *dismissed = Some(now);
        }
    }

    /// How far a requested ending has run, 0..1.
    pub(super) fn dismissal(self, now: Instant) -> f32 {
        match self {
            Self::Live {
                dismissed: Some(at),
                ..
            } => (now.saturating_duration_since(at).as_secs_f32() * 1000.0 / DISMISS_MS).min(1.0),
            _ => 0.0,
        }
    }

    pub(super) fn finished(self, now: Instant) -> bool {
        self.time(now).as_secs_f32() * 1000.0 >= DURATION_MS || self.dismissal(now) >= 1.0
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
