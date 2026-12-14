use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SCREEN_GUARD_TICK: Duration = Duration::from_secs(1);
const SCREEN_GUARD_COMMAND_TIMEOUT: Duration = Duration::from_secs(1);

use crate::adb::{Adb, Device, State};
use crate::config::{Config, SharingMode, resolve_tool};
use crate::desktop::{TrayAction, TrayState};
use crate::i18n::{Message, Text};
use crate::network::Sharing;
use crate::screen_guard::ScreenGuard;
use crate::session::{Backoff, Connection, Link, Mirror, USB_SWITCH_GRACE};

struct Session {
    number: u64,
    connection: Connection,
    mirror: Mirror,
    screen_guard: ScreenGuard,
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
    app.report(Message::Started);
    loop {
        runtime.tick(&mut app);
        if let Ok(mut display) = view.lock() {
            runtime.publish(&app.config, &mut display);
        }
        let wait = if app.config.dark_screen_while_mirroring || runtime.has_screen_guards() {
            interval.min(SCREEN_GUARD_TICK)
        } else {
            interval
        };
        match actions.recv_timeout(wait) {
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
    app.report(Message::Stopped);
}

#[derive(Default)]
struct Runtime {
    serial_counter: u64,
    session: Option<Session>,
    devices: Vec<Device>,
    adb_retry: Backoff,
    device_status: Text,
    last_report: Text,
    recent_result: Option<Text>,
    retained_vpns: HashMap<String, Option<String>>,
    retired_screen_guards: HashMap<String, ScreenGuard>,
}

impl Runtime {
    fn tick(&mut self, app: &mut App) {
        if self.adb_retry.ready(Instant::now()) {
            match app.adb.devices() {
                Ok(devices) => {
                    self.adb_retry.reset();
                    self.devices = devices;
                    self.poll_retired_screen_guards(&app.adb);
                    self.reconcile(app);
                }
                Err(error) => {
                    let delay = self.adb_retry.fail(Instant::now());
                    self.device_status = Message::AdbQueryFailed
                        .with(delay.as_secs())
                        .with(format_args!("{error:#}"));
                    if let Some(session) = &mut self.session {
                        session.connection.invalidate_observation();
                    }
                    self.poll_mirror(app, false);
                    self.poll_screen_guard(app, false, false);
                }
            }
        } else {
            self.poll_mirror(app, false);
            self.poll_screen_guard(app, false, false);
        }
        let report = Message::RuntimeStatus
            .with_text(&self.device_status)
            .with_text(self.mirror_status())
            .with_text(self.screen_status())
            .with_text(self.sharing_status());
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
                retire_screen_guard(session, &mut self.retired_screen_guards);
                if let Err(error) = session.mirror.stop() {
                    self.device_status = Message::MirrorCleanupPending.with(error);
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
                        self.device_status = Message::SharingCleanupPending.with(error);
                        return;
                    }
                }
                app.report(Message::SessionEnded.with(session.number).with(&serial));
                self.session = None;
            } else {
                if old_id != session.connection.device.id {
                    app.report(
                        Message::SessionResumed
                            .with(session.number)
                            .with(&serial)
                            .with(old_id)
                            .with(session.connection.device.id),
                    );
                    session.mirror.rebind();
                }
                let changing_target = app
                    .config
                    .device_serial
                    .as_ref()
                    .is_some_and(|wanted| *wanted != serial);
                if changing_target {
                    session.mirror.wanted = false;
                    session.screen_guard.retire();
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
                    tick_screen_guard(session, app, online, false);
                    retire_screen_guard(session, &mut self.retired_screen_guards);
                    app.report(Message::SessionEndedTargetChanged.with(session.number));
                    self.session = None;
                } else {
                    let status = match link {
                        _ if changing_target => Message::ReleasingTarget,
                        Link::Online if session.sharing.pauses_mirror() => Message::SwitchingUsb,
                        Link::Online => State::Online.label(),
                        Link::Unavailable(message) => message,
                        Link::Ended => unreachable!(),
                    };
                    let mirror_ready =
                        online && !session.sharing.pauses_mirror() && !changing_target;
                    self.device_status = Message::DeviceStatus
                        .with(session.connection.device.label())
                        .with_text(status);
                    self.poll_mirror(app, mirror_ready);
                    self.poll_screen_guard(app, online, mirror_ready);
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
        self.device_status = Message::DeviceStatus
            .with(device.label())
            .with_text(device.state.label());
        if device.state != State::Online {
            return;
        }
        self.serial_counter += 1;
        app.report(
            Message::SessionStarted
                .with(self.serial_counter)
                .with(&device.serial)
                .with(device.id),
        );
        let wanted = if app.config.auto_share {
            app.config.sharing_mode
        } else {
            SharingMode::Off
        };
        self.session = Some(Session {
            number: self.serial_counter,
            connection: Connection::new(device.clone()),
            mirror: Mirror::new(app.config.auto_mirror, app.config.scrcpy_keyboard),
            screen_guard: self
                .retired_screen_guards
                .remove(&device.serial)
                .unwrap_or_default(),
            sharing: Sharing::new(wanted),
        });
        self.poll_mirror(app, true);
        self.poll_screen_guard(app, true, true);
    }

    fn poll_mirror(&mut self, app: &App, online: bool) {
        if let Some(session) = &mut self.session {
            let device = online.then_some(&session.connection.device);
            session
                .mirror
                .tick(device, &app.scrcpy, &app.adb.0, &app.log, Instant::now());
        }
    }

    fn has_screen_guards(&self) -> bool {
        !self.retired_screen_guards.is_empty()
            || self
                .session
                .as_ref()
                .is_some_and(|session| session.screen_guard.active())
    }

    fn poll_screen_guard(&mut self, app: &App, online: bool, mirror_ready: bool) {
        if let Some(session) = &mut self.session {
            tick_screen_guard(session, app, online, mirror_ready);
        }
    }

    fn poll_retired_screen_guards(&mut self, adb: &Adb) {
        self.retired_screen_guards.retain(|serial, guard| {
            if let Ok(device) = select(&self.devices, Some(serial))
                && device.state == State::Online
            {
                guard.poll(Instant::now(), |args| screen_adb(adb, device, args));
            }
            guard.active()
        });
    }

    fn action(&mut self, app: &mut App, action: TrayAction) {
        let mut next = app.config.clone();
        let save = match &action {
            TrayAction::SetLanguage(language) => {
                next.language = *language;
                true
            }
            TrayAction::SelectDevice(serial) => {
                next.device_serial.clone_from(serial);
                true
            }
            TrayAction::SetAutoMirror(value) => {
                next.auto_mirror = *value;
                true
            }
            TrayAction::SetDarkScreenWhileMirroring(value) => {
                next.dark_screen_while_mirroring = *value;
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
            let message = Message::SaveSettingsFailed.with(format_args!("{error:#}"));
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
        let result = match action {
            TrayAction::SetLanguage(_) => Message::ChangeLanguage.into(),
            TrayAction::StartMirroring if self.session.is_none() => {
                Message::ConnectAndAuthorize.into()
            }
            TrayAction::SelectDevice(Some(serial)) => Message::SelectedDevice.with(serial),
            TrayAction::SelectDevice(None) => Message::SavedAutomaticTarget.into(),
            TrayAction::StartMirroring => Message::RequestedMirrorReconnect.into(),
            TrayAction::StopMirroring => Message::RequestedMirrorStop.into(),
            TrayAction::SetAutoMirror(true) => Message::AutoMirrorEnabled.into(),
            TrayAction::SetAutoMirror(false) => Message::AutoMirrorDisabled.into(),
            TrayAction::SetDarkScreenWhileMirroring(true) => Message::DarkScreenEnabled.into(),
            TrayAction::SetDarkScreenWhileMirroring(false) => {
                Message::ScreenRestoreRequested.into()
            }
            TrayAction::SetAutoShare(true) => Message::AutoSharingEnabled.into(),
            TrayAction::SetAutoShare(false) => Message::AutoSharingDisabled.into(),
            TrayAction::SetSharing(mode) => Message::SharingDirectionSaved.with_text(mode.label()),
            TrayAction::StopSharing => Message::RequestedSharingStop.into(),
            TrayAction::SetCloseVpnOnDisconnect(true) => Message::VpnClosePolicySaved.into(),
            TrayAction::SetCloseVpnOnDisconnect(false) => Message::VpnKeepPolicySaved.into(),
            TrayAction::Quit => unreachable!(),
        };
        app.report(&result);
        self.recent_result = Some(result);
    }

    fn mirror_status(&self) -> Text {
        self.session.as_ref().map_or_else(
            || Message::Off.into(),
            |session| session.mirror.status().clone(),
        )
    }

    fn screen_status(&self) -> Text {
        self.session.as_ref().map_or_else(
            || Message::Off.into(),
            |session| session.screen_guard.status().clone(),
        )
    }

    fn sharing_status(&self) -> Text {
        self.session.as_ref().map_or_else(
            || Message::Off.into(),
            |session| session.sharing.status().clone(),
        )
    }

    fn publish(&self, config: &Config, tray: &mut TrayState) {
        tray.language = config.language;
        tray.device_status.clone_from(&self.device_status);
        tray.mirror_status = self.mirror_status();
        tray.screen_status = self.screen_status();
        tray.sharing_status = self.sharing_status();
        tray.recent_result.clone_from(&self.recent_result);
        tray.devices = self
            .devices
            .iter()
            .filter(|device| device.selectable())
            .map(|device| {
                (
                    device.serial.clone(),
                    Message::DeviceStatus
                        .with(device.label())
                        .with_text(device.state.label()),
                )
            })
            .collect();
        tray.selected_device.clone_from(&config.device_serial);
        tray.auto_mirror = config.auto_mirror;
        tray.dark_screen_while_mirroring = config.dark_screen_while_mirroring;
        tray.auto_share = config.auto_share;
        tray.close_vpn_on_disconnect = config.close_vpn_on_disconnect;
        tray.sharing_mode = config.sharing_mode;
    }

    fn shutdown(&mut self, app: &mut App) {
        let Some(session) = &mut self.session else {
            return;
        };
        if let Err(error) = session.mirror.stop() {
            app.report(Message::ExitMirrorReleaseFailed.with(error));
        }
        if session.screen_guard.active() {
            session.screen_guard.retire();
            let serial = &session.connection.device.serial;
            if let Ok(devices) = app.adb.devices()
                && let Ok(device) = select(&devices, Some(serial))
                && device.state == State::Online
            {
                let deadline = Instant::now() + Duration::from_secs(2);
                while session.screen_guard.active() && Instant::now() < deadline {
                    session
                        .screen_guard
                        .poll(Instant::now(), |args| screen_adb(&app.adb, device, args));
                    if session.screen_guard.active() {
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
            }
            if session.screen_guard.active() {
                app.report(Message::ScreenRestoreDelegated);
            } else {
                app.report(session.screen_guard.status());
            }
        }
        if session.sharing.is_off() {
            return;
        }
        let deadline = Instant::now() + USB_SWITCH_GRACE;
        let grace = Duration::from_millis(app.config.disconnect_grace_ms);
        let mut pending = Text::from(Message::ExitDeviceUnavailable);
        while Instant::now() < deadline {
            if let Ok(devices) = app.adb.devices() {
                match session.connection.observe(&devices, Instant::now(), grace) {
                    Link::Online => {
                        match session
                            .sharing
                            .release(&mut session.connection, &app.adb, true)
                        {
                            Ok(_) => {
                                app.report(Message::ExitSharingReleased);
                                return;
                            }
                            Err(error) => pending = Text::raw(error),
                        }
                    }
                    Link::Ended => break,
                    Link::Unavailable(_) => {}
                }
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        app.report(Message::ExitSharingCleanupUnconfirmed.with_text(pending));
        if let Err(error) = session
            .sharing
            .release(&mut session.connection, &app.adb, false)
        {
            app.report(Message::ExitSharingReleaseFailed.with(error));
        }
    }
}

fn screen_adb(adb: &Adb, device: &Device, args: &[&str]) -> Result<String, String> {
    if args.first() == Some(&"install") {
        adb.target(device, args)
    } else {
        adb.target_with_timeout(device, args, SCREEN_GUARD_COMMAND_TIMEOUT)
    }
}

fn tick_screen_guard(session: &mut Session, app: &App, online: bool, mirror_ready: bool) {
    let device = &session.connection.device;
    let mirror_since = (mirror_ready && app.config.dark_screen_while_mirroring)
        .then(|| session.mirror.running_since())
        .flatten();
    session.screen_guard.tick(
        Instant::now(),
        online.then_some(device.id),
        mirror_since,
        &app.config_path.with_file_name(&app.config.apk_path),
        |args| screen_adb(&app.adb, device, args),
    );
}

fn retire_screen_guard(session: &mut Session, retired: &mut HashMap<String, ScreenGuard>) {
    if session.screen_guard.active() {
        session.screen_guard.retire();
        retired.insert(
            session.connection.device.serial.clone(),
            std::mem::take(&mut session.screen_guard),
        );
    }
}

fn select<'a>(devices: &'a [Device], serial: Option<&str>) -> Result<&'a Device, Text> {
    let mut matches = devices.iter().filter(|device| {
        device.selectable() && serial.is_none_or(|serial| serial == device.serial)
    });
    let Some(device) = matches.next() else {
        return Err(match serial {
            Some(serial) => Message::WaitingSelectedDevice.with(serial),
            None => Message::WaitingUsbDevice.into(),
        });
    };
    if matches.next().is_some() {
        return Err(Message::ChooseTargetDevice.into());
    }
    if devices
        .iter()
        .filter(|row| row.serial == device.serial)
        .count()
        > 1
    {
        return Err(Message::SelectedDeviceAmbiguous.with(&device.serial));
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

    fn report(&mut self, message: impl Into<Text>) {
        let message = message.into();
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
            eprintln!("{}", message.localized(self.config.language.locale()));
        }
    }
}
