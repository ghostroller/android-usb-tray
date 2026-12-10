use std::path::PathBuf;

use crate::config::SharingMode;

#[derive(Debug)]
pub enum TrayAction {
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
    pub device_status: String,
    pub mirror_status: String,
    pub screen_status: String,
    pub sharing_status: String,
    pub recent_result: Option<String>,
    pub devices: Vec<(String, String)>,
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

    use super::{TrayAction, TrayState};

    pub struct SingleInstance;

    impl SingleInstance {
        pub fn acquire() -> io::Result<Option<Self>> {
            Ok(Some(Self))
        }
    }

    pub fn attach_console() {}

    pub fn show_error(message: &str) {
        eprintln!("{message}");
    }

    pub fn run_tray(
        _actions: Sender<TrayAction>,
        _state: Arc<Mutex<TrayState>>,
        _config_path: &Path,
    ) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "the system tray is available on Windows; use --monitor on this platform",
        ))
    }
}

#[cfg(not(windows))]
pub use portable::{SingleInstance, attach_console, run_tray, show_error};
