use crate::adb::{Device, State};
use crate::config::ScrcpyKeyboard;
use crate::i18n::{Message, Text, devices::DeviceMessage};
use crate::process::{ManagedChild, quiet_command};
use std::fs::File;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(windows)]
mod windows;

pub const USB_SWITCH_GRACE: Duration = Duration::from_secs(20);

#[derive(Debug, PartialEq, Eq)]
pub enum Link {
    Online,
    Unavailable(Message),
    Ended,
}

pub struct Connection {
    pub device: Device,
    missing_since: Option<Instant>,
    switch_deadline: Option<Instant>,
}

impl Connection {
    pub fn new(device: Device) -> Self {
        Self {
            device,
            missing_since: None,
            switch_deadline: None,
        }
    }

    pub fn invalidate_observation(&mut self) {
        self.missing_since = None;
    }

    pub fn begin_usb_switch(&mut self, now: Instant) {
        self.missing_since = None;
        self.switch_deadline = Some(now + USB_SWITCH_GRACE);
    }

    pub fn end_usb_switch(&mut self) {
        self.switch_deadline = None;
    }

    pub fn observe(&mut self, list: &[Device], now: Instant, grace: Duration) -> Link {
        let matching = list
            .iter()
            .find(|device| device.usb && device.serial == self.device.serial);
        let switching = self.switch_deadline.is_some_and(|until| now < until);
        if let Some(device) = matching {
            self.missing_since = None;
            if list
                .iter()
                .filter(|row| row.serial == device.serial)
                .count()
                > 1
            {
                return Link::Unavailable(Message::DuplicateTargetTransport);
            }
            if device.id != self.device.id {
                let same_bus = self.device.bus.is_empty()
                    || device.bus.is_empty()
                    || self.device.bus == device.bus;
                if !switching || !same_bus {
                    return Link::Ended;
                }
            }
            self.device = device.clone();
            return match device.state {
                State::Online => Link::Online,
                _ if switching => Link::Unavailable(Message::WaitingUsbFunctions),
                state => Link::Unavailable(state.label()),
            };
        }
        if switching {
            return Link::Unavailable(Message::WaitingUsbReenumeration);
        }
        let since = *self.missing_since.get_or_insert(now);
        if now.duration_since(since) >= grace {
            Link::Ended
        } else {
            Link::Unavailable(Message::ConfirmingUsbDisconnect)
        }
    }
}

#[derive(Default)]
pub struct Backoff {
    attempts: u32,
    next: Option<Instant>,
}

impl Backoff {
    pub fn ready(&self, now: Instant) -> bool {
        self.next.is_none_or(|next| now >= next)
    }

