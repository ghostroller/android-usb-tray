#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod adb;
mod app;
mod config;
mod desktop;
mod network;
mod process;
mod screen_guard;
mod session;

use std::env;
use std::fs::{self, OpenOptions};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

use anyhow::{Context, Result, bail, ensure};

use crate::adb::Adb;
use crate::config::{Config, resolve_tool};
use crate::desktop::{SingleInstance, TrayAction, TrayState};

const USAGE: &str = "Usage: android-usb-tray [--config PATH] [--monitor | --scan]\n\
                     Launches the Windows tray by default.\n\
                     --monitor  Runs in the foreground with log output. Stop with Ctrl+C.\n\
                     --scan     Prints the current ADB transports without starting sessions.";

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
    match start() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            if console {
                eprintln!("{error:#}");
            } else {
                desktop::show_error(&format!("{error:#}"));
            }
            std::process::ExitCode::FAILURE
        }
    }
}

fn start() -> Result<()> {
    let (mode, custom_path) = parse_args()?;
    if mode == Mode::Help {
        println!("{USAGE}");
        return Ok(());
    }
    let default = custom_path.is_none();
    let path = std::path::absolute(match custom_path {
        Some(path) => path,
        None => config::default_path()?,
    })?;
    let _instance = if mode == Mode::Scan {
        None
    } else {
        let Some(instance) =
            SingleInstance::acquire().context("could not check for an existing instance")?
        else {
            return Ok(());
        };
        Some(instance)
    };
    let config = if default && !path.try_exists()? {
        let config = Config::default();
        if mode != Mode::Scan {
            config
                .save(&path)
                .with_context(|| format!("could not create {}", path.display()))?;
        }
        config
    } else {
        Config::load(&path)?
    };
    if mode == Mode::Scan {
        let adb = Adb(resolve_tool(&path, &config.adb_path));
        let devices = adb.devices()?;
        if devices.is_empty() {
            println!("No ADB transports");
        }
        for device in devices {
            let connection = if device.usb { "USB" } else { "Other" };
            println!(
                "{}\t{connection}\t{}\ttransport {}",
                device.label(),
                device.state.label(),
                device.id
            );
        }
        return Ok(());
    }

    let log_file = path.with_file_name("android-usb-tray.log");
    fs::create_dir_all(log_file.parent().context("missing log directory")?)?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file)
        .with_context(|| format!("could not open {}", log_file.display()))?;
    let (tx, rx) = mpsc::channel();
    let view = Arc::new(Mutex::new(TrayState {
        device_status: "Checking ADB".into(),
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
        .context("could not register Ctrl+C handler")?;
        app::run(app, rx, view);
        return Ok(());
    }

    let worker_view = Arc::clone(&view);
    let worker = std::thread::Builder::new()
        .name("usb-sessions".into())
        .spawn(move || app::run(app, rx, worker_view))?;
    let result = desktop::run_tray(tx.clone(), view, &path);
    let _ = tx.send(TrayAction::Quit);
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("USB session worker panicked"))?;
    result.context("Windows tray failed")
}

fn parse_args() -> Result<(Mode, Option<PathBuf>)> {
    let mut mode = Mode::default();
    let mut config = None;
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let flag = match arg.to_str() {
            Some("--config") => {
                ensure!(config.is_none(), "--config was given twice");
                config = Some(PathBuf::from(args.next().context("--config needs a path")?));
                continue;
            }
            Some("--monitor") => Mode::Monitor,
            Some("--scan") => Mode::Scan,
            Some("-h" | "--help") => Mode::Help,
            _ => bail!("Unknown argument {arg:?}\n{USAGE}"),
        };
        ensure!(mode == Mode::Tray, "Choose one operation\n{USAGE}");
        mode = flag;
    }
    if !cfg!(windows) && mode == Mode::Tray {
        mode = Mode::Monitor;
    }
    Ok((mode, config))
}
