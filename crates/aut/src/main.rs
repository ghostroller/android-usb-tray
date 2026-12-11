#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod adb;
mod app;
mod config;
mod desktop;
mod i18n;
mod network;
mod process;
mod screen_guard;
mod session;

use std::env;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use anyhow::{Context, Result, bail, ensure};

use crate::adb::Adb;
use crate::config::{Config, resolve_tool};
use crate::desktop::{SingleInstance, TrayAction, TrayState};
use crate::i18n::{LanguagePreference, Locale, Message};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Tray,
    Monitor,
    Scan,
    Help,
}

fn main() -> std::process::ExitCode {
    let console = env::args_os()
        .any(|arg| matches!(arg.to_str(), Some("--monitor" | "--scan" | "-h" | "--help")));
    if console {
        desktop::attach_console();
    }
    let mut locale = LanguagePreference::Auto.locale();
    match start(&mut locale) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            if console {
                eprintln!("{error:#}");
            } else {
                desktop::show_error(locale, &format!("{error:#}"));
            }
            std::process::ExitCode::FAILURE
        }
    }
}

fn start(error_locale: &mut Locale) -> Result<()> {
    let startup_locale = *error_locale;
    let (mode, custom_path) = parse_args(startup_locale)?;
    if mode == Mode::Help {
        println!("{}", Message::Help.localized(startup_locale));
        return Ok(());
    }
    let default = custom_path.is_none();
    let path = custom_path
        .map_or_else(config::default_path, Ok)
        .and_then(|path| Ok(std::path::absolute(path)?))
        .context(Message::ResolveConfigPath.localized(startup_locale))?;
    let _instance = if mode == Mode::Scan {
        None
    } else {
        let Some(instance) =
            SingleInstance::acquire().context(Message::CheckInstance.localized(startup_locale))?
        else {
            return Ok(());
        };
        Some(instance)
    };
    let config = if default
        && !path.try_exists().with_context(|| {
            Message::InspectConfig
                .with(path.display())
                .localized(startup_locale)
        })? {
        let config = Config::default();
        if mode != Mode::Scan {
            config.save(&path).with_context(|| {
                Message::CreateConfig
                    .with(path.display())
                    .localized(startup_locale)
            })?;
        }
        config
    } else {
        Config::load(&path, startup_locale)?
    };
    let locale = config.language.locale();
    *error_locale = locale;
    if mode == Mode::Scan {
        return scan_devices(&path, &config, locale);
    }

    let log_file = path.with_file_name("android-usb-tray.log");
    fs::create_dir_all(
        log_file
            .parent()
            .context(Message::MissingLogDirectory.localized(locale))?,
    )?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file)
        .with_context(|| {
            Message::OpenLogFile
                .with(log_file.display())
                .localized(locale)
        })?;
    let (tx, rx) = mpsc::channel();
    let view = Arc::new(Mutex::new(TrayState {
        language: config.language,
        device_status: Message::CheckingAdb.into(),
        auto_mirror: config.auto_mirror,
        dark_screen_while_mirroring: config.dark_screen_while_mirroring,
        auto_share: config.auto_share,
        sharing_mode: config.sharing_mode,
        close_vpn_on_disconnect: config.close_vpn_on_disconnect,
        selected_device: config.device_serial.clone(),
        log_file,
        ..TrayState::default()
    }));
    let monitor = mode == Mode::Monitor;
    let app = app::App::open(config, path.clone(), log, monitor);
    if monitor {
        ctrlc::set_handler(move || {
            let _ = tx.send(TrayAction::Quit);
        })
        .context(Message::RegisterInterrupt.localized(locale))?;
        app::run(app, rx, view);
        return Ok(());
    }

    let worker_view = Arc::clone(&view);
    let worker = std::thread::Builder::new()
        .name("usb-sessions".into())
        .spawn(move || app::run(app, rx, worker_view))
        .context(Message::StartUsbWorker.localized(locale))?;
    let result = desktop::run_tray(tx.clone(), view, &path);
    let _ = tx.send(TrayAction::Quit);
    worker
        .join()
        .map_err(|_| anyhow::anyhow!(Message::UsbWorkerPanicked.localized(locale)))?;
    result.context(Message::WindowsTrayFailed.localized(locale))
}

fn scan_devices(path: &Path, config: &Config, locale: Locale) -> Result<()> {
    let adb = Adb(resolve_tool(path, &config.adb_path));
    let devices = adb
        .devices()
        .context(Message::ScanDevicesFailed.localized(locale))?;
    if devices.is_empty() {
        println!("{}", Message::NoAdbTransports.localized(locale));
    }
    for device in devices {
        let connection = if device.usb {
            Message::UsbConnection
        } else {
            Message::OtherConnection
        };
        println!(
            "{}",
            Message::ScanTransport
                .with(device.label())
                .with_text(connection)
                .with_text(device.state.label())
                .with(device.id)
                .localized(locale)
        );
    }
    Ok(())
}

fn parse_args(locale: Locale) -> Result<(Mode, Option<PathBuf>)> {
    let mut mode = Mode::default();
    let mut config = None;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let flag = match arg.to_str() {
            Some("--config") => {
                ensure!(config.is_none(), Message::ConfigRepeated.localized(locale));
                config = Some(PathBuf::from(
                    args.next()
                        .context(Message::ConfigPathRequired.localized(locale))?,
                ));
                continue;
            }
            Some("--monitor") => Mode::Monitor,
            Some("--scan") => Mode::Scan,
            Some("-h" | "--help") => Mode::Help,
            _ => bail!(
                Message::UnknownArgument
                    .with(format_args!("{arg:?}"))
                    .with_text(Message::Help)
                    .localized(locale)
            ),
        };
        ensure!(
            mode == Mode::Tray,
            "{}\n{}",
            Message::ChooseOneOperation.localized(locale),
            Message::Help.localized(locale)
        );
        mode = flag;
    }
    if !cfg!(windows) && mode == Mode::Tray {
        mode = Mode::Monitor;
    }
    Ok((mode, config))
}
