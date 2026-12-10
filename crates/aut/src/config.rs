use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SharingMode {
    #[default]
    Off,
    ComputerToPhone,
    PhoneToComputer,
}

impl SharingMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::ComputerToPhone => "Use computer Internet",
            Self::PhoneToComputer => "Use phone Internet",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub adb_path: PathBuf,
    pub scrcpy_path: PathBuf,
    #[serde(rename = "relay_path", skip_serializing)]
    _legacy_relay_path: Option<PathBuf>,
    pub apk_path: PathBuf,
    pub relay_port: u16,
    pub enable_ipv6: bool,
    pub device_serial: Option<String>,
    pub poll_interval_ms: u64,
    pub disconnect_grace_ms: u64,
    pub auto_mirror: bool,
    pub dark_screen_while_mirroring: bool,
    pub auto_share: bool,
    pub sharing_mode: SharingMode,
    pub close_vpn_on_disconnect: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            adb_path: "adb".into(),
            scrcpy_path: "scrcpy".into(),
            _legacy_relay_path: None,
            apk_path: "android-usb-tray-vpn.apk".into(),
            relay_port: 31416,
            enable_ipv6: false,
            device_serial: None,
            poll_interval_ms: 1000,
            disconnect_grace_ms: 2500,
            auto_mirror: true,
            dark_screen_while_mirroring: false,
            auto_share: false,
            sharing_mode: SharingMode::Off,
            close_vpn_on_disconnect: true,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let content = fs::read_to_string(path)
            .with_context(|| format!("could not read {}", path.display()))?;
        let config: Self = toml::from_str(&content)
            .with_context(|| format!("invalid configuration in {}", path.display()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let directory = path.parent().context("missing configuration directory")?;
        fs::create_dir_all(directory)?;
        let mut pending = tempfile::NamedTempFile::new_in(directory)?;
        pending.write_all(toml::to_string_pretty(self)?.as_bytes())?;
        pending.as_file().sync_all()?;
        pending.persist(path)?;
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        for (name, path) in [
            ("adb_path", &self.adb_path),
            ("scrcpy_path", &self.scrcpy_path),
            ("apk_path", &self.apk_path),
        ] {
            ensure!(!path.as_os_str().is_empty(), "{name} cannot be empty");
        }
        ensure!(
            (200..=10_000).contains(&self.poll_interval_ms),
            "poll_interval_ms must be between 200 and 10000"
        );
        ensure!(
            (200..=30_000).contains(&self.disconnect_grace_ms),
            "disconnect_grace_ms must be between 200 and 30000"
        );
        ensure!(self.relay_port != 0, "relay_port cannot be zero");
        if let Some(serial) = &self.device_serial {
            ensure!(
                !serial.trim().is_empty() && !serial.chars().any(char::is_control),
                "device_serial must be a nonempty ADB serial"
            );
        }
        Ok(())
    }
}

pub fn default_path() -> Result<PathBuf> {
    let directory = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(|path| PathBuf::from(path).join("AndroidUSBTray"))
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|path| PathBuf::from(path).join(".config")))
            .map(|path| path.join("android-usb-tray"))
    };
    Ok(directory.unwrap_or(env::current_dir()?).join("config.toml"))
}

pub fn resolve_tool(config_path: &Path, tool: &Path) -> PathBuf {
    if tool.components().count() == 1 {
        tool.to_path_buf()
    } else {
        config_path.with_file_name(tool)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_old_relay_path_without_saving_it_again() {
        let config: Config =
            toml::from_str("relay_path = 'gnirehtet.exe'\nrelay_port = 45678").unwrap();
        config.validate().unwrap();
        assert_eq!(config.relay_port, 45678);
        assert!(!config.enable_ipv6);
        assert!(!config.dark_screen_while_mirroring);
        assert!(!toml::to_string(&config).unwrap().contains("relay_path"));
    }

    #[test]
    fn saves_settings_over_an_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        Config::default().save(&path).unwrap();
        let mut config = Config::load(&path).unwrap();
        config.auto_mirror = false;
        config.dark_screen_while_mirroring = true;
        config.enable_ipv6 = true;
        config.device_serial = Some("phone".into());
        config.sharing_mode = SharingMode::PhoneToComputer;
        config.save(&path).unwrap();

        let saved = Config::load(&path).unwrap();
        assert!(!saved.auto_mirror);
        assert!(saved.dark_screen_while_mirroring);
        assert!(saved.enable_ipv6);
        assert_eq!(saved.device_serial.as_deref(), Some("phone"));
        assert_eq!(saved.sharing_mode, SharingMode::PhoneToComputer);
    }
}
