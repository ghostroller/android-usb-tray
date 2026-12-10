use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::adb::{Adb, Device, State};
use crate::config::{Config, SharingMode, resolve_tool};
use crate::desktop::{TrayAction, TrayState};
use crate::network::Sharing;
use crate::session::{Backoff, Connection, Link, Mirror, USB_SWITCH_GRACE};

struct Session {
    number: u64,
    connection: Connection,
    mirror: Mirror,
    sharing: Sharing,
}

pub struct App {
    pub config: Config,
    pub config_path: PathBuf,
    pub adb: Adb,
    pub scrcpy: PathBuf,
    pub log: File,
    pub monitor: bool,
}

pub fn run(mut app: App, actions: mpsc::Receiver<TrayAction>, view: Arc<Mutex<TrayState>>) {
    let interval = Duration::from_millis(app.config.poll_interval_ms);
    let mut runtime = Runtime::default();
    app.report("Android USB Tray started");
    loop {
        runtime.tick(&mut app);
        if let Ok(mut display) = view.lock() {
            runtime.publish(&app.config, &mut display);
        }
        match actions.recv_timeout(interval) {
            Ok(TrayAction::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(action) => {
                runtime.action(&mut app, action);
                if let Ok(mut display) = view.lock() {
                    runtime.publish(&app.config, &mut display);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    runtime.shutdown(&mut app);
    app.report("Android USB Tray stopped");
}

#[derive(Default)]
struct Runtime {
    serial_counter: u64,
    session: Option<Session>,
    devices: Vec<Device>,
    adb_retry: Backoff,
    device_status: String,
    last_report: String,
    recent_result: Option<String>,
    retained_vpns: HashMap<String, Option<String>>,
}

impl Runtime {
    fn tick(&mut self, app: &mut App) {
        if self.adb_retry.ready(Instant::now()) {
            match app.adb.devices() {
                Ok(devices) => {
                    self.adb_retry.reset();
                    self.devices = devices;
                    self.reconcile(app);
                }
                Err(error) => {
                    let delay = self.adb_retry.fail(Instant::now());
                    self.device_status = format!(
                        "ADB query failed; retry in {} s: {error:#}",
                        delay.as_secs()
                    );
                    if let Some(session) = &mut self.session {
                        session.connection.invalidate_observation();
                    }
                    self.poll_mirror(app, false);
                }
            }
        } else {
            self.poll_mirror(app, false);
        }
        let report = format!(
            "{} | Mirroring: {} | Sharing: {}",
            self.device_status,
            self.mirror_status(),
            self.sharing_status()
        );
        if self.last_report != report {
            app.report(&report);
            self.last_report = report;
        }
    }

    fn reconcile(&mut self, app: &mut App) {
        let now = Instant::now();
        let grace = Duration::from_millis(app.config.disconnect_grace_ms);
        if let Some(session) = &mut self.session {
            let old_id = session.connection.device.id;
            let link = session.connection.observe(&self.devices, now, grace);
            let serial = session.connection.device.serial.clone();
            if link == Link::Ended {
                if let Err(error) = session.mirror.stop() {
                    self.device_status = format!("Old mirroring process cleanup pending: {error}");
                    return;
                }
                match session
                    .sharing
                    .release(&mut session.connection, &app.adb, false)
                {
                    Ok(Some(token)) => {
                        self.retained_vpns.insert(serial.clone(), Some(token));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        self.device_status =
                            format!("Old sharing session cleanup pending: {error}");
                        return;
                    }
                }
                app.report(&format!(
                    "USB session #{} ended for {serial}; owned desktop resources released",
                    session.number
                ));
                self.session = None;
            } else {
                if old_id != session.connection.device.id {
                    app.report(&format!(
                        "USB session #{} resumed for {serial} (ADB transport {old_id} → {})",
                        session.number, session.connection.device.id
                    ));
                    session.mirror.rebind();
                }
                let changing_target = app
                    .config
                    .device_serial
                    .as_ref()
                    .is_some_and(|wanted| *wanted != serial);
                if changing_target {
                    session.mirror.wanted = false;
                    session.sharing.retire();
                }
                let online = link == Link::Online;
                let retained = self.retained_vpns.entry(serial.clone()).or_default();
                session.sharing.tick(
                    &mut session.connection,
                    online,
                    &app.adb,
                    &app.config,
                    &app.config_path,
                    retained,
                );
                if retained.is_none() {
                    self.retained_vpns.remove(&serial);
                }
                if changing_target && session.sharing.is_off() && session.mirror.stop().is_ok() {
                    app.report(&format!(
                        "USB session #{} ended after target selection changed",
                        session.number
                    ));
                    self.session = None;
                } else {
                    let status = match link {
                        _ if changing_target => "Releasing previous target",
                        Link::Online if session.sharing.pauses_mirror() => {
                            "Switching USB functions"
                        }
                        Link::Online => State::Online.label(),
                        Link::Unavailable(message) => message,
                        Link::Ended => unreachable!(),
                    };
                    let mirror_ready =
                        online && !session.sharing.pauses_mirror() && !changing_target;
                    self.device_status =
                        format!("{} · {status}", session.connection.device.label());
                    self.poll_mirror(app, mirror_ready);
                    return;
                }
            }
        }

        let selected = select(&self.devices, app.config.device_serial.as_deref());
        let device = match selected {
            Ok(device) => device,
            Err(status) => {
                self.device_status = status;
                return;
            }
        };
        self.device_status = format!("{} · {}", device.label(), device.state.label());
        if device.state != State::Online {
            return;
        }
        self.serial_counter += 1;
        app.report(&format!(
            "USB session #{} started for {} (ADB transport {})",
            self.serial_counter, device.serial, device.id
        ));
        let wanted = if app.config.auto_share {
            app.config.sharing_mode
        } else {
            SharingMode::Off
        };
        self.session = Some(Session {
            number: self.serial_counter,
            connection: Connection::new(device.clone()),
            mirror: Mirror::new(app.config.auto_mirror),
            sharing: Sharing::new(wanted),
        });
        self.poll_mirror(app, true);
    }

    fn poll_mirror(&mut self, app: &App, online: bool) {
        if let Some(session) = &mut self.session {
            let device = online.then_some(&session.connection.device);
            session
                .mirror
                .tick(device, &app.scrcpy, &app.adb.0, &app.log, Instant::now());
        }
    }

    fn action(&mut self, app: &mut App, action: TrayAction) {
        let mut next = app.config.clone();
        let save = match &action {
            TrayAction::SelectDevice(serial) => {
                next.device_serial.clone_from(serial);
                true
            }
            TrayAction::SetAutoMirror(value) => {
                next.auto_mirror = *value;
                true
            }
            TrayAction::SetAutoShare(value) => {
                next.auto_share = *value;
                true
            }
            TrayAction::SetSharing(mode) => {
                next.sharing_mode = *mode;
                true
            }
            TrayAction::SetCloseVpnOnDisconnect(value) => {
                next.close_vpn_on_disconnect = *value;
                true
            }
            _ => false,
        };
        if save && let Err(error) = next.save(&app.config_path) {
            let message = format!("Could not save settings: {error:#}");
            app.report(&message);
            self.recent_result = Some(message);
            return;
        }
        app.config = next;
        if let Some(session) = &mut self.session {
            match action {
                TrayAction::StartMirroring => session.mirror.restart(),
                TrayAction::StopMirroring => session.mirror.wanted = false,
                TrayAction::SetSharing(mode) => session.sharing.request(mode),
                TrayAction::StopSharing => session.sharing.request(SharingMode::Off),
                _ => {}
            }
        }
        self.recent_result = Some(match action {
            TrayAction::StartMirroring if self.session.is_none() => {
                "Connect and authorize a USB device first".into()
            }
            TrayAction::SelectDevice(Some(serial)) => format!("Selected USB device {serial}"),
            TrayAction::SelectDevice(None) => "Automatic target selection saved".into(),
            TrayAction::StartMirroring => "Requested scrcpy reconnect".into(),
            TrayAction::StopMirroring => "Requested scrcpy stop for this connection".into(),
            TrayAction::SetAutoMirror(true) => "Enabled automatic mirroring on connection".into(),
            TrayAction::SetAutoMirror(false) => "Disabled automatic mirroring on connection".into(),
            TrayAction::SetAutoShare(true) => "Enabled automatic sharing on connection".into(),
            TrayAction::SetAutoShare(false) => "Disabled automatic sharing on connection".into(),
            TrayAction::SetSharing(mode) => format!("Sharing direction saved · {}", mode.label()),
            TrayAction::StopSharing => "Requested sharing stop for this connection".into(),
            TrayAction::SetCloseVpnOnDisconnect(true) => {
                "Saved VPN policy to close on disconnect".into()
            }
            TrayAction::SetCloseVpnOnDisconnect(false) => {
                "Saved VPN policy to keep waiting for reconnection".into()
            }
            TrayAction::Quit => unreachable!(),
        });
        app.report(self.recent_result.as_deref().unwrap_or_default());
    }

    fn mirror_status(&self) -> &str {
        self.session
            .as_ref()
            .map_or("Off", |session| session.mirror.status())
    }

    fn sharing_status(&self) -> &str {
        self.session
            .as_ref()
            .map_or("Off", |session| session.sharing.status())
    }

    fn publish(&self, config: &Config, tray: &mut TrayState) {
        self.device_status.clone_into(&mut tray.device_status);
        self.mirror_status().clone_into(&mut tray.mirror_status);
        self.sharing_status().clone_into(&mut tray.sharing_status);
        tray.recent_result.clone_from(&self.recent_result);
        tray.devices = self
            .devices
            .iter()
            .filter(|device| device.selectable())
            .map(|device| {
                (
                    device.serial.clone(),
                    format!("{} · {}", device.label(), device.state.label()),
                )
            })
            .collect();
        tray.selected_device.clone_from(&config.device_serial);
        tray.auto_mirror = config.auto_mirror;
        tray.auto_share = config.auto_share;
        tray.close_vpn_on_disconnect = config.close_vpn_on_disconnect;
        tray.sharing_mode = config.sharing_mode;
    }

    fn shutdown(&mut self, app: &mut App) {
        let Some(session) = &mut self.session else {
            return;
        };
        if let Err(error) = session.mirror.stop() {
            app.report(&format!("Could not release scrcpy during exit: {error}"));
        }
        if session.sharing.is_off() {
            return;
        }
        let deadline = Instant::now() + USB_SWITCH_GRACE;
        let grace = Duration::from_millis(app.config.disconnect_grace_ms);
        let mut pending = "Device unavailable during exit".into();
        while Instant::now() < deadline {
            if let Ok(devices) = app.adb.devices() {
                match session.connection.observe(&devices, Instant::now(), grace) {
                    Link::Online => {
                        match session
                            .sharing
                            .release(&mut session.connection, &app.adb, true)
                        {
                            Ok(_) => {
                                app.report("Sharing resources released during exit");
                                return;
                            }
                            Err(error) => pending = error,
                        }
                    }
                    Link::Ended => break,
                    Link::Unavailable(_) => {}
                }
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        app.report(&format!(
            "Android sharing cleanup unconfirmed during exit: {pending}"
        ));
        if let Err(error) = session
            .sharing
            .release(&mut session.connection, &app.adb, false)
        {
            app.report(&format!(
                "Could not release local sharing resources during exit: {error}"
            ));
        }
    }
}

fn select<'a>(devices: &'a [Device], serial: Option<&str>) -> Result<&'a Device, String> {
    let mut matches = devices.iter().filter(|device| {
        device.selectable() && serial.is_none_or(|serial| serial == device.serial)
    });
    let Some(device) = matches.next() else {
        return Err(match serial {
            Some(serial) => format!("Waiting for USB device {serial}"),
            None => "Waiting for an Android USB device".into(),
        });
    };
    if matches.next().is_some() {
        return Err("Multiple USB devices; select a target".into());
    }
    if devices
        .iter()
        .filter(|row| row.serial == device.serial)
        .count()
        > 1
    {
        return Err(format!(
            "The target {} has multiple ADB transports",
            device.serial
        ));
    }
    Ok(device)
}

impl App {
    pub fn open(config: Config, config_path: PathBuf, log: File, monitor: bool) -> Self {
        let adb = Adb(resolve_tool(&config_path, &config.adb_path));
        let scrcpy = resolve_tool(&config_path, &config.scrcpy_path);
        Self {
            config,
            config_path,
            adb,
            scrcpy,
            log,
            monitor,
        }
    }

    fn report(&mut self, message: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let _ = writeln!(
            self.log,
            "[{}.{:03}] {message}",
            now.as_secs(),
            now.subsec_millis()
        );
        if self.monitor {
            eprintln!("{message}");
        }
    }
}
