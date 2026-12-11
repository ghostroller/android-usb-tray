use crate::adb::{COMPANION_PACKAGE as PACKAGE, install_companion};
use crate::i18n::{Text, network::NetworkMessage as Msg};
use crate::session::Backoff;
use relaylib::{IpMode, RelayConfig, RelayHandle, start_relay};
use std::fmt;
use std::io;
use std::net::{Ipv6Addr, SocketAddrV6, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const RECEIVER: &str = "io.github.ghostroller.androidusbtray.vpn/.ControlReceiver";
const ACTIVITY: &str = "io.github.ghostroller.androidusbtray.vpn/.ConsentActivity";
const CONTROL_ACTION: &str = "io.github.ghostroller.androidusbtray.vpn.CONTROL";
const START_ACTION: &str = "io.github.ghostroller.androidusbtray.vpn.START";
const INITIAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(25);
const CONSENT_TIMEOUT: Duration = Duration::from_secs(120);
const VPN_LOSS_TIMEOUT: Duration = Duration::from_secs(5);
const HOST_IPV6_PROBE_TIMEOUT: Duration = Duration::from_millis(750);
const HOST_IPV6_PROBE_ADDRESSES: [Ipv6Addr; 3] = [
    Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111),
    Ipv6Addr::new(0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888),
    Ipv6Addr::new(0x2400, 0x3200, 0, 0, 0, 0, 0, 1),
];

type AdbResult = Result<String, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReverseStatus {
    WaitingForVpn,
    Connecting,
    Connected,
    WaitingForAdb,
    RetryingRelay(Text),
}

pub(crate) struct StartError {
    pub message: Text,
    pub pending_cleanup: Option<Box<Reverse>>,
    pub needs_user_retry: bool,
}

#[derive(Debug)]
pub(crate) struct ReverseError {
    pub(super) message: Text,
    pub needs_user_retry: bool,
}

impl ReverseError {
    fn user_retry(message: impl Into<Text>) -> Self {
        Self {
            message: message.into(),
            needs_user_retry: true,
        }
    }
}

impl From<Text> for ReverseError {
    fn from(message: Text) -> Self {
        Self {
            message,
            needs_user_retry: false,
        }
    }
}

