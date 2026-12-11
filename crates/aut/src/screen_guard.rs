use std::path::Path;
use std::time::{Duration, Instant};

use crate::adb::{COMPANION_PACKAGE, install_companion};
use crate::i18n::{Message, Text, devices::DeviceMessage};
use crate::session::Backoff;

const MIN_VERSION_CODE: u64 = 3;
const MIN_VERSION_NAME: &str = "v0.1.1";
const CLASS: &str = "io.github.ghostroller.androidusbtray.vpn.ScreenGuard";
const DIRECTORY_PREFIX: &str = "/data/local/tmp/android-usb-tray-screen-";
const MIRROR_READY: Duration = Duration::from_secs(1);
const HEARTBEAT: Duration = Duration::from_secs(2);
const START_TIMEOUT: Duration = Duration::from_secs(6);
// Err on the side of restoring instead of renewing an old or possibly expired lease.
const MAX_RENEWAL_GAP: Duration = Duration::from_secs(6);
const LEASE_EXPIRY_MARGIN: Duration = Duration::from_secs(10);

type AdbResult = Result<String, String>;

pub struct ScreenGuard {
    active: Option<GuardRun>,
    attempted: Option<(u64, Instant)>,
    apk_path: Option<(u64, String)>,
    retry: Backoff,
    status: Text,
}

struct GuardRun {
    directory: String,
    transport: u64,
    mirror_since: Instant,
    started: Instant,
    last_renewal: Instant,
    next_poll: Instant,
    stopping: bool,
    dark_seen: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum RemoteStatus {
    Starting,
    Dark,
    Done,
    Missing,
    UpgradeNeeded,
    Error(String),
}

impl Default for ScreenGuard {
    fn default() -> Self {
        Self {
            active: None,
            attempted: None,
            apk_path: None,
            retry: Backoff::default(),
            status: Message::Off.into(),
        }
    }
}

impl ScreenGuard {
    pub fn status(&self) -> &Text {
        &self.status
    }

    pub fn active(&self) -> bool {
        self.active.is_some()
    }

    pub fn retire(&mut self) {
        if let Some(run) = &mut self.active
            && !run.stopping
        {
            // Request stop now, even if the next heartbeat was supposed to wait.
            run.next_poll = run.started;
            run.stopping = true;
        }
    }

    pub fn tick(
        &mut self,
        now: Instant,
        transport: Option<u64>,
        mirror_since: Option<Instant>,
        apk: &Path,
        mut adb: impl FnMut(&[&str]) -> AdbResult,
    ) {
        let Some(transport) = transport else {
            if self.active() {
                self.status = DeviceMessage::ScreenGuardDisconnected.into();
            }
            return;
        };
        if mirror_since.is_none() {
            self.attempted = None;
            self.apk_path = None;
            self.retry.reset();
        }
        if let Some(run) = &self.active {
            if run.transport != transport
                || Some(run.mirror_since) != mirror_since
                || now.duration_since(run.last_renewal) >= MAX_RENEWAL_GAP
            {
                self.retire();
            }
            self.poll(now, &mut adb);
            return;
        }

        let Some(mirror_since) = mirror_since else {
            self.status = Message::Off.into();
            return;
        };
        let attempt = (transport, mirror_since);
        if self.attempted == Some(attempt) || !self.retry.ready(now) {
            return;
        }
        if now.duration_since(mirror_since) < MIRROR_READY {
            self.status = DeviceMessage::ScreenGuardWaitingForScrcpy.into();
            return;
        }

        // An opt-in APK installation may take long enough for scrcpy or USB to stop.
        // Check both again on the next observation before launching the guard.
        let base_apk = match self.apk_path.take() {
            Some((current, path)) if current == transport => path,
            _ => {
                match ensure_apk(&mut adb, apk) {
                    Ok(Some(path)) => {
                        self.apk_path = Some((transport, path));
                        self.status = DeviceMessage::ScreenGuardPreparing.into();
                    }
                    Ok(None) => {
                        self.attempted = Some(attempt);
                        self.status =
                            DeviceMessage::ScreenGuardUpgradeNeeded.with(MIN_VERSION_NAME);
                    }
                    Err(error) => {
                        self.retry.fail(Instant::now());
                        self.status = DeviceMessage::ScreenGuardPrepareFailed.with_text(error);
                    }
                }
                return;
            }
        };
        let directory = match new_directory() {
            Ok(path) => path,
            Err(error) => {
                self.retry.fail(Instant::now());
                self.status = error;
                return;
            }
        };
        let script = launch_script(&directory, &base_apk);
        let started = Instant::now().max(now);
        self.attempted = Some(attempt);
        let launch = shell(&mut adb, &script);
        // Even a lost launch response could leave a worker behind. Retire its exact directory.
        self.active = Some(GuardRun {
            directory,
            transport,
            mirror_since,
            started,
            last_renewal: started,
            next_poll: started,
            stopping: launch.is_err(),
            dark_seen: false,
        });
        self.status = match launch {
            Ok(_) => DeviceMessage::ScreenGuardStarting.into(),
            Err(error) => DeviceMessage::ScreenGuardLaunchUnconfirmed.with(error),
        };
    }

