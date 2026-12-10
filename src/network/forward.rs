use std::fmt;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

#[cfg(windows)]
#[path = "forward_windows.rs"]
mod platform;

#[cfg(not(windows))]
mod platform {
    use std::io;

    use super::{Adapter, UsbLink};

    pub(super) fn adapters() -> io::Result<Vec<Adapter>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "USB network inspection is only available on Windows",
        ))
    }

    pub(super) fn probe(_link: UsbLink) -> io::Result<super::ProbeResult> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub(super) fn system_interface(_destination: std::net::Ipv4Addr) -> io::Result<u32> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

const USB_SETTLE: Duration = Duration::from_secs(15);
const CHECK_INTERVAL: Duration = Duration::from_secs(2);
const PROBE_INTERVAL: Duration = Duration::from_secs(15);
const PROBE_RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub(crate) enum ForwardStatus {
    WaitingForUsb,
    RequestPending,
    AdapterMissing,
    AdapterDown,
    AddressPending,
    LinkReady,
    ProbeFailed(String),
    Reachable {
        method: &'static str,
        system_route: Option<bool>,
    },
    Error(String),
}

impl fmt::Display for ForwardStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::WaitingForUsb => "Waiting for USB debugging to return",
            Self::RequestPending => "Waiting for Android to switch to RNDIS",
            Self::AdapterMissing => {
                "Android RNDIS enabled; waiting for the Windows USB adapter (check the RNDIS driver)"
            }
            Self::AdapterDown => "Android RNDIS enabled; Windows USB adapter link is down",
            Self::AddressPending => {
                "Windows USB adapter detected; waiting for an IPv4 address and gateway"
            }
            Self::LinkReady => "Windows USB link ready; testing Internet access over USB",
            Self::ProbeFailed(error) => {
                return write!(f, "Windows USB link ready; Internet probe failed: {error}");
            }
            Self::Reachable {
                method,
                system_route,
            } => {
                let route = match system_route {
                    Some(true) => "Windows normally reaches the probe address over USB",
                    Some(false) => {
                        "Windows normally reaches the probe address over another adapter"
                    }
                    None => "Windows route to the probe address is unknown",
                };
                return write!(f, "USB {method} probe passed. {route}");
            }
            Self::Error(error) => return f.write_str(error),
        };
        f.write_str(message)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Functions {
    Charging,
    Mtp,
    Ptp,
    Midi,
    Uvc,
    Rndis,
    Ncm,
    RndisNcm,
    Other,
}

impl Functions {
    fn parse(output: &str) -> Option<Self> {
        let mut functions = output
            .trim()
            .split(',')
            .filter(|function| *function != "adb");
        let first = functions.next().unwrap_or_default();
        let second = functions.next();
        if functions.next().is_some() {
            return None;
        }
        match (first, second) {
            ("" | "none", None) => Some(Self::Charging),
            ("mtp", None) => Some(Self::Mtp),
            ("ptp", None) => Some(Self::Ptp),
            ("midi", None) => Some(Self::Midi),
            ("uvc", None) => Some(Self::Uvc),
            ("rndis", None) => Some(Self::Rndis),
            ("ncm", None) => Some(Self::Ncm),
            ("rndis", Some("ncm")) | ("ncm", Some("rndis")) => Some(Self::RndisNcm),
            _ if !first.is_empty()
                && [Some(first), second].into_iter().flatten().all(|function| {
                    !function.is_empty()
                        && function
                            .bytes()
                            .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
                }) =>
            {
                Some(Self::Other)
            }
            _ => None,
        }
    }

    fn command_argument(self) -> Option<&'static str> {
        match self {
            Self::Mtp => Some("mtp"),
            Self::Ptp => Some("ptp"),
            Self::Midi => Some("midi"),
            Self::Uvc => Some("uvc"),
            Self::Rndis => Some("rndis"),
            Self::Charging | Self::Ncm | Self::RndisNcm | Self::Other => None,
        }
    }
}

fn get_functions(
    run_adb: &mut impl FnMut(&[&str]) -> Result<String, String>,
) -> Result<Functions, String> {
    let output = run_adb(&["shell", "svc", "usb", "getFunctions"])?;
    Functions::parse(&output)
        .ok_or_else(|| format!("Android USB function query returned {}", output.trim()))
}