impl fmt::Display for ReverseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message.fmt(f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionIpMode {
    Ipv4Only,
    Ipv4Fallback(Msg),
    DualStack,
}

impl SessionIpMode {
    fn relay_mode(self) -> IpMode {
        match self {
            Self::DualStack => IpMode::DualStack,
            Self::Ipv4Only | Self::Ipv4Fallback(_) => IpMode::Ipv4Only,
        }
    }
}

pub(crate) struct Reverse {
    relay: Option<RelayHandle>,
    relay_port: u16,
    ip_mode: SessionIpMode,
    recovery: Option<RelayRecovery>,
    close_on_loss: bool,
    token: String,
    socket: String,
    mapping_may_exist: bool,
    vpn_may_exist: bool,
    last_state: Option<ReverseStatus>,
    state_since: Instant,
    ever_connected: bool,
}

struct RelayRecovery {
    since: Instant,
    reason: Text,
    retry: Backoff,
}

impl Reverse {
    pub(crate) fn start(
        adb: impl FnMut(&[&str]) -> AdbResult,
        apk: &Path,
        port: u16,
        close: bool,
        enable_ipv6: bool,
    ) -> Result<Self, StartError> {
        Self::start_with_probe(adb, apk, port, close, enable_ipv6, host_has_ipv6_egress)
    }

    fn start_with_probe(
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        apk: &Path,
        port: u16,
        close: bool,
        enable_ipv6: bool,
        ipv6_egress: impl FnOnce() -> bool,
    ) -> Result<Self, StartError> {
        let token = session_token();
        let mut session = Self {
            relay: None,
            relay_port: port,
            ip_mode: SessionIpMode::Ipv4Only,
            recovery: None,
            close_on_loss: close,
            socket: format!("localabstract:android_usb_tray_{token}"),
            token,
            mapping_may_exist: false,
            vpn_may_exist: false,
            last_state: None,
            state_since: Instant::now(),
            ever_connected: false,
        };
        if let Err(error) = session.start_resources(&mut adb, apk, enable_ipv6, ipv6_egress) {
            let mut message = error.message;
            let pending_cleanup = match session.stop(&mut adb, true) {
                Ok(()) => None,
                Err(err) => {
                    message = Msg::PairOfErrors.with_text(message).with_text(err);
                    Some(Box::new(session))
                }
            };
            return Err(StartError {
                message,
                pending_cleanup,
                needs_user_retry: error.needs_user_retry,
            });
        }
        Ok(session)
    }

    fn start_resources(
        &mut self,
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        apk: &Path,
        enable_ipv6: bool,
        ipv6_egress: impl FnOnce() -> bool,
    ) -> Result<(), ReverseError> {
        if !enable_ipv6 {
            self.start_relay(false)?;
        }
        ensure_client(&mut adb, apk)?;
        if enable_ipv6 {
            self.ip_mode = select_ipv6_mode(&mut adb, ipv6_egress);
            self.start_relay(true)?;
        }
        self.mapping_may_exist = true;
        let destination = format!("tcp:{}", self.relay_port);
        adb(&["reverse", "--no-rebind", &self.socket, &destination])
            .map_err(|err| Msg::AdbReverseMappingFailed.with(err))?;

        self.vpn_may_exist = true;
        prepare_vpn(&mut adb, &self.token, self.close_on_loss, self.ip_mode)?;
        let start_output = adb(&[
            "shell",
            "am",
            "start",
            "--user",
            "current",
            "-a",
            START_ACTION,
            "-n",
            ACTIVITY,
            "--es",
            "token",
            &self.token,
        ])
        .map_err(|err| Msg::CannotLaunchVpnConsent.with(err))?;
        if !start_output
            .lines()
            .any(|line| line.starts_with("Starting:"))
            || start_output.lines().any(|line| line.starts_with("Error"))
        {
            return Err(Msg::CannotLaunchVpnConsent.with(start_output).into());
        }
        self.state_since = Instant::now();
        Ok(())
    }

    pub(crate) fn ip_mode_status(&self) -> Msg {
        match self.ip_mode {
            SessionIpMode::Ipv4Only => Msg::Ipv4,
            SessionIpMode::Ipv4Fallback(reason) => reason,
            SessionIpMode::DualStack => Msg::DualStack,
        }
    }

    fn start_relay(&mut self, allow_startup_fallback: bool) -> Result<(), Text> {
        let port = self.relay_port;
        let config = RelayConfig::new(port).with_ip_mode(self.ip_mode.relay_mode());
        let result = match start_relay(config) {
            Err(error)
                if allow_startup_fallback
                    && self.ip_mode == SessionIpMode::DualStack
                    && error.kind() == io::ErrorKind::Unsupported =>
            {
                self.ip_mode = SessionIpMode::Ipv4Fallback(Msg::Ipv4FallbackNoSockets);
                start_relay(RelayConfig::new(port))
            }
            result => result,
        };
        let relay = result.map_err(|error| Msg::StartRelayFailed.with(port).with(error))?;
        self.relay_port = relay.local_addr().port();
        self.relay = Some(relay);
        Ok(())
    }

    pub(crate) fn poll(
        &mut self,
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        online: bool,
    ) -> Result<ReverseStatus, ReverseError> {
        self.observe_relay();
        if !online {
            return Ok(ReverseStatus::WaitingForAdb);
        }
        let result = control(&mut adb, "status", &self.token, false)?;
        let status = match result.state.as_str() {
            "consent" => ReverseStatus::WaitingForVpn,
            "prepared" | "connecting" | "disconnected" => ReverseStatus::Connecting,
            "connected" => {
                self.ever_connected = true;
                ReverseStatus::Connected
            }
            "denied" => return Err(ReverseError::user_retry(Msg::VpnConsentDenied)),
            "initial_timeout" => {
                return Err(Text::from(Msg::VpnHandshakeTimedOut).into());
            }
            "lost" => return Err(Text::from(Msg::VpnClosedAfterTunnelLost).into()),
            "failed" => return Err(Text::from(Msg::AndroidVpnFailed).into()),
            "revoked" => return Err(ReverseError::user_retry(Msg::VpnConsentRevoked)),
            other => {
                return Err(Msg::VpnNoLongerActive.with(other).into());
            }
        };
        if self.last_state.as_ref() != Some(&status) {
            self.last_state = Some(status.clone());
            self.state_since = Instant::now();
        }
        let elapsed = self.state_since.elapsed();
        if status == ReverseStatus::WaitingForVpn && elapsed >= CONSENT_TIMEOUT {
            return Err(ReverseError::user_retry(Msg::VpnConsentTimedOut));
        }
        if status == ReverseStatus::Connecting
            && !self.ever_connected
            && elapsed >= INITIAL_CONNECT_TIMEOUT
        {
            return Err(Text::from(Msg::VpnHandshakeTimedOut).into());
        }
        if self.relay.is_none() {
            let reason = self.recover_relay()?;
            if status != ReverseStatus::WaitingForVpn {
                return Ok(ReverseStatus::RetryingRelay(reason));
            }
        } else if status == ReverseStatus::Connected {
            self.recovery = None;
        }
        Ok(status)
    }

    fn observe_relay(&mut self) {
        if let Some(relay) = self.relay.take_if(|relay| relay.is_finished()) {
            let reason = match relay.wait() {
                Ok(()) => Msg::RelayUnexpectedExit.into(),
                Err(error) => Msg::RelayExited.with(error),
            };
            let now = Instant::now();
            let recovery = self.recovery.get_or_insert_with(|| RelayRecovery {
                since: now,
                reason: Text::default(),
                retry: Backoff::default(),
            });
            recovery.since = now;
            recovery.reason = reason;
            recovery.retry.fail(now);
        }
    }

    fn recover_relay(&mut self) -> Result<Text, ReverseError> {
        let recovery = self
            .recovery
            .as_ref()
            .ok_or_else(|| Text::from(Msg::RelayStopped))?;
        if self.close_on_loss && self.ever_connected {
            if recovery.since.elapsed() >= VPN_LOSS_TIMEOUT {
                return Err(Msg::AndroidVpnCloseTimedOut
                    .with_text(recovery.reason.clone())
                    .into());
            }
            return Ok(Msg::WaitingForAndroidVpnClose.with_text(recovery.reason.clone()));
        }
        let reason = recovery.reason.clone();
        if recovery.retry.ready(Instant::now()) {
            match self.start_relay(false) {
                Ok(()) => return Ok(Msg::RelayRestarted.into()),
                Err(error) => {
                    self.stop_relay()?;
                    if let Some(recovery) = self.recovery.as_mut() {
                        recovery.reason = error.clone();
                        recovery.retry.fail(Instant::now());
                    }
                    return Ok(error);
                }
            }
        }
        Ok(reason)
    }

    pub(crate) fn update_policy(
        &mut self,
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        close: bool,
    ) -> Result<(), Text> {
        let result = control(&mut adb, "policy", &self.token, close)?;
        if result.close == close && result.state == "applied" {
            self.close_on_loss = close;
            Ok(())
        } else {
            Err(Msg::AndroidVpnPolicyNotApplied.with(result.state))
        }
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    pub(crate) fn stop_retained(
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        token: &str,
    ) -> Result<(), Text> {
        let result = control(&mut adb, "stop", token, false)?;
        match result.state.as_str() {
            "stopped" | "stale" => Ok(()),
            other => Err(Msg::AndroidVpnCleanupUnconfirmed.with(other)),
        }
    }

    pub(crate) fn stop(
        &mut self,
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        online: bool,
    ) -> Result<(), Text> {
        let mut errors = Vec::new();
        if self.vpn_may_exist {
            if online {
                match Self::stop_retained(&mut adb, &self.token) {
                    Ok(()) => self.vpn_may_exist = false,
                    Err(err) => errors.push(err),
                }
            } else {
                self.vpn_may_exist = false;
            }
        }
        if self.mapping_may_exist {
            if online {
                let destination = format!("tcp:{}", self.relay_port);
                match remove_mapping(&mut adb, &self.socket, &destination) {
                    Ok(()) => self.mapping_may_exist = false,
                    Err(err) => errors.push(err),
                }
            } else {
                self.mapping_may_exist = false;
            }
        }
        if let Err(error) = self.stop_relay() {
            errors.push(error);
        }
        match errors
            .into_iter()
            .reduce(|first, next| Msg::PairOfErrors.with_text(first).with_text(next))
        {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn stop_relay(&mut self) -> Result<(), Text> {
        let Some(relay) = self.relay.as_ref() else {
            return Ok(());
        };
        relay
            .request_stop()
            .map_err(|error| Msg::StopRelayFailed.with(error))?;
        self.relay
            .take()
            .expect("relay handle was present")
            .wait()
            .map_err(|error| Msg::RelayExitError.with(error))
    }
}

fn select_ipv6_mode(
    mut adb: impl FnMut(&[&str]) -> AdbResult,
    ipv6_egress: impl FnOnce() -> bool,
) -> SessionIpMode {
    if !control(&mut adb, "capabilities", "0", false)
        .is_ok_and(|ack| ack.state == "ipv6" && !ack.close)
    {
        return SessionIpMode::Ipv4Fallback(Msg::Ipv4FallbackNoSupport);
    }
    if !ipv6_egress() {
        return SessionIpMode::Ipv4Fallback(Msg::Ipv4FallbackProbeFailed);
    }
    SessionIpMode::DualStack
}

fn host_has_ipv6_egress() -> bool {
    HOST_IPV6_PROBE_ADDRESSES.into_iter().any(|address| {
        let endpoint = SocketAddrV6::new(address, 443, 0, 0).into();
        TcpStream::connect_timeout(&endpoint, HOST_IPV6_PROBE_TIMEOUT).is_ok()
    })
}

fn prepare_vpn(
    adb: impl FnMut(&[&str]) -> AdbResult,
    token: &str,
    close: bool,
    mode: SessionIpMode,
) -> Result<(), ReverseError> {
    let (state, extras): (&str, &[&str]) = match mode {
        SessionIpMode::DualStack => ("prepared_ipv6", &["--ez", "ipv6", "true"]),
        SessionIpMode::Ipv4Only | SessionIpMode::Ipv4Fallback(_) => ("prepared", &[]),
    };
    let result = control_with_extras(adb, "prepare", token, close, extras)?;
    if result.state == state && result.close == close {
        Ok(())
    } else {
        Err(Msg::AndroidVpnSetupUnconfirmed
            .with(state)
            .with(result.state)
            .into())
    }
}

fn session_token() -> String {
    static PREVIOUS: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let counter = PREVIOUS.fetch_add(1, Ordering::Relaxed);
    format!("{now:032x}{:08x}{counter:016x}", std::process::id())
}

fn ensure_client(
    mut adb: impl FnMut(&[&str]) -> AdbResult,
    apk: &Path,
) -> Result<(), ReverseError> {
    let no_reply = match control(&mut adb, "hello", "0", false) {
        Ok(ack) if ack.state == "protocol1" => return Ok(()),
        Ok(ack) => {
            return Err(ReverseError::user_retry(
                Msg::IncompatibleAndroidVpnApk.with(ack.state),
            ));
        }
        Err(error) => error,
    };
    let packages = adb(&[
        "shell", "pm", "list", "packages", "--user", "current", PACKAGE,
    ])
    .map_err(|error| Msg::QueryAndroidVpnApkFailed.with(error))?;
    let package = format!("package:{PACKAGE}");
    if packages.lines().any(|line| line.trim() == package) {
        // Launch without a session so a cached APK can respond without opening a VPN.
        adb(&[
            "shell", "am", "start", "-W", "--user", "current", "-n", ACTIVITY,
        ])
        .map_err(|error| Msg::OpenAndroidVpnApkFailed.with(error).with_text(no_reply))?;
    } else {
        install_companion(&mut adb, apk).map_err(ReverseError::user_retry)?;
    }
    let response = control(&mut adb, "hello", "0", false)?;
    if response.state == "protocol1" {
        Ok(())
    } else {
        Err(ReverseError::user_retry(
            Msg::IncompatibleAndroidVpnApk.with(response.state),
        ))
    }
}

fn remove_mapping(
    mut adb: impl FnMut(&[&str]) -> AdbResult,
    socket: &str,
    destination: &str,
) -> Result<(), Text> {
    let mappings =
        adb(&["reverse", "--list"]).map_err(|err| Msg::QueryReverseForCleanupFailed.with(err))?;
    let owns_mapping = mappings.lines().any(|line| {
        let mut fields = line.split_whitespace().rev();
        fields.next() == Some(destination) && fields.next() == Some(socket)
    });
    if owns_mapping {
        adb(&["reverse", "--remove", socket])
            .map_err(|err| Msg::RemoveReverseMappingFailed.with(err))?;
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct Acknowledgement {
    state: String,
    close: bool,
}

fn control(
    adb: impl FnMut(&[&str]) -> AdbResult,
    operation: &str,
    token: &str,
    close: bool,
) -> Result<Acknowledgement, Text> {
    control_with_extras(adb, operation, token, close, &[])
}

fn control_with_extras(
    mut adb: impl FnMut(&[&str]) -> AdbResult,
    operation: &str,
    token: &str,
    close: bool,
    extras: &[&str],
) -> Result<Acknowledgement, Text> {
    let mut args = vec![
        "shell",
        "am",
        "broadcast",
        // HyperOS can defer ordinary broadcasts when the VPN app is cached.
        "--receiver-foreground",
        "--user",
        "current",
        "--include-stopped-packages",
        "-a",
        CONTROL_ACTION,
        "-n",
        RECEIVER,
        "--es",
        "operation",
        operation,
        "--es",
        "token",
        token,
        "--ez",
        "close",
        if close { "true" } else { "false" },
    ];
    args.extend_from_slice(extras);
    let output = adb(&args).map_err(|err| Msg::VpnControlFailed.with(operation).with(err))?;
    parse_ack(&output, token).ok_or_else(|| {
        Msg::NoVpnControlAcknowledgement
            .with(operation)
            .with(output)
    })
}

fn parse_ack(output: &str, token: &str) -> Option<Acknowledgement> {
    let payload = output.lines().find_map(|line| {
        let line = line.strip_prefix("Broadcast completed: result=-1, data=\"")?;
        let end = line.find('"')?;
        Some(&line[..end])
    })?;
    let mut fields = payload.split('|');
    if fields.next()? != "usb-tray-v1" || fields.next()? != token {
        return None;
    }
    let state = fields.next()?.to_owned();
    let close = match fields.next()? {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    fields
        .next()
        .is_none()
        .then_some(Acknowledgement { state, close })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Read};
    use std::net::{Ipv4Addr, TcpListener};

    #[test]
    fn occupied_relay_port_does_not_contact_android() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let Err(error) = Reverse::start(
            |_| panic!("ADB must stay idle until the relay owns its port"),
            Path::new("unused-apk"),
            port,
            true,
            false,
        ) else {
            panic!("an occupied relay port must prevent reverse sharing");
        };
        assert!(error.message.to_string().contains(&format!("port {port}")));
        assert!(error.pending_cleanup.is_none());
    }

    #[test]
    fn maps_the_ready_embedded_relay_and_releases_its_port_on_disconnect() {
        let mut tunnel = None;
        let mut mapped_port = None;
        let mut session = Reverse::start_with_probe(
            |args| match args {
                ["shell", "am", "broadcast", ..] if args.contains(&"hello") => {
                    Ok("Broadcast completed: result=-1, data=\"usb-tray-v1|0|protocol1|0\"".into())
                }
                ["reverse", "--no-rebind", _, destination] => {
                    let port = destination
                        .strip_prefix("tcp:")
                        .unwrap()
                        .parse::<u16>()
                        .unwrap();
                    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut client_id = [0xff; 4];
                    stream.read_exact(&mut client_id).unwrap();
                    assert_eq!(client_id, [0; 4]);
                    tunnel = Some(stream);
                    mapped_port = Some(port);
                    Ok(String::new())
                }
                ["shell", "am", "broadcast", ..] if args.contains(&"prepare") => {
                    assert!(!args.contains(&"ipv6"));
                    let token = args
                        .windows(3)
                        .find_map(|part| match part {
                            ["--es", "token", token] => Some(*token),
                            _ => None,
                        })
                        .unwrap();
                    Ok(format!(
                        "Broadcast completed: result=-1, data=\"usb-tray-v1|{token}|prepared|1\""
                    ))
                }
                ["shell", "am", "start", ..] => Ok("Starting: Intent".into()),
                _ => panic!("unexpected ADB operation {args:?}"),
            },
            Path::new("unused-apk"),
            0,
            true,
            false,
            || panic!("IPv4 mode must not probe public IPv6"),
        )
        .unwrap_or_else(|error| panic!("{}", error.message));

        assert_eq!(session.ip_mode_status(), Msg::Ipv4);
        session
            .stop(|_| panic!("device is offline"), false)
            .unwrap();
        match tunnel.unwrap().read(&mut [0; 1]) {
            Ok(0) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                ) => {}
            result => panic!("relay did not close the tunnel {result:?}"),
        }
        let replacement = start_relay(RelayConfig::new(mapped_port.unwrap())).unwrap();
        replacement.request_stop().unwrap();
        replacement.wait().unwrap();
    }

    #[test]
    fn legacy_apk_skips_ipv6_probe() {
        let mode = select_ipv6_mode(
            |args| {
                assert!(args.contains(&"capabilities"));
                Ok("Broadcast completed: result=0".into())
            },
            || panic!("legacy APK must not trigger a public IPv6 probe"),
        );
        assert_eq!(
            mode,
            SessionIpMode::Ipv4Fallback(Msg::Ipv4FallbackNoSupport)
        );
    }

    #[test]
    fn ipv6_capable_apk_still_requires_host_egress() {
        let capability = |args: &[&str]| {
            assert!(args.contains(&"capabilities"));
            assert!(!args.contains(&"ipv6"));
            Ok("Broadcast completed: result=-1, data=\"usb-tray-v1|0|ipv6|0\"".into())
        };
        assert_eq!(
            select_ipv6_mode(capability, || false),
            SessionIpMode::Ipv4Fallback(Msg::Ipv4FallbackProbeFailed)
        );
        assert_eq!(
            select_ipv6_mode(capability, || true),
            SessionIpMode::DualStack
        );
    }

    #[test]
    fn dual_stack_prepare_requires_explicit_ipv6_acknowledgement() {
        let prepare = |state| {
            move |args: &[&str]| {
                assert!(args.contains(&"prepare"));
                assert!(args.ends_with(&["--ez", "ipv6", "true"]));
                Ok(format!(
                    "Broadcast completed: result=-1, data=\"usb-tray-v1|session|{state}|1\""
                ))
            }
        };
        assert!(
            prepare_vpn(
                prepare("prepared"),
                "session",
                true,
                SessionIpMode::DualStack
            )
            .is_err()
        );
        assert!(
            prepare_vpn(
                prepare("prepared_ipv6"),
                "session",
                true,
                SessionIpMode::DualStack
            )
            .is_ok()
        );
    }

    #[test]
    fn only_accepts_ordered_ack_for_current_session() {
        let output = "Broadcasting: Intent\r\nBroadcast completed: result=-1, data=\"usb-tray-v1|abc|applied|1\"\r\n";
        assert_eq!(
            parse_ack(output, "abc"),
            Some(Acknowledgement {
                state: "applied".into(),
                close: true
            })
        );
        assert_eq!(parse_ack(output, "new-session"), None);
        assert_eq!(
            parse_ack(&output.replace("result=-1", "result=0"), "abc"),
            None
        );
    }

    #[test]
    fn unresponsive_installed_client_is_retried_without_installing() {
        let error = ensure_client(
            |args| match args {
                ["shell", "am", "broadcast", ..] => {
                    assert!(args.contains(&"--receiver-foreground"));
                    Ok("Broadcast completed: result=0".into())
                }
                [
                    "shell",
                    "pm",
                    "list",
                    "packages",
                    "--user",
                    "current",
                    PACKAGE,
                ] => Ok(format!("package:{PACKAGE}\r\n")),
                [
                    "shell",
                    "am",
                    "start",
                    "-W",
                    "--user",
                    "current",
                    "-n",
                    ACTIVITY,
                ] => Ok("Status: ok".into()),
                _ => panic!("installed APK should not be reinstalled: {args:?}"),
            },
            Path::new("existing.apk"),
        )
        .unwrap_err();
        assert!(!error.needs_user_retry);
        assert!(
            error
                .to_string()
                .contains("Android VPN hello returned no matching acknowledgement")
        );
    }

    #[test]
    fn cleanup_preserves_other_reverse_mappings() {
        let mut commands = Vec::new();
        remove_mapping(
            |args| {
                commands.push(args.join(" "));
                Ok(
                    "UsbFfs localabstract:other tcp:31416\nUsbFfs localabstract:own tcp:1234\n"
                        .into(),
                )
            },
            "localabstract:own",
            "tcp:31416",
        )
        .unwrap();
        assert_eq!(commands, ["reverse --list"]);
    }
}
