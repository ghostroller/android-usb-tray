use crate::process::{ManagedChild, quiet_command};
use crate::session::Backoff;
use std::fmt;
use std::io::{BufRead, BufReader};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PACKAGE: &str = "io.github.ghostroller.androidusbtray.vpn";
const RECEIVER: &str = "io.github.ghostroller.androidusbtray.vpn/.ControlReceiver";
const ACTIVITY: &str = "io.github.ghostroller.androidusbtray.vpn/.ConsentActivity";
const CONTROL_ACTION: &str = "io.github.ghostroller.androidusbtray.vpn.CONTROL";
const START_ACTION: &str = "io.github.ghostroller.androidusbtray.vpn.START";
const RELAY_READY_TIMEOUT: Duration = Duration::from_secs(4);
const INITIAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(25);
const CONSENT_TIMEOUT: Duration = Duration::from_secs(120);
const VPN_LOSS_TIMEOUT: Duration = Duration::from_secs(5);

type AdbResult = Result<String, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReverseStatus {
    WaitingForVpn,
    Connecting,
    Connected,
    WaitingForAdb,
    RetryingRelay(String),
}

pub(crate) struct StartError {
    pub message: String,
    pub pending_cleanup: Option<Box<Reverse>>,
    pub needs_user_retry: bool,
}

#[derive(Debug)]
pub(crate) struct ReverseError {
    message: String,
    pub needs_user_retry: bool,
}

impl ReverseError {
    fn user_retry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            needs_user_retry: true,
        }
    }
}

impl From<String> for ReverseError {
    fn from(message: String) -> Self {
        Self {
            message,
            needs_user_retry: false,
        }
    }
}

impl From<&str> for ReverseError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl fmt::Display for ReverseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.message.fmt(f)
    }
}

pub(crate) struct Reverse {
    relay: Option<ManagedChild>,
    relay_path: PathBuf,
    relay_port: u16,
    recovery: Option<RelayRecovery>,
    close_on_loss: bool,
    token: String,
    socket: String,
    destination: String,
    mapping_may_exist: bool,
    vpn_may_exist: bool,
    last_state: Option<ReverseStatus>,
    state_since: Instant,
    ever_connected: bool,
}

struct RelayRecovery {
    since: Instant,
    reason: String,
    retry: Backoff,
}