fn set_functions(
    run_adb: &mut impl FnMut(&[&str]) -> Result<String, String>,
    functions: Functions,
) -> Result<(), String> {
    let mut args = vec!["shell", "svc", "usb", "setFunctions"];
    args.extend(functions.command_argument());
    let output = run_adb(&args)?;
    if output.trim().is_empty() {
        return Ok(());
    }
    Err(output.trim().to_owned())
}

#[derive(Debug)]
struct Adapter {
    id: String,
    index: u32,
    up: bool,
    address: Option<Ipv4Addr>,
    gateway: Option<Ipv4Addr>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct UsbLink {
    index: u32,
    address: Ipv4Addr,
    gateway: Ipv4Addr,
}

enum AdapterState {
    Missing,
    Down,
    AddressPending,
    Ready(UsbLink),
    Ambiguous,
}

fn select_adapter(adapters: &[Adapter], previously_up: &[String]) -> AdapterState {
    let new_adapters = adapters
        .iter()
        .filter(|adapter| !previously_up.contains(&adapter.id));
    let mut up = new_adapters.clone().filter(|adapter| adapter.up);
    let Some(adapter) = up.next() else {
        return if new_adapters.count() > 0 {
            AdapterState::Down
        } else {
            AdapterState::Missing
        };
    };
    if up.next().is_some() {
        return AdapterState::Ambiguous;
    }
    match (adapter.address, adapter.gateway) {
        (Some(address), Some(gateway)) => AdapterState::Ready(UsbLink {
            index: adapter.index,
            address,
            gateway,
        }),
        _ => AdapterState::AddressPending,
    }
}

struct ProbeResult {
    destination: Ipv4Addr,
    method: &'static str,
}

struct Probe {
    link: UsbLink,
    next: Instant,
    pending: Option<std::sync::mpsc::Receiver<std::io::Result<ProbeResult>>>,
    result: Option<Result<ProbeResult, String>>,
}

impl Probe {
    fn new(link: UsbLink) -> Self {
        Self {
            link,
            next: Instant::now(),
            pending: None,
            result: None,
        }
    }

    fn poll(&mut self) -> ForwardStatus {
        if let Some(receiver) = &self.pending {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result.map_err(|error| error.to_string())),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("probe worker exited".to_owned()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.next = Instant::now()
                    + if result.is_ok() {
                        PROBE_INTERVAL
                    } else {
                        PROBE_RETRY
                    };
                self.result = Some(result);
                self.pending = None;
            }
        }
        if self.pending.is_none() && Instant::now() >= self.next {
            let (sender, receiver) = std::sync::mpsc::channel();
            let link = self.link;
            let worker = std::thread::Builder::new()
                .name("usb-internet-probe".into())
                .spawn(move || {
                    let _ = sender.send(platform::probe(link));
                });
            match worker {
                Ok(_) => self.pending = Some(receiver),
                Err(error) => {
                    self.next = Instant::now() + PROBE_RETRY;
                    self.result = Some(Err(error.to_string()));
                }
            }
        }
        match &self.result {
            Some(Ok(result)) => ForwardStatus::Reachable {
                method: result.method,
                system_route: platform::system_interface(result.destination)
                    .ok()
                    .map(|index| index == self.link.index),
            },
            Some(Err(error)) => ForwardStatus::ProbeFailed(error.clone()),
            None => ForwardStatus::LinkReady,
        }
    }
}

pub(crate) struct ForwardSession {
    original: Functions,
    start_warning: Option<String>,
    settling_until: Option<Instant>,
    restore_started: Option<Instant>,
    restore_warning: Option<String>,
    previously_up: Vec<String>,
    adapter_index: Option<u32>,
    next_check: Instant,
    probe: Option<Probe>,
    status: ForwardStatus,
}

impl ForwardSession {
    pub(crate) fn start(
        run_adb: impl FnMut(&[&str]) -> Result<String, String>,
    ) -> Result<Self, String> {
        Self::start_with(run_adb, platform::adapters)
    }