    pub fn poll(&mut self, now: Instant, mut adb: impl FnMut(&[&str]) -> AdbResult) {
        let Some(run) = &mut self.active else {
            return;
        };
        if now < run.next_poll {
            return;
        }
        if !run.stopping && !run.dark_seen && now.duration_since(run.started) >= START_TIMEOUT {
            run.stopping = true;
        }
        let script = poll_script(&run.directory, run.stopping);
        let status = shell(&mut adb, &script)
            .map_err(Text::raw)
            .and_then(|output| parse_status(&output));
        run.next_poll = now
            + if run.stopping {
                Duration::from_millis(250)
            } else {
                HEARTBEAT
            };
        let stopping = run.stopping;
        self.status = match status {
            Ok(RemoteStatus::Done) => {
                self.active = None;
                DeviceMessage::PhoneDisplayRestored.into()
            }
            Ok(RemoteStatus::UpgradeNeeded) => {
                self.active = None;
                DeviceMessage::ScreenGuardUpgradeNeeded.with(MIN_VERSION_NAME)
            }
            Ok(RemoteStatus::Error(reason)) => {
                self.active = None;
                if reason == "busy" && !stopping {
                    self.attempted = None;
                    self.retry.fail(now + MAX_RENEWAL_GAP);
                    DeviceMessage::ScreenGuardBusy.into()
                } else {
                    DeviceMessage::ScreenGuardEnded.with(reason)
                }
            }
            Ok(RemoteStatus::Missing) => {
                // A missing path also covers a launch that never happened or a lost cleanup reply.
                run.stopping = true;
                if now.duration_since(run.last_renewal) >= LEASE_EXPIRY_MARGIN {
                    self.active = None;
                    DeviceMessage::ScreenGuardDirectoryMissing.into()
                } else {
                    DeviceMessage::ScreenGuardLeasePending.into()
                }
            }
            Ok(RemoteStatus::Starting)
                if run.stopping
                    && !run.dark_seen
                    && now.duration_since(run.last_renewal) >= LEASE_EXPIRY_MARGIN =>
            {
                // The stop marker is in place and renewal ceased. Leave the unconfirmed
                // directory alone; a delayed worker still needs to see the stop marker.
                self.active = None;
                DeviceMessage::ScreenGuardStartupUnconfirmed.into()
            }
            Ok(RemoteStatus::Starting | RemoteStatus::Dark) if run.stopping => {
                DeviceMessage::ScreenGuardRestoring.into()
            }
            Ok(RemoteStatus::Starting) => {
                run.last_renewal = now;
                DeviceMessage::ScreenGuardStarting.into()
            }
            Ok(RemoteStatus::Dark) => {
                run.dark_seen = true;
                run.last_renewal = now;
                DeviceMessage::PhoneDisplayDark.into()
            }
            Err(error) => DeviceMessage::ScreenGuardContactFailed.with_text(error),
        };
    }
}

fn ensure_apk(
    mut adb: impl FnMut(&[&str]) -> AdbResult,
    apk: &Path,
) -> Result<Option<String>, Text> {
    let list_args = [
        "shell",
        "pm",
        "list",
        "packages",
        "--show-versioncode",
        "--user",
        "current",
        COMPANION_PACKAGE,
    ];
    let output = adb(&list_args).map_err(Text::raw)?;
    let version = match companion_version(&output)? {
        Some(version) => version,
        None => {
            install_companion(&mut adb, apk)?;
            let output = adb(&list_args).map_err(Text::raw)?;
            companion_version(&output)?.ok_or(DeviceMessage::InstalledCompanionNotListed)?
        }
    };
    if version < MIN_VERSION_CODE {
        return Ok(None);
    }
    let output = adb(&[
        "shell",
        "pm",
        "path",
        "--user",
        "current",
        COMPANION_PACKAGE,
    ])
    .map_err(Text::raw)?;
    base_apk_path(&output).map(Some)
}

fn companion_version(output: &str) -> Result<Option<u64>, Text> {
    let package = format!("package:{COMPANION_PACKAGE}");
    let mut version = None;
    for line in output.lines() {
        let mut fields = line.split_ascii_whitespace();
        if fields.next() != Some(&package) {
            continue;
        }
        let code = fields
            .next()
            .and_then(|field| field.strip_prefix("versionCode:"))
            .and_then(|code| code.parse().ok())
            .ok_or(DeviceMessage::InvalidVersionCode)?;
        if version.replace(code).is_some() {
            return Err(DeviceMessage::MultipleCompanionVersions.into());
        }
    }
    Ok(version)
}

fn base_apk_path(output: &str) -> Result<String, Text> {
    let mut paths = output
        .lines()
        .filter_map(|line| line.trim().strip_prefix("package:"))
        .filter(|path| path.ends_with("/base.apk"));
    let path = paths.next().ok_or(DeviceMessage::CompanionApkPathMissing)?;
    if paths.next().is_some() || !safe_apk_path(path) {
        return Err(DeviceMessage::CompanionApkPathInvalid.into());
    }
    Ok(path.to_owned())
}

fn safe_apk_path(path: &str) -> bool {
    (path.starts_with("/data/app/") || path.starts_with("/mnt/expand/"))
        && path.len() <= 1024
        && path[1..].split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._~+=-".contains(&byte))
        })
}