    pub fn fail(&mut self, now: Instant) -> Duration {
        let seconds = (1_u64 << self.attempts.min(6)).min(60);
        let delay = Duration::from_secs(seconds);
        self.attempts = self.attempts.saturating_add(1);
        self.next = Some(now + delay);
        delay
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

pub struct Mirror {
    pub wanted: bool,
    keyboard: ScrcpyKeyboard,
    restart: bool,
    retry: Backoff,
    child: Option<(ManagedChild, Instant)>,
    status: Text,
}

impl Mirror {
    pub fn new(wanted: bool, keyboard: ScrcpyKeyboard) -> Self {
        Self {
            wanted,
            keyboard,
            restart: false,
            retry: Backoff::default(),
            child: None,
            status: Text::default(),
        }
    }

    pub fn restart(&mut self) {
        self.wanted = true;
        self.rebind();
    }

    pub fn rebind(&mut self) {
        self.restart = true;
        self.retry.reset();
    }

    pub fn status(&self) -> &Text {
        &self.status
    }

    pub fn running_since(&self) -> Option<Instant> {
        if !self.wanted || self.restart {
            return None;
        }
        self.child.as_ref().map(|(_, since)| *since)
    }

    pub fn tick(
        &mut self,
        device: Option<&Device>,
        scrcpy: &Path,
        adb: &Path,
        log: &File,
        now: Instant,
    ) {
        if !self.wanted || self.restart {
            if let Err(error) = self.stop() {
                self.status = DeviceMessage::ScrcpyStopFailed.with(error);
                return;
            }
            self.restart = false;
            self.status = if self.wanted {
                DeviceMessage::WaitingForAdb.into()
            } else {
                Message::Off.into()
            };
        }
        if let Some((child, since)) = &mut self.child {
            match child.try_wait() {
                Ok(None) => {
                    if now.saturating_duration_since(*since) >= Duration::from_secs(30) {
                        self.retry.reset();
                    }
                    return;
                }
                Ok(Some(exit)) => {
                    self.child = None;
                    if device.is_some() {
                        self.failure(now, DeviceMessage::ScrcpyExited.with(exit));
                    } else {
                        self.status = DeviceMessage::ScrcpyExitedWaitingUsb.with(exit);
                    }
                }
                Err(error) => {
                    self.status = DeviceMessage::ScrcpyStatusFailed.with(error);
                    return;
                }
            }
        }
        if !self.wanted || !self.retry.ready(now) {
            return;
        }
        let Some(device) = device else {
            if self.status.is_empty() {
                self.status = DeviceMessage::WaitingForAdb.into();
            }
            return;
        };
        match spawn_mirror(device, scrcpy, adb, self.keyboard, log) {
            Ok(child) => {
                self.status = DeviceMessage::ScrcpyRunning.with(child.id());
                self.child = Some((child, now));
            }
            Err(error) => self.failure(
                now,
                DeviceMessage::ScrcpyStartFailed
                    .with(scrcpy.display())
                    .with(error),
            ),
        }
    }

    fn failure(&mut self, now: Instant, message: Text) {
        let delay = self.retry.fail(now);
        self.status = DeviceMessage::ScrcpyRetry
            .with_text(message)
            .with(delay.as_secs());
    }

    pub fn stop(&mut self) -> io::Result<()> {
        if let Some((child, _)) = &mut self.child {
            child.stop()?;
        }
        self.child = None;
        Ok(())
    }
}

fn spawn_mirror(
    device: &Device,
    scrcpy: &Path,
    adb: &Path,
    keyboard: ScrcpyKeyboard,
    log: &File,
) -> io::Result<ManagedChild> {
    let launch = |program: &Path| {
        ManagedChild::spawn(
            mirror_command(device, program, adb, keyboard)
                .stdout(Stdio::from(log.try_clone()?))
                .stderr(Stdio::from(log.try_clone()?)),
        )
    };
    let result = launch(scrcpy);
    // A long-running tray can predate the user's PATH update.
    #[cfg(windows)]
    if let Err(error) = &result
        && error.kind() == io::ErrorKind::NotFound
        && let Some(program) = windows::find_scrcpy(scrcpy)
    {
        return launch(&program);
    }
    result
}

fn mirror_command(device: &Device, scrcpy: &Path, adb: &Path, keyboard: ScrcpyKeyboard) -> Command {
    let mut command = quiet_command(scrcpy);
    command.args(["--serial", &device.serial]).env("ADB", adb);
    if keyboard == ScrcpyKeyboard::Uhid {
        command.arg("--keyboard=uhid");
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: u64, state: State) -> Device {
        Device {
            serial: "phone".into(),
            usb: true,
            id,
            state,
            ..Device::default()
        }
    }

    #[test]
    fn builds_scrcpy_command_with_the_configured_keyboard() {
        use crate::config::Config;

        let phone = device(7, State::Online);
        for (settings, expected) in [
            ("", &["--serial", "phone"][..]),
            (
                "scrcpy_keyboard = 'uhid'",
                &["--serial", "phone", "--keyboard=uhid"][..],
            ),
        ] {
            let config: Config = toml::from_str(settings).unwrap();
            let command = mirror_command(
                &phone,
                Path::new("scrcpy"),
                Path::new("adb"),
                config.scrcpy_keyboard,
            );
            let args: Vec<_> = command
                .get_args()
                .map(|arg| arg.to_str().unwrap())
                .collect();
            assert_eq!(args, expected);
        }
    }

    #[test]
    fn query_error_breaks_consecutive_absence_and_offline_is_still_present() {
        let now = Instant::now();
        let grace = Duration::from_secs(2);
        let mut link = Connection::new(device(1, State::Online));
        assert!(matches!(
            link.observe(&[], now, grace),
            Link::Unavailable(_)
        ));
        link.invalidate_observation();
        let later = now + grace * 2;
        assert!(matches!(
            link.observe(&[], later, grace),
            Link::Unavailable(_)
        ));
        let offline = device(1, State::Offline);
        assert!(matches!(
            link.observe(&[offline], later + grace, grace),
            Link::Unavailable(_)
        ));
        assert!(matches!(
            link.observe(&[], later + grace * 2, grace),
            Link::Unavailable(_)
        ));
        assert_eq!(link.observe(&[], later + grace * 3, grace), Link::Ended);
    }

    #[test]
    fn raw_transport_replacement_is_new_except_during_managed_reenumeration() {
        let now = Instant::now();
        let grace = Duration::from_secs(1);
        let mut link = Connection::new(device(1, State::Online));
        let new = device(2, State::Online);
        assert_eq!(
            link.observe(std::slice::from_ref(&new), now, grace),
            Link::Ended
        );
        link.begin_usb_switch(now);
        assert!(matches!(
            link.observe(&[], now + grace * 3, grace),
            Link::Unavailable(_)
        ));
        assert_eq!(link.observe(&[new], now + grace * 4, grace), Link::Online);
        assert_eq!(link.device.id, 2);
        link.end_usb_switch();
        assert_eq!(
            link.observe(&[device(3, State::Online)], now + grace * 5, grace),
            Link::Ended
        );
    }
}
