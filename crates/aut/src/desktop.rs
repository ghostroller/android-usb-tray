use std::path::PathBuf;

use crate::config::SharingMode;
use crate::i18n::{LanguagePreference, Text};

#[derive(Debug)]
pub enum TrayAction {
    SetLanguage(LanguagePreference),
    SelectDevice(Option<String>),
    StartMirroring,
    StopMirroring,
    SetAutoMirror(bool),
    SetDarkScreenWhileMirroring(bool),
    SetAutoShare(bool),
    SetSharing(SharingMode),
    StopSharing,
    SetCloseVpnOnDisconnect(bool),
    Quit,
}

#[derive(Clone, Default)]
pub struct TrayState {
    pub language: LanguagePreference,
    pub device_status: Text,
    pub mirror_status: Text,
    pub screen_status: Text,
    pub sharing_status: Text,
    pub recent_result: Option<Text>,
    pub devices: Vec<(String, Text)>,
    pub selected_device: Option<String>,
    pub auto_mirror: bool,
    pub dark_screen_while_mirroring: bool,
    pub auto_share: bool,
    pub close_vpn_on_disconnect: bool,
    pub sharing_mode: SharingMode,
    pub log_file: PathBuf,
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{SingleInstance, attach_console, run_tray, show_error};

#[cfg(not(windows))]
mod portable {
    use std::io;
    use std::path::Path;
    use std::sync::{Arc, Mutex, mpsc::Sender};

    use crate::i18n::{Locale, Message};

    use super::{TrayAction, TrayState};

    pub struct SingleInstance;

    impl SingleInstance {
        pub fn acquire() -> io::Result<Option<Self>> {
            Ok(Some(Self))
        }
    }

    pub fn attach_console() {}

    pub fn show_error(locale: Locale, message: &str) {
        eprintln!("{}", Message::StartupError.with(message).localized(locale));
    }

    pub fn run_tray(
        _actions: Sender<TrayAction>,
        _state: Arc<Mutex<TrayState>>,
        _config_path: &Path,
    ) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            Message::TrayOnlyWindows.localized(crate::i18n::LanguagePreference::Auto.locale()),
        ))
    }
}

#[cfg(not(windows))]
pub use portable::{SingleInstance, attach_console, run_tray, show_error};
