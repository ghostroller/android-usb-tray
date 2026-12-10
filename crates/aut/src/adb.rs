use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use crate::process;

pub const COMPANION_PACKAGE: &str = "io.github.ghostroller.androidusbtray.vpn";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum State {
    Online,
    Unauthorized,
    Offline,
    #[default]
    Unavailable,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Online => "ADB online",
            Self::Unauthorized => "Confirm USB debugging on the phone",
            Self::Offline => "ADB temporarily offline",
            Self::Unavailable => "Waiting for usable Android ADB",
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Device {
    pub serial: String,
    pub id: u64,
    pub usb: bool,
    pub state: State,
    pub bus: String,
    pub model: String,
}

impl Device {
    pub fn label(&self) -> String {
        if self.model.is_empty() {
            self.serial.clone()
        } else {
            format!("{} ({})", self.model.replace('_', " "), self.serial)
        }
    }

    pub fn selectable(&self) -> bool {
        self.usb && !self.serial.is_empty() && !self.serial.chars().any(char::is_control)
    }
}

pub struct Adb(pub PathBuf);

impl Adb {
    pub fn devices(&self) -> Result<Vec<Device>> {
        read_devices(&self.0)
    }

    pub fn target(&self, device: &Device, args: &[&str]) -> Result<String, String> {
        let timeout = if args.first() == Some(&"install") {
            Duration::from_secs(45)
        } else {
            Duration::from_secs(5)
        };
        self.target_with_timeout(device, args, timeout)
    }

    pub fn target_with_timeout(
        &self,
        device: &Device,
        args: &[&str],
        timeout: Duration,
    ) -> Result<String, String> {
        let id = device.id.to_string();
        let mut command = vec!["-t", &id];
        command.extend_from_slice(args);
        process::run(&self.0, &command, timeout).map_err(|error| format!("{error:#}"))
    }
}

pub fn install_companion(
    mut adb: impl FnMut(&[&str]) -> Result<String, String>,
    apk: &Path,
) -> Result<(), String> {
    let path = apk.to_str().filter(|_| apk.is_file()).ok_or_else(|| {
        format!(
            "Download the Android USB Tray VPN APK and configure its path ({})",
            apk.display()
        )
    })?;
    adb(&["install", "-r", path]).map_err(|error| format!("Cannot install VPN APK: {error}"))?;
    Ok(())
}

fn read_devices(path: &Path) -> Result<Vec<Device>> {
    let output = process::adb_snapshot(path, Duration::from_secs(5))?;
    parse_snapshot(&output).context("could not decode the ADB device list")
}

// ADB's protobuf text printer emits one field per line. Use the transport
// type, as the Windows USB backend may leave bus_address empty.
fn parse_snapshot(text: &str) -> Result<Vec<Device>> {
    let mut devices = Vec::<Device>::new();
    let mut entry = None::<Device>;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        match line {
            "device {" if entry.is_none() => entry = Some(Device::default()),
            "}" => {
                let device = entry.take().context("unmatched device record")?;
                ensure!(
                    device.id != 0 && !devices.iter().any(|existing| existing.id == device.id),
                    "invalid or duplicate ADB transport ID"
                );
                devices.push(device);
            }
            _ => {
                let device = entry.as_mut().context("expected an ADB device record")?;
                let (key, value) = line.split_once(':').context("invalid device field")?;
                let value = value.trim();
                match key {
                    "serial" => device.serial = parse_string(value)?,
                    "bus_address" => device.bus = parse_string(value)?,
                    "model" => device.model = parse_string(value)?,
                    "transport_id" => device.id = value.parse().context("invalid transport ID")?,
                    "connection_type" => device.usb = value == "USB",
                    "state" => {
                        device.state = match value {
                            "DEVICE" => State::Online,
                            "AUTHORIZING" | "UNAUTHORIZED" => State::Unauthorized,
                            "CONNECTING" | "OFFLINE" => State::Offline,
                            _ => State::Unavailable,
                        };
                    }
                    _ => {}
                }
            }
        }
    }
    ensure!(entry.is_none(), "incomplete ADB device record");
    Ok(devices)
}

fn parse_string(value: &str) -> Result<String> {
    let quoted = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .context("expected a quoted ADB field")?;
    let mut bytes = quoted.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            decoded.push(byte);
            continue;
        }
        decoded.push(match bytes.next().context("incomplete ADB field escape")? {
            b'\\' => b'\\',
            b'"' => b'"',
            b'\'' => b'\'',
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            first @ b'0'..=b'3' => {
                let digit = |value| match value {
                    Some(value @ b'0'..=b'7') => Ok(value - b'0'),
                    _ => bail!("invalid octal escape in ADB field"),
                };
                (first - b'0') * 64 + digit(bytes.next())? * 8 + digit(bytes.next())?
            }
            _ => bail!("unrecognized ADB field escape"),
        });
    }
    String::from_utf8(decoded).context("ADB field is not UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_usb_without_a_bus_address_from_a_socket_and_preserves_status() {
        let snapshot = r#"device {
  serial: "Windows phone"
  state: UNAUTHORIZED
  connection_type: USB
  transport_id: 1
}
device {
  serial: "192.168.1.5:5555"
  state: DEVICE
  connection_type: SOCKET
  transport_id: 2
}
device {
  serial: "other\040phone"
  state: OFFLINE
  bus_address: "usb:1-2"
  connection_type: USB
  transport_id: 3
}
"#;
        let devices = parse_snapshot(snapshot).unwrap();
        assert!(devices[0].selectable());
        assert!(devices[0].bus.is_empty());
        assert_eq!(devices[0].state, State::Unauthorized);
        assert!(!devices[1].selectable());
        assert_eq!(devices[1].state, State::Online);
        assert_eq!(devices[2].serial, "other phone");
        assert_eq!(devices[2].state, State::Offline);
        assert!(parse_snapshot(&snapshot[..snapshot.len() - 2]).is_err());
    }
}
