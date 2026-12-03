use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use std::{io::Write as _, path::Path};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn apply(self, window: &mut gpui::Window, cx: &mut gpui::App) {
        use gpui_component::{Theme, ThemeMode};
        match self {
            Self::System => Theme::sync_system_appearance(Some(window), cx),
            Self::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            Self::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayAppearance {
    #[default]
    FollowAppearance,
    Light,
    Dark,
}

impl TrayAppearance {
    pub fn is_dark(self, application_dark: bool) -> bool {
        match self {
            Self::FollowAppearance => application_dark,
            Self::Light => false,
            Self::Dark => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayClick {
    #[default]
    MainWindow,
    PasswordQuery,
}

impl WindowSize {
    pub fn is_valid(self) -> bool {
        self.width.is_finite()
            && self.height.is_finite()
            && (340.0..=8192.0).contains(&self.width)
            && (460.0..=8192.0).contains(&self.height)
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub appearance: Appearance,
    pub tray_appearance: TrayAppearance,
    pub tray_click: TrayClick,
    pub window_size: Option<WindowSize>,
    pub favicons: crate::favicon::Settings,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

impl Preferences {
    pub fn path() -> std::path::PathBuf {
        rbw::dirs::config_file().with_file_name("gui.json")
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).context("无法读取界面偏好设置")
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Self::default())
            }
            Err(error) => Err(error).context("无法读取界面偏好设置"),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        use std::os::unix::fs::OpenOptionsExt as _;
        let parent = path.parent().context("界面偏好设置路径无效")?;
        std::fs::create_dir_all(parent)?;
        let temporary =
            path.with_extension(format!("{}.tmp", std::process::id()));
        let result = (|| {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
            file.sync_all()?;
            std::fs::rename(&temporary, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn favicon_settings_default_and_round_trip() {
        let defaults: Preferences = serde_json::from_str("{}").unwrap();
        assert!(defaults.favicons.enabled);
        assert_eq!(defaults.favicons.server, "https://icons.bitwarden.net");
        let partial: Preferences = serde_json::from_str(r#"{"favicons":{"enabled":false}}"#).unwrap();
        assert!(!partial.favicons.enabled);
        assert_eq!(partial.favicons.server, defaults.favicons.server);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("gui.json");
        std::fs::write(&path, r#"{"appearance":"dark","future_setting":true,"favicons":{"enabled":false,"server":"https://icons.example/api"}}"#).unwrap();
        let preferences = Preferences::load(&path).unwrap();
        preferences.save(&path).unwrap();
        let loaded = Preferences::load(&path).unwrap();
        assert!(!loaded.favicons.enabled);
        assert_eq!(loaded.favicons.server, "https://icons.example/api");
        assert!(loaded.appearance == Appearance::Dark);
        assert_eq!(loaded.extra["future_setting"], true);
    }

    #[test]
    fn tray_click_defaults_and_persists_without_overwriting_other_preferences(
    ) {
        assert!(
            Preferences::load(
                &tempfile::tempdir().unwrap().path().join("gui.json")
            )
            .unwrap()
            .tray_click
                == TrayClick::MainWindow
        );
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("gui.json");
        std::fs::write(
            &path,
            r#"{"appearance":"dark","future_setting":true}"#,
        )
        .unwrap();
        let mut preferences = Preferences::load(&path).unwrap();
        preferences.tray_click = TrayClick::PasswordQuery;
        preferences.save(&path).unwrap();
        let loaded = Preferences::load(&path).unwrap();
        assert!(loaded.tray_click == TrayClick::PasswordQuery);
        assert!(loaded.appearance == Appearance::Dark);
        assert_eq!(loaded.extra["future_setting"], true);
    }
    #[test]
    fn tray_theme_and_window_size_preferences() {
        for theme in [
            TrayAppearance::FollowAppearance,
            TrayAppearance::Light,
            TrayAppearance::Dark,
        ] {
            let preferences = Preferences {
                tray_appearance: theme,
                window_size: Some(WindowSize {
                    width: 520.,
                    height: 720.,
                }),
                ..Default::default()
            };
            let decoded: Preferences = serde_json::from_slice(
                &serde_json::to_vec(&preferences).unwrap(),
            )
            .unwrap();
            assert!(decoded.tray_appearance == theme);
            assert_eq!(decoded.window_size, preferences.window_size);
        }
        assert!(TrayAppearance::FollowAppearance.is_dark(true));
        assert!(!TrayAppearance::FollowAppearance.is_dark(false));
        assert!(!TrayAppearance::Light.is_dark(true));
        assert!(TrayAppearance::Dark.is_dark(false));
        assert!(!WindowSize {
            width: f32::NAN,
            height: 600.
        }
        .is_valid());
        assert!(!WindowSize {
            width: 100.,
            height: 600.
        }
        .is_valid());
        assert!(WindowSize {
            width: 400.,
            height: 600.
        }
        .is_valid());
    }
    #[test]
    fn round_trips_all_appearance_choices() {
        for appearance in
            [Appearance::System, Appearance::Light, Appearance::Dark]
        {
            let preferences = Preferences {
                appearance,
                ..Default::default()
            };
            let decoded: Preferences = serde_json::from_slice(
                &serde_json::to_vec(&preferences).unwrap(),
            )
            .unwrap();
            assert!(decoded.appearance == appearance);
        }
        assert!(
            serde_json::from_str::<Preferences>("{}")
                .unwrap()
                .appearance
                == Appearance::System
        );
        assert!(serde_json::from_str::<Preferences>(
            "{\"appearance\":\"unknown\"}"
        )
        .is_err());
    }
}