fn new_directory() -> Result<String, Text> {
    let mut random = [0; 16];
    getrandom::fill(&mut random)
        .map_err(|error| DeviceMessage::ScreenGuardLeaseFailed.with(error))?;
    let token = u128::from_be_bytes(random);
    Ok(format!("{DIRECTORY_PREFIX}{token:032x}"))
}

fn shell(mut adb: impl FnMut(&[&str]) -> AdbResult, script: &str) -> AdbResult {
    adb(&["shell", "-T", "-n", script])
}

fn launch_script(directory: &str, base_apk: &str) -> String {
    format!(
        "umask 077; d='{directory}'; mkdir \"$d\" && touch \"$d/lease\" || exit 1; \
         nohup setsid env CLASSPATH='{base_apk}' app_process /system/bin {CLASS} \
         \"$d\" </dev/null >\"$d/log\" 2>&1 &"
    )
}

fn poll_script(directory: &str, stopping: bool) -> String {
    let action = if stopping {
        "touch \"$d/stop\" || exit 1"
    } else {
        "[ -e \"$d/stop\" ] || touch \"$d/lease\" || exit 1"
    };
    format!(
        "umask 077; d='{directory}'; \
         if [ ! -d \"$d\" ]; then state=missing; \
         elif [ -f \"$d/status\" ]; then state=$(cat \"$d/status\") || exit 1; \
         elif [ -f \"$d/log\" ] && grep -F '{CLASS}' \"$d/log\" | \
         grep -E 'ClassNotFoundException|Could not find class|Unable to find class' >/dev/null; \
         then state=upgrade; else state=starting; fi; \
         case \"$state\" in \
         done|upgrade) rm -rf -- \"$d\" || exit 1 ;; \
         starting|dark) {action} ;; \
         esac; printf 'usb-tray-screen:%s\\n' \"$state\""
    )
}