    fn start_with(
        mut run_adb: impl FnMut(&[&str]) -> Result<String, String>,
        adapters: impl FnOnce() -> std::io::Result<Vec<Adapter>>,
    ) -> Result<Self, String> {
        let original = get_functions(&mut run_adb)
            .map_err(|error| format!("Cannot read Android USB functions: {error}"))?;
        match original {
            Functions::Rndis | Functions::Ncm | Functions::RndisNcm => {
                return Err("USB tethering is already enabled on Android; switch it off on the phone before starting an app-managed session".into());
            }
            Functions::Other => {
                return Err("The active Android USB function cannot be restored by this app; switch to charging or file transfer on the phone first".into());
            }
            _ => {}
        }

        let previously_up = adapters()
            .map_err(|error| {
                format!("Cannot inspect existing Windows network interfaces: {error}")
            })?
            .into_iter()
            .filter(|adapter| adapter.up)
            .map(|adapter| adapter.id)
            .collect();
        // USB can reset before the shell has returned. Always observe what changed
        // before declaring the request failed or giving up ownership of cleanup.
        let start_warning = set_functions(&mut run_adb, Functions::Rndis).err();
        let now = Instant::now();
        Ok(Self {
            original,
            start_warning,
            settling_until: Some(now + USB_SETTLE),
            restore_started: None,
            restore_warning: None,
            previously_up,
            adapter_index: None,
            next_check: now,
            probe: None,
            status: ForwardStatus::RequestPending,
        })
    }

    pub(crate) fn switching(&self) -> bool {
        self.settling_until
            .is_some_and(|deadline| Instant::now() < deadline)
    }

    pub(crate) fn restore_started(&self) -> Option<Instant> {
        self.restore_started
    }

    pub(crate) fn poll(
        &mut self,
        mut run_adb: impl FnMut(&[&str]) -> Result<String, String>,
        online: bool,
    ) -> ForwardStatus {
        let now = Instant::now();
        if !online {
            self.probe = None;
            self.next_check = now;
            self.status = ForwardStatus::WaitingForUsb;
        } else if now >= self.next_check {
            self.status = self.check_online(&mut run_adb);
            self.next_check = Instant::now() + CHECK_INTERVAL;
        }
        self.status.clone()
    }

    fn check_online(
        &mut self,
        run_adb: &mut impl FnMut(&[&str]) -> Result<String, String>,
    ) -> ForwardStatus {
        match get_functions(run_adb) {
            Ok(Functions::Rndis) => self.settling_until = None,
            result => {
                self.probe = None;
                if self.switching() {
                    return ForwardStatus::RequestPending;
                }
                let message = match result {
                    Ok(_) => self.start_warning.clone().unwrap_or_else(|| {
                        "Android did not enable RNDIS; check USB tethering in Android Settings"
                            .into()
                    }),
                    Err(error) => format!("Cannot confirm Android USB functions: {error}"),
                };
                return ForwardStatus::Error(message);
            }
        }
        let status = match platform::adapters() {
            Ok(adapters) => match select_adapter(&adapters, &self.previously_up) {
                AdapterState::Missing => ForwardStatus::AdapterMissing,
                AdapterState::Down => ForwardStatus::AdapterDown,
                AdapterState::AddressPending => ForwardStatus::AddressPending,
                AdapterState::Ambiguous => ForwardStatus::Error(
                    "Android RNDIS enabled; multiple Windows USB adapters match this session"
                        .into(),
                ),
                AdapterState::Ready(link) => {
                    self.adapter_index = Some(link.index);
                    if self.probe.as_ref().is_none_or(|probe| probe.link != link) {
                        self.probe = Some(Probe::new(link));
                    }
                    return self.probe.as_mut().expect("USB probe initialized").poll();
                }
            },
            Err(error) => {
                ForwardStatus::Error(format!("Cannot inspect Windows USB adapter: {error}"))
            }
        };
        self.probe = None;
        status
    }