impl Reverse {
    pub(crate) fn start(
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        relay: &Path,
        apk: &Path,
        port: u16,
        close: bool,
    ) -> Result<Self, StartError> {
        let token = session_token();
        let mut session = Self {
            relay: None,
            relay_path: relay.to_owned(),
            relay_port: port,
            recovery: None,
            close_on_loss: close,
            socket: format!("localabstract:android_usb_tray_{token}"),
            token,
            destination: format!("tcp:{port}"),
            mapping_may_exist: false,
            vpn_may_exist: false,
            last_state: None,
            state_since: Instant::now(),
            ever_connected: false,
        };
        if let Err(error) = session.start_resources(&mut adb, apk) {
            let mut message = error.message;
            let pending_cleanup = match session.stop(&mut adb, true) {
                Ok(()) => None,
                Err(err) => {
                    message.push_str(&format!("; {err}"));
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
    ) -> Result<(), ReverseError> {
        self.start_relay()?;
        ensure_client(&mut adb, apk)?;
        self.mapping_may_exist = true;
        adb(&["reverse", "--no-rebind", &self.socket, &self.destination])
            .map_err(|err| format!("Cannot create ADB reverse mapping: {err}"))?;

        self.vpn_may_exist = true;
        let prepared = control(&mut adb, "prepare", &self.token, self.close_on_loss)?;
        if prepared.state != "prepared" || prepared.close != self.close_on_loss {
            return Err(format!("Android rejected the VPN policy: {}", prepared.state).into());
        }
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
        .map_err(|err| format!("Cannot launch Android VPN consent: {err}"))?;
        if !start_output
            .lines()
            .any(|line| line.starts_with("Starting:"))
            || start_output.lines().any(|line| line.starts_with("Error"))
        {
            return Err(format!("Cannot launch Android VPN consent: {start_output}").into());
        }
        self.state_since = Instant::now();
        Ok(())
    }

    fn start_relay(&mut self) -> Result<(), String> {
        let port = self.relay_port;
        let port_check = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .map_err(|err| format!("Cannot use relay port {port}: {err}"))?;
        drop(port_check);
        let mut process = ManagedChild::spawn(
            quiet_command(&self.relay_path)
                .args(["relay", "-p", &port.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null()),
        )
        .map_err(|err| {
            format!(
                "Cannot start gnirehtet relay at {}: {err}",
                self.relay_path.display()
            )
        })?;
        let stdout = process.take_stdout();
        self.relay = Some(process);
        let stdout = stdout.ok_or("Cannot read gnirehtet relay readiness")?;
        let (ready_sender, ready) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("gnirehtet-relay-output".into())
            .spawn(move || {
                let mut ready_sender = Some(ready_sender);
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if line.trim_end().ends_with("Relay server started")
                        && let Some(ready_sender) = ready_sender.take()
                    {
                        let _ = ready_sender.send(());
                    }
                }
            })
            .map_err(|err| format!("Cannot observe gnirehtet relay: {err}"))?;
        ready
            .recv_timeout(RELAY_READY_TIMEOUT)
            .map_err(|err| format!("Gnirehtet relay failed to listen on port {port} ({err})"))
    }

    pub(crate) fn poll(
        &mut self,
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        online: bool,
    ) -> Result<ReverseStatus, ReverseError> {
        self.observe_relay()?;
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
            "denied" => return Err(ReverseError::user_retry("Android VPN consent was denied")),
            "initial_timeout" => {
                return Err("Android VPN tunnel timed out before the first handshake".into());
            }
            "lost" => return Err("Android closed the VPN after the relay tunnel was lost".into()),
            "failed" => return Err("Android could not establish the VPN".into()),
            "revoked" => return Err(ReverseError::user_retry("Android revoked VPN permission")),
            other => {
                return Err(format!("Android VPN session is no longer active ({other})").into());
            }
        };
        if self.last_state.as_ref() != Some(&status) {
            self.last_state = Some(status.clone());
            self.state_since = Instant::now();
        }
        let elapsed = self.state_since.elapsed();
        if status == ReverseStatus::WaitingForVpn && elapsed >= CONSENT_TIMEOUT {
            return Err(ReverseError::user_retry("Android VPN consent timed out"));
        }
        if status == ReverseStatus::Connecting
            && !self.ever_connected
            && elapsed >= INITIAL_CONNECT_TIMEOUT
        {
            return Err("Android VPN tunnel timed out before the first handshake".into());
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

    fn observe_relay(&mut self) -> Result<(), ReverseError> {
        if let Some(relay) = self.relay.as_mut()
            && let Some(status) = relay
                .try_wait()
                .map_err(|err| format!("Cannot read gnirehtet relay status: {err}"))?
        {
            self.relay = None;
            let now = Instant::now();
            let recovery = self.recovery.get_or_insert_with(|| RelayRecovery {
                since: now,
                reason: String::new(),
                retry: Backoff::default(),
            });
            recovery.since = now;
            recovery.reason = format!("Relay exited ({status})");
            recovery.retry.fail(now);
        }
        Ok(())
    }

    fn recover_relay(&mut self) -> Result<String, ReverseError> {
        let recovery = self
            .recovery
            .as_ref()
            .ok_or("Gnirehtet relay has stopped")?;
        if self.close_on_loss && self.ever_connected {
            if recovery.since.elapsed() >= VPN_LOSS_TIMEOUT {
                return Err(format!(
                    "{}; waiting for Android to close the VPN timed out",
                    recovery.reason
                )
                .into());
            }
            return Ok(format!(
                "{}; waiting for Android to close the VPN",
                recovery.reason
            ));
        }
        let reason = recovery.reason.clone();
        if recovery.retry.ready(Instant::now()) {
            match self.start_relay() {
                Ok(()) => return Ok("Relay restarted; waiting for the Android tunnel".into()),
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
    ) -> Result<(), String> {
        let result = control(&mut adb, "policy", &self.token, close)?;
        if result.close == close && result.state == "applied" {
            self.close_on_loss = close;
            Ok(())
        } else {
            Err(format!(
                "Android did not apply VPN policy ({})",
                result.state
            ))
        }
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    pub(crate) fn stop_retained(
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        token: &str,
    ) -> Result<(), String> {
        let result = control(&mut adb, "stop", token, false)?;
        match result.state.as_str() {
            "stopped" | "stale" => Ok(()),
            other => Err(format!("Android VPN cleanup was not confirmed ({other})")),
        }
    }

    pub(crate) fn stop(
        &mut self,
        mut adb: impl FnMut(&[&str]) -> AdbResult,
        online: bool,
    ) -> Result<(), String> {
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
                match remove_mapping(&mut adb, &self.socket, &self.destination) {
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
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    fn stop_relay(&mut self) -> Result<(), String> {
        if let Some(relay) = self.relay.as_mut() {
            relay
                .stop()
                .map_err(|err| format!("Could not stop gnirehtet relay: {err}"))?;
            self.relay = None;
        }
        Ok(())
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
            return Err(ReverseError::user_retry(format!(
                "Incompatible Android VPN APK ({})",
                ack.state
            )));
        }
        Err(error) => error,
    };
    let packages = adb(&[
        "shell", "pm", "list", "packages", "--user", "current", PACKAGE,
    ])?;
    let package = format!("package:{PACKAGE}");
    if packages.lines().any(|line| line.trim() == package) {
        // Launch without a session so a cached APK can respond without opening a VPN.
        adb(&[
            "shell", "am", "start", "-W", "--user", "current", "-n", ACTIVITY,
        ])
        .map_err(|error| {
            format!(
                "Cannot open installed Android VPN APK: {error}. Initial control error: {no_reply}"
            )
        })?;
    } else {
        let path = apk.to_str().filter(|_| apk.is_file()).ok_or_else(|| {
            ReverseError::user_retry(format!(
                "Download the Android USB Tray VPN APK and configure its path ({})",
                apk.display()
            ))
        })?;
        adb(&["install", "-r", path])
            .map_err(|err| ReverseError::user_retry(format!("Cannot install VPN APK: {err}")))?;
    }
    let response = control(&mut adb, "hello", "0", false)?;
    if response.state == "protocol1" {
        Ok(())
    } else {
        Err(ReverseError::user_retry(format!(
            "Incompatible Android VPN APK ({})",
            response.state
        )))
    }
}

fn remove_mapping(
    mut adb: impl FnMut(&[&str]) -> AdbResult,
    socket: &str,
    destination: &str,
) -> Result<(), String> {
    let mappings = adb(&["reverse", "--list"])
        .map_err(|err| format!("Cannot query ADB reverse mapping for cleanup: {err}"))?;
    let owns_mapping = mappings.lines().any(|line| {
        let mut fields = line.split_whitespace().rev();
        fields.next() == Some(destination) && fields.next() == Some(socket)
    });
    if owns_mapping {
        adb(&["reverse", "--remove", socket])
            .map_err(|err| format!("Cannot remove ADB reverse mapping: {err}"))?;
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct Acknowledgement {
    state: String,
    close: bool,
}

fn control(
    mut adb: impl FnMut(&[&str]) -> AdbResult,
    operation: &str,
    token: &str,
    close: bool,
) -> Result<Acknowledgement, String> {
    let output = adb(&[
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
    ])
    .map_err(|err| format!("Android VPN {operation} failed: {err}"))?;
    parse_ack(&output, token).ok_or_else(|| {
        format!("Android VPN {operation} returned no matching acknowledgement ({output})")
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

    #[test]
    fn occupied_relay_port_does_not_contact_android() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let Err(error) = Reverse::start(
            |_| panic!("ADB must stay idle until the relay owns its port"),
            Path::new("unused-relay"),
            Path::new("unused-apk"),
            port,
            true,
        ) else {
            panic!("an occupied relay port must prevent reverse sharing");
        };
        assert!(error.message.contains(&format!("port {port}")));
        assert!(error.pending_cleanup.is_none());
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