fn parse_status(output: &str) -> Result<RemoteStatus, Text> {
    let state = output
        .trim()
        .strip_prefix("usb-tray-screen:")
        .ok_or(DeviceMessage::ScreenGuardStatusMissing)?;
    match state {
        "starting" => Ok(RemoteStatus::Starting),
        "dark" => Ok(RemoteStatus::Dark),
        "done" => Ok(RemoteStatus::Done),
        "missing" => Ok(RemoteStatus::Missing),
        "upgrade" => Ok(RemoteStatus::UpgradeNeeded),
        _ if state.strip_prefix("error:").is_some_and(|reason| {
            !reason.is_empty()
                && reason.len() <= 48
                && reason
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        }) =>
        {
            Ok(RemoteStatus::Error(state["error:".len()..].to_owned()))
        }
        _ => Err(DeviceMessage::ScreenGuardStatusInvalid.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_APK: &str =
        "/data/app/~~Abc-+==/io.github.ghostroller.androidusbtray.vpn-Xyz==/base.apk";

    fn installed_apk(args: &[&str]) -> AdbResult {
        if args[..4] == ["shell", "pm", "list", "packages"] {
            assert_eq!(
                args,
                [
                    "shell",
                    "pm",
                    "list",
                    "packages",
                    "--show-versioncode",
                    "--user",
                    "current",
                    COMPANION_PACKAGE
                ]
            );
            Ok(format!(
                "package:{COMPANION_PACKAGE} versionCode:{MIN_VERSION_CODE}\n"
            ))
        } else {
            assert_eq!(
                args,
                [
                    "shell",
                    "pm",
                    "path",
                    "--user",
                    "current",
                    COMPANION_PACKAGE
                ]
            );
            Ok(format!("package:{BASE_APK}\n"))
        }
    }

    fn command<'a>(args: &[&'a str]) -> &'a str {
        assert_eq!(&args[..3], ["shell", "-T", "-n"]);
        assert_eq!(args.len(), 4);
        args[3]
    }

    fn start(guard: &mut ScreenGuard, time: Instant, transport: u64, mirror: Instant) {
        let apk = Path::new("unused.apk");
        guard.tick(time, Some(transport), Some(mirror), apk, installed_apk);
        guard.tick(time, Some(transport), Some(mirror), apk, |args| {
            let script = command(args);
            assert!(script.contains(&format!("env CLASSPATH='{BASE_APK}' app_process")));
            assert!(script.contains(CLASS));
            let directory = script.split('\'').nth(1).unwrap();
            let token = directory.strip_prefix(DIRECTORY_PREFIX).unwrap();
            assert_eq!(token.len(), 32);
            assert!(
                token
                    .bytes()
                    .all(|byte| b"0123456789abcdef".contains(&byte))
            );
            assert!(script.ends_with("</dev/null >\"$d/log\" 2>&1 &"));
            Ok(String::new())
        });
        assert!(guard.active());
        assert_eq!(guard.status().to_string(), "Starting Android screen guard");
    }

    #[test]
    fn only_darkens_after_confirmed_usb_and_mature_mirror_and_stops_online() {
        let time = Instant::now() + Duration::from_secs(60);
        let apk = Path::new("unused.apk");
        let mut guard = ScreenGuard::default();
        let no_adb = |_: &[&str]| panic!("ADB was used before a mirror was ready");
        guard.tick(time, Some(10), None, apk, no_adb);
        guard.tick(time, Some(10), Some(time), apk, no_adb);
        guard.tick(time + MIRROR_READY, None, Some(time), apk, no_adb);
        start(&mut guard, time + MIRROR_READY, 10, time);

        let dark_on = time + MIRROR_READY;
        guard.tick(dark_on, Some(10), Some(time), apk, |args| {
            assert!(command(args).contains("touch \"$d/lease\""));
            Ok("usb-tray-screen:dark\n".into())
        });
        assert_eq!(guard.status().to_string(), "Phone display dark");
        guard.tick(
            dark_on + Duration::from_secs(1),
            None,
            Some(time),
            apk,
            no_adb,
        );
        assert!(guard.active());
        guard.tick(dark_on + HEARTBEAT, Some(10), None, apk, |args| {
            let script = command(args);
            assert!(script.contains("touch \"$d/stop\""));
            assert!(!script.contains("touch \"$d/lease\""));
            Ok("usb-tray-screen:dark\n".into())
        });
        assert!(guard.active());
        guard.tick(dark_on + HEARTBEAT * 2, Some(10), None, apk, |args| {
            assert!(command(args).contains("done|upgrade) rm -rf -- \"$d\""));
            Ok("usb-tray-screen:done\n".into())
        });
        assert!(!guard.active());
        assert_eq!(guard.status().to_string(), "Phone display restored");
    }

    #[test]
    fn replacement_transport_retires_the_old_guard_before_rearming() {
        let old_since = Instant::now() + Duration::from_secs(60);
        let renew = old_since + MIRROR_READY;
        let mut guard = ScreenGuard::default();
        start(&mut guard, renew, 10, old_since);
        let old_directory = guard.active.as_ref().unwrap().directory.clone();
        let apk = Path::new("unused.apk");
        let new_since = renew + Duration::from_secs(1);
        let mature = new_since + MIRROR_READY;
        guard.tick(mature, Some(11), Some(new_since), apk, |args| {
            let script = command(args);
            assert!(script.contains(&old_directory));
            assert!(script.contains("touch \"$d/stop\""));
            assert!(!script.contains("app_process"));
            Ok("usb-tray-screen:dark\n".into())
        });
        guard.tick(mature + HEARTBEAT, Some(11), Some(new_since), apk, |args| {
            assert!(command(args).contains(&old_directory));
            Ok("usb-tray-screen:done\n".into())
        });
        assert!(!guard.active());
        start(&mut guard, mature + HEARTBEAT * 2, 11, new_since);
        assert_ne!(guard.active.unwrap().directory, old_directory);
    }

    #[test]
    fn expired_or_unconfirmed_guard_stops_without_extending_its_lease() {
        let start_time = Instant::now() + Duration::from_secs(60);
        let apk = Path::new("unused.apk");
        let mut guard = ScreenGuard::default();
        start(&mut guard, start_time + MIRROR_READY, 10, start_time);
        let aged = start_time + MIRROR_READY + MAX_RENEWAL_GAP;
        guard.tick(aged, Some(10), Some(start_time), apk, |args| {
            let script = command(args);
            assert!(script.contains("touch \"$d/stop\""));
            assert!(!script.contains("touch \"$d/lease\""));
            Err("ADB transport lost".into())
        });
        assert!(guard.active());
        guard.tick(aged + HEARTBEAT, None, Some(start_time), apk, |_| {
            panic!("offline must not issue another Android command")
        });
        assert!(guard.active());
    }

    #[test]
    fn rejects_an_old_companion_before_resolving_or_launching_its_apk() {
        let time = Instant::now() + Duration::from_secs(60);
        let apk = Path::new("unused.apk");
        let mut guard = ScreenGuard::default();
        guard.tick(time + MIRROR_READY, Some(10), Some(time), apk, |args| {
            assert_eq!(&args[..4], ["shell", "pm", "list", "packages"]);
            Ok(format!("package:{COMPANION_PACKAGE} versionCode:2"))
        });
        assert!(!guard.active());
        assert_eq!(
            guard.status().to_string(),
            "Install Android USB Tray VPN APK v0.1.1 or newer, then reconnect mirroring"
        );
        assert_eq!(
            guard
                .status()
                .localized(crate::i18n::Locale::SimplifiedChinese),
            "请安装 Android USB 托盘 VPN APK v0.1.1 或更新版本，然后重新投屏"
        );
        guard.tick(
            time + MIRROR_READY + HEARTBEAT,
            Some(10),
            Some(time),
            apk,
            |_| panic!("old APK must await explicit restart after upgrade"),
        );
    }

    #[test]
    fn missing_companion_formats_both_levels_of_the_status() {
        let time = Instant::now() + MIRROR_READY;
        let directory = tempfile::tempdir().unwrap();
        let apk = directory.path().join("missing.apk");
        let mut guard = ScreenGuard::default();
        guard.tick(time, Some(10), Some(time - MIRROR_READY), &apk, |args| {
            assert_eq!(&args[..4], ["shell", "pm", "list", "packages"]);
            Ok(String::new())
        });
        assert_eq!(
            guard
                .status()
                .localized(crate::i18n::Locale::SimplifiedChinese),
            format!(
                "无法准备暗屏助手：请下载 Android USB 托盘 VPN APK 并配置它的路径（{}）",
                apk.display()
            )
        );
    }

    #[test]
    fn old_installed_apk_surfaces_upgrade_without_install_or_relaunch() {
        let time = Instant::now() + Duration::from_secs(60);
        let apk = Path::new("unused.apk");
        let mut guard = ScreenGuard::default();
        start(&mut guard, time + MIRROR_READY, 10, time);
        guard.tick(time + MIRROR_READY, Some(10), Some(time), apk, |args| {
            assert!(command(args).contains("ClassNotFoundException"));
            Ok("usb-tray-screen:upgrade".into())
        });
        assert!(!guard.active());
        assert!(guard.status().to_string().contains("v0.1.1"));
        guard.tick(
            time + MIRROR_READY + HEARTBEAT,
            Some(10),
            Some(time),
            apk,
            |_| panic!("an old installed client must not be replaced automatically"),
        );
    }

    #[test]
    fn rejects_unsafe_apk_paths_and_ambiguous_status() {
        let output = installed_apk(&[
            "shell",
            "pm",
            "path",
            "--user",
            "current",
            COMPANION_PACKAGE,
        ])
        .unwrap();
        assert_eq!(base_apk_path(&output).unwrap(), BASE_APK);
        for invalid in [
            "package:/data/app/../base.apk",
            "package:/data/app/abc'/base.apk",
            "package:/data/app/split.apk",
            "package:/sdcard/unsafe/base.apk",
            "package:/data/app/this/base.apk\npackage:/data/app/other/base.apk",
        ] {
            assert!(base_apk_path(invalid).is_err(), "{invalid}");
        }
        assert!(parse_status("usb-tray-screen:dark\nusb-tray-screen:done").is_err());
        assert!(parse_status("done").is_err());
        assert_eq!(
            parse_status("usb-tray-screen:error:restore-failed\r\n"),
            Ok(RemoteStatus::Error("restore-failed".into()))
        );
    }
}