    // A successful command only queues a USB change. Keep the session until
    // Android confirms the function changed after any re-enumeration.
    pub(crate) fn stop(
        &mut self,
        mut run_adb: impl FnMut(&[&str]) -> Result<String, String>,
    ) -> Result<bool, String> {
        let current = get_functions(&mut run_adb)
            .map_err(|error| format!("Cannot verify Android USB cleanup: {error}"))?;
        if current != Functions::Rndis {
            if current == self.original && self.switching() {
                return Ok(false);
            }
            if matches!(
                current,
                Functions::Ncm | Functions::RndisNcm | Functions::Other
            ) {
                return Err("Android USB mode changed during tethering; stop USB tethering in Android Settings to finish cleanup".into());
            }
            if let (Some(started), Some(index)) = (self.restore_started, self.adapter_index) {
                let adapters = platform::adapters().map_err(|error| {
                    format!("Cannot verify Windows USB adapter cleanup: {error}")
                })?;
                if adapters
                    .iter()
                    .any(|adapter| adapter.index == index && adapter.up)
                {
                    if started.elapsed() < USB_SETTLE {
                        return Ok(false);
                    }
                    return Err("Android USB mode was restored; Windows still reports the USB adapter link as up".into());
                }
            }
            self.restore_started = None;
            self.probe = None;
            return Ok(true);
        }
        self.settling_until = None;
        if let Some(started) = self.restore_started {
            if started.elapsed() < USB_SETTLE {
                return Ok(false);
            }
            self.restore_started = None;
            let detail = self
                .restore_warning
                .take()
                .unwrap_or_else(|| "Android still reports RNDIS".into());
            return Err(format!("Android USB mode was not restored: {detail}"));
        }
        self.restore_started = Some(Instant::now());
        self.restore_warning = set_functions(&mut run_adb, self.original).err();
        self.probe = None;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_debug_authorization_when_restoring_charging() {
        let mut calls = Vec::new();
        let mut current = "adb";
        let mut adb = |args: &[&str]| {
            calls.push(args.join(" "));
            if args[3] == "getFunctions" {
                return Ok(current.to_owned());
            }
            if args.len() == 5 {
                current = "rndis,adb";
                Err("USB disconnected during the command".into())
            } else {
                current = "adb";
                Ok(String::new())
            }
        };
        let mut session = ForwardSession::start_with(&mut adb, || Ok(vec![])).unwrap();
        assert!(session.switching());
        assert!(!session.stop(&mut adb).unwrap());
        assert!(session.restore_started().is_some());
        assert!(session.stop(&mut adb).unwrap());
        assert!(session.restore_started().is_none());
        assert_eq!(
            calls,
            [
                "shell svc usb getFunctions",
                "shell svc usb setFunctions rndis",
                "shell svc usb getFunctions",
                "shell svc usb setFunctions",
                "shell svc usb getFunctions",
            ]
        );
    }

    #[test]
    fn stop_waits_for_pending_start_to_apply() {
        let mut session = ForwardSession::start_with(
            |args| Ok(if args[3] == "getFunctions" { "mtp" } else { "" }.into()),
            || Ok(vec![]),
        )
        .unwrap();
        assert!(!session.stop(|_| Ok("mtp".into())).unwrap());
        assert!(session.restore_started().is_none());
        session.settling_until = None;
        assert!(session.stop(|_| Ok("mtp".into())).unwrap());
    }

    #[test]
    fn leaves_preexisting_usb_tethering_alone() {
        let result = ForwardSession::start_with(
            |args| {
                assert_eq!(args, ["shell", "svc", "usb", "getFunctions"]);
                Ok("ncm,rndis,adb".into())
            },
            || unreachable!("reject preexisting tethering before starting a session"),
        );
        assert!(result.is_err());
    }

    #[test]
    fn refuses_an_unrestorable_mode() {
        let result = ForwardSession::start_with(
            |args| {
                assert_eq!(args[3], "getFunctions");
                Ok("accessory,adb".into())
            },
            || unreachable!("reject unsupported mode before starting a session"),
        );
        assert!(result.is_err());
    }

    #[test]
    fn does_not_attribute_an_existing_or_ambiguous_adapter_to_the_phone() {
        let adapter = |id: &str| Adapter {
            id: id.into(),
            index: 1,
            up: true,
            address: Some(Ipv4Addr::new(192, 168, 1, 2)),
            gateway: Some(Ipv4Addr::new(192, 168, 1, 1)),
        };
        let existing = ["existing-phone".to_owned()];
        assert!(matches!(
            select_adapter(&[adapter("existing-phone")], &existing),
            AdapterState::Missing
        ));
        assert!(matches!(
            select_adapter(&[adapter("existing-phone"), adapter("new")], &existing),
            AdapterState::Ready(_)
        ));
        assert!(matches!(
            select_adapter(&[adapter("new-a"), adapter("new-b")], &existing),
            AdapterState::Ambiguous
        ));
    }
}
