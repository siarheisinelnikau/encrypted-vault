use crate::{
    crypto,
    error::{Result, VaultError},
    store::{atomic_replace, check_backing_path, read_bounded, write_new},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Ru,
    Fr,
    De,
    Es,
    It,
}
impl Language {
    pub const ALL: [Self; 6] = [Self::En, Self::Ru, Self::Fr, Self::De, Self::Es, Self::It];
    pub fn native_name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ru => "Русский",
            Self::Fr => "Français",
            Self::De => "Deutsch",
            Self::Es => "Español",
            Self::It => "Italiano",
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ru => "ru",
            Self::Fr => "fr",
            Self::De => "de",
            Self::Es => "es",
            Self::It => "it",
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    Light,
    #[default]
    Dark,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecentVault {
    pub path: PathBuf,
    pub alias: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub language: Language,
    pub theme: Theme,
    pub reduced_motion: bool,
    pub show_splash_on_launch: bool,
    pub show_splash_from_tray: bool,
    pub startup_updates: bool,
    pub preferred_letter: char,
    pub idle_minutes: u32,
    pub vaults: Vec<RecentVault>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: Language::En,
            theme: Theme::default(),
            reduced_motion: false,
            show_splash_on_launch: true,
            show_splash_from_tray: false,
            startup_updates: true,
            preferred_letter: 'V',
            idle_minutes: 0,
            vaults: Vec::new(),
        }
    }
}

pub fn config_path() -> Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("EncryptedVault").join("preferences.json"))
        .ok_or_else(|| VaultError::Io(std::io::Error::other("LOCALAPPDATA is unavailable")))
}
impl Preferences {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        check_backing_path(path)?;
        let value: Self = serde_json::from_slice(&read_bounded(path, 512 * 1024)?)
            .map_err(|_| VaultError::Format)?;
        if value.vaults.len() > 100
            || !('D'..='Z').contains(&value.preferred_letter)
            || ![0, 5, 15, 30, 60].contains(&value.idle_minutes)
            || value
                .vaults
                .iter()
                .any(|v| v.alias.len() > 240 || !v.path.is_absolute())
        {
            return Err(VaultError::Format);
        }
        Ok(value)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        save_json(path, self)
    }
    pub fn remember(&mut self, path: PathBuf, alias: String) -> Result<()> {
        if let Some(v) = self.vaults.iter_mut().find(|v| v.path == path) {
            v.alias = alias;
            return Ok(());
        }
        if self.vaults.len() >= 100 {
            return Err(VaultError::TooLarge);
        }
        self.vaults.push(RecentVault { path, alias });
        Ok(())
    }
}

fn save_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let parent = path.parent().ok_or(VaultError::InvalidPath)?;
    fs::create_dir_all(parent)?;
    check_backing_path(parent)?;
    if path.exists() {
        check_backing_path(path)?;
    }
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| VaultError::Format)?;
    let pending = parent.join(format!("preferences-{}.pending", crypto::new_id()?));
    write_new(&pending, &bytes)?;
    atomic_replace(&pending, path)
}

/// Screen-space bounds of the normal window, relative to its saved monitor work area and DPI.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WindowPlacement {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) work_left: i32,
    pub(crate) work_top: i32,
    pub(crate) dpi: u32,
}

#[cfg(windows)]
impl WindowPlacement {
    pub(crate) fn load(preferences: &Path) -> Option<Self> {
        let path = preferences.with_file_name("window-placement.json");
        check_backing_path(&path).ok()?;
        let data = read_bounded(&path, 8 * 1024).ok()?;
        let placement: Self = serde_json::from_slice(&data).ok()?;
        (placement.width > 0 && placement.height > 0 && (48..=960).contains(&placement.dpi))
            .then_some(placement)
    }

    pub(crate) fn save(self, preferences: &Path) -> Result<()> {
        save_json(&preferences.with_file_name("window-placement.json"), &self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferences_round_trip_and_invalid_settings_are_preserved() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("preferences.json");
        let p = Preferences {
            language: Language::Fr,
            theme: Theme::Dark,
            reduced_motion: true,
            startup_updates: false,
            idle_minutes: 15,
            ..Preferences::default()
        };
        p.save(&path).unwrap();
        let read = Preferences::load(&path).unwrap();
        assert_eq!(read.language, Language::Fr);
        assert_eq!(read.theme, Theme::Dark);
        assert!(!read.startup_updates);
        assert!(read.reduced_motion);
        std::fs::write(&path, b"broken preferences").unwrap();
        assert!(Preferences::load(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"broken preferences");
    }

    #[test]
    fn existing_settings_keep_their_values_and_inherit_splash_defaults() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("preferences.json");
        fs::write(&path, br#"{"language":"fr","theme":"dark","reduced_motion":true,"startup_updates":false,"preferred_letter":"W","idle_minutes":15}"#).unwrap();
        let p = Preferences::load(&path).unwrap();
        assert!(p.show_splash_on_launch);
        assert!(!p.show_splash_from_tray);
        assert_eq!(p.language, Language::Fr);
        assert_eq!(p.theme, Theme::Dark);
        assert_eq!(p.preferred_letter, 'W');
        assert_eq!(p.idle_minutes, 15);
        assert!(p.reduced_motion);
        assert!(!p.startup_updates);
    }

    #[test]
    fn theme_defaults_to_dark_and_keeps_an_explicit_light_choice() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preferences.json");
        assert_eq!(Preferences::load(&path).unwrap().theme, Theme::Dark);
        fs::write(&path, br#"{"startup_updates":false}"#).unwrap();
        assert_eq!(Preferences::load(&path).unwrap().theme, Theme::Dark);
        fs::write(&path, br#"{"theme":"light","startup_updates":false}"#).unwrap();
        let saved = Preferences::load(&path).unwrap();
        assert_eq!(saved.theme, Theme::Light);
        saved.save(&path).unwrap();
        assert_eq!(Preferences::load(&path).unwrap().theme, Theme::Light);
    }

    #[test]
    fn splash_choices_survive_reload_in_all_four_combinations() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("preferences.json");
        for (launch, from_tray) in [(true, false), (true, true), (false, true), (false, false)] {
            let mut p = Preferences::load(&path).unwrap();
            p.show_splash_on_launch = launch;
            p.show_splash_from_tray = from_tray;
            p.save(&path).unwrap();
            let p = Preferences::load(&path).unwrap();
            assert_eq!(p.show_splash_on_launch, launch);
            assert_eq!(p.show_splash_from_tray, from_tray);
        }
    }
}
