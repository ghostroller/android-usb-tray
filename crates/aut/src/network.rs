mod forward;
mod reverse;

use std::path::Path;
use std::time::Instant;

use crate::adb::Adb;
use crate::config::{Config, SharingMode};
use crate::i18n::{Text, network::NetworkMessage as Msg};
use crate::session::{Backoff, Connection};

use forward::ForwardSession;
use reverse::{Reverse, ReverseStatus};

enum Active {
    Reverse(Reverse),
    Forward(ForwardSession),
}

impl Active {
    fn mode(&self) -> SharingMode {
        match self {
            Self::Reverse(_) => SharingMode::ComputerToPhone,
            Self::Forward(_) => SharingMode::PhoneToComputer,
        }
    }
}

pub struct Sharing {
    wanted: SharingMode,
    active: Option<Active>,
    failed: bool,
    awaiting_user: bool,
    retry: Backoff,
    policy_retry: Backoff,
    applied_policy: Option<bool>,
    status: Text,
}

impl Sharing {
    pub fn new(wanted: SharingMode) -> Self {
        Self {
            wanted,
            active: None,
            failed: false,
            awaiting_user: false,
            retry: Backoff::default(),
            policy_retry: Backoff::default(),
            applied_policy: None,
            status: if wanted == SharingMode::Off {
                SharingMode::Off.label().into()
            } else {
                Msg::WaitingToStart.with_text(wanted.label())
            },
        }
    }

    pub fn request(&mut self, mode: SharingMode) {
        self.wanted = mode;
        self.awaiting_user = false;
        self.retry.reset();
        if self.active.is_none() {
            self.status = if mode == SharingMode::Off {
                SharingMode::Off.label().into()
            } else {
                Msg::Requested.with_text(mode.label())
            };
        }
    }

    pub fn status(&self) -> &Text {
        &self.status
    }

    pub fn pauses_mirror(&self) -> bool {
        matches!(&self.active, Some(Active::Forward(session)) if session.restore_started().is_some() || session.switching())
    }

    pub fn is_off(&self) -> bool {
        self.active.is_none()
    }

    pub fn retire(&mut self) {
        if self.wanted != SharingMode::Off {
            self.request(SharingMode::Off);
        }
    }

    pub fn tick(
        &mut self,
        connection: &mut Connection,
        online: bool,
        adb: &Adb,
        config: &Config,
        path: &Path,
        retained: &mut Option<String>,
    ) {
        let now = Instant::now();
        let device = connection.device.clone();
        let target = |args: &[&str]| adb.target(&device, args);
        if let Some(active) = self.active.as_mut() {
            if self.failed || active.mode() != self.wanted {
                if !online {
                    self.status = Msg::WaitForUsbCleanup.into();
                } else if self.retry.ready(now) {
                    match stop(active, target, connection) {
                        Ok(true) => {
                            if self.failed {
                                self.status = Msg::ResourcesReleased
                                    .with_text(std::mem::take(&mut self.status));
                                self.retry.fail(Instant::now());
                            } else {
                                self.status = Msg::PreviousSharingStopped.into();
                            }
                            self.active = None;
                            self.failed = false;
                            self.applied_policy = None;
                        }
                        Ok(false) => self.status = Msg::RestoringUsbFunctions.into(),
                        Err(error) => {
                            self.retry.fail(Instant::now());
                            self.status = Msg::SharingCleanupPending.with_text(error);
                        }
                    }
                }
                return;
            }
            match active {
                Active::Forward(forward) => {
                    self.status = forward.poll(target, online).into();
                    if online && !forward.switching() {
                        connection.end_usb_switch();
                    }
                }
                Active::Reverse(reverse) => {
                    let policy = config.close_vpn_on_disconnect;
                    let policy_error = if online && self.applied_policy != Some(policy) {
                        if self.policy_retry.ready(now) {
                            match reverse.update_policy(target, policy) {
                                Ok(()) => {
                                    self.applied_policy = Some(policy);
                                    self.policy_retry.reset();
                                    None
                                }
                                Err(error) => {
                                    self.policy_retry.fail(Instant::now());
                                    Some(error)
                                }
                            }
                        } else {
                            Some(Text::from(Msg::WaitingToRetry))
                        }
                    } else {
                        None
                    };
                    let mut status: Text = match reverse.poll(target, online) {
                        Ok(ReverseStatus::WaitingForVpn) => Msg::AcceptVpnConsent.into(),
                        Ok(ReverseStatus::Connecting) => Msg::WaitingForGnirehtetTunnel.into(),
                        Ok(ReverseStatus::Connected) => Msg::ComputerNetworkThroughVpn.into(),
                        Ok(ReverseStatus::WaitingForAdb) => Msg::VpnRelayWaitingForAdb.into(),
                        Ok(ReverseStatus::RetryingRelay(detail)) => {
                            Msg::RelayRecovery.with_text(detail)
                        }
                        Err(error) => {
                            self.failed = true;
                            self.awaiting_user = error.needs_user_retry;
                            Msg::VpnSharingFailed.with_text(error.message)
                        }
                    };
                    if !self.failed {
                        status = status.joined(reverse.ip_mode_status());
                    }
                    if let Some(error) = policy_error {
                        status = status.joined(Msg::VpnPolicyUnconfirmed.with_text(error));
                    }
                    self.status = status;
                }
            }
            return;
        }

        if !online || self.awaiting_user || !self.retry.ready(now) {
            return;
        }
        if let Some(token) = retained
            && self.wanted != SharingMode::ComputerToPhone
        {
            if let Err(error) = Reverse::stop_retained(target, token) {
                self.retry.fail(Instant::now());
                self.status = Msg::PreviousVpnCleanupFailed.with_text(error);
                return;
            }
            *retained = None;
        }
        match self.wanted {
            SharingMode::Off => self.status = SharingMode::Off.label().into(),
            SharingMode::ComputerToPhone => {
                let apk = path.with_file_name(&config.apk_path);
                match Reverse::start(
                    target,
                    &apk,
                    config.relay_port,
                    config.close_vpn_on_disconnect,
                    config.enable_ipv6,
                ) {
                    Ok(reverse) => {
                        self.status = Text::from(Msg::VpnStarted).joined(reverse.ip_mode_status());
                        self.active = Some(Active::Reverse(reverse));
                        *retained = None;
                        self.applied_policy = Some(config.close_vpn_on_disconnect);
                        self.policy_retry.reset();
                        self.retry.reset();
                    }
                    Err(error) => {
                        self.retry.fail(Instant::now());
                        self.failed = error.pending_cleanup.is_some();
                        self.awaiting_user = error.needs_user_retry;
                        self.active = error
                            .pending_cleanup
                            .map(|session| Active::Reverse(*session));
                        self.status = Msg::VpnSharingFailed.with_text(error.message);
                    }
                }
            }
            SharingMode::PhoneToComputer => match ForwardSession::start(target) {
                Ok(forward) => {
                    connection.begin_usb_switch(Instant::now());
                    self.active = Some(Active::Forward(forward));
                    self.retry.reset();
                    self.status = Msg::RequestedUsbTethering.into();
                }
                Err(error) => {
                    self.retry.fail(Instant::now());
                    self.status = Msg::UsbTetheringStartFailed.with_text(error);
                }
            },
        }
    }

    pub fn release(
        &mut self,
        connection: &mut Connection,
        adb: &Adb,
        online: bool,
    ) -> Result<Option<String>, String> {
        let Some(active) = &mut self.active else {
            return Ok(None);
        };
        if online {
            let device = connection.device.clone();
            if stop(active, |args| adb.target(&device, args), connection)
                .map_err(|error| error.to_string())?
            {
                self.active = None;
                return Ok(None);
            }
            return Err("Waiting for Android to finish USB cleanup".into());
        }
        let retained = match active {
            Active::Reverse(reverse) => {
                reverse
                    .stop(|_| unreachable!("offline cleanup is local"), false)
                    .map_err(|error| error.to_string())?;
                Some(reverse.token().to_owned())
            }
            Active::Forward(_) => None,
        };
        self.active = None;
        Ok(retained)
    }
}

fn stop(
    active: &mut Active,
    target: impl FnMut(&[&str]) -> Result<String, String>,
    connection: &mut Connection,
) -> Result<bool, Text> {
    match active {
        Active::Reverse(reverse) => reverse.stop(target, true).map(|()| true),
        Active::Forward(forward) => {
            let restoring = forward.restore_started();
            let result = forward.stop(target);
            if let Some(started) = forward.restore_started()
                && restoring != Some(started)
            {
                connection.begin_usb_switch(started);
            }
            if matches!(result, Ok(true)) {
                connection.end_usb_switch();
            }
            result
        }
    }
}
