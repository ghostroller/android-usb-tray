use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null;
use std::sync::mpsc::Sender;

use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;
use windows_sys::core::w;

use crate::config::SharingMode;
use crate::desktop::{TrayAction, TrayState};

use super::startup;

pub(super) fn show(
    hwnd: HWND,
    state: &TrayState,
    config: &Path,
    position: Option<POINT>,
    sender: &Sender<TrayAction>,
) -> io::Result<()> {
    let startup = startup::registered();
    let (menu, actions) = build(state, startup.as_ref().ok().copied())?;
    let position = match position {
        Some(position) => position,
        None => {
            let mut position = POINT::default();
            if unsafe { wm::GetCursorPos(&mut position) } == 0 {
                return Err(io::Error::last_os_error());
            }
            position
        }
    };
    let selection = unsafe {
        wm::SetForegroundWindow(hwnd);
        let align = if wm::GetSystemMetrics(wm::SM_MENUDROPALIGNMENT) == 0 {
            wm::TPM_LEFTALIGN
        } else {
            wm::TPM_RIGHTALIGN
        };
        let selection = wm::TrackPopupMenu(
            menu.0,
            align | wm::TPM_RIGHTBUTTON | wm::TPM_NONOTIFY | wm::TPM_RETURNCMD,
            position.x,
            position.y,
            0,
            hwnd,
            null(),
        );
        wm::PostMessageW(hwnd, wm::WM_NULL, 0, 0);
        selection
    };
    if selection == 0 {
        return Ok(());
    }

    match actions.into_iter().nth(selection as usize - 1) {
        Some(MenuAction::Core(TrayAction::Quit)) => {
            // The tray loop delivers Quit after removing the notification icon.
            unsafe { wm::PostQuitMessage(0) };
        }
        Some(MenuAction::Core(action)) => {
            sender
                .send(action)
                .map_err(|_| io::Error::other("the Android USB Tray worker has exited"))?;
        }
        Some(MenuAction::ToggleStartup) => match startup? {
            true => startup::unregister()?,
            false => startup::register(config)?,
        },
        Some(MenuAction::OpenLog) => open_log(hwnd, &state.log_file)?,
        None => {}
    }
    Ok(())
}

fn open_log(hwnd: HWND, path: &Path) -> io::Result<()> {
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let result = unsafe {
        ShellExecuteW(
            hwnd,
            w!("open"),
            path.as_ptr(),
            null(),
            null(),
            wm::SW_SHOWNORMAL,
        )
    };
    if (result as usize) <= 32 {
        return Err(io::Error::other(format!(
            "Windows could not open the log file (shell result {})",
            result as usize
        )));
    }
    Ok(())
}

fn build(
    state: &TrayState,
    startup_registered: Option<bool>,
) -> io::Result<(Menu, Vec<MenuAction>)> {
    let mut actions = Vec::new();
    let menu = Menu::new()?;
    menu.status("Device", &state.device_status)?;
    menu.status("Mirroring", &state.mirror_status)?;
    if state.dark_screen_while_mirroring
        || (!state.screen_status.is_empty() && state.screen_status != "Off")
    {
        menu.status("Phone display", &state.screen_status)?;
    }
    menu.status("Network", &state.sharing_status)?;
    if let Some(recent) = &state.recent_result {
        menu.status("Recent", recent)?;
    }
    menu.separator()?;

    let devices = Menu::new()?;
    devices.command(
        &mut actions,
        "Select automatically",
        state.selected_device.is_none(),
        TrayAction::SelectDevice(None),
    )?;
    for (serial, label) in &state.devices {
        devices.command(
            &mut actions,
            label,
            state.selected_device.as_ref() == Some(serial),
            TrayAction::SelectDevice(Some(serial.clone())),
        )?;
    }
    if let Some(serial) = &state.selected_device
        && !state.devices.iter().any(|(device, _)| device == serial)
    {
        devices.command(
            &mut actions,
            &format!("{serial} (disconnected)"),
            true,
            TrayAction::SelectDevice(Some(serial.clone())),
        )?;
    }
    menu.submenu("Target device", devices)?;
    menu.command(
        &mut actions,
        "Reconnect mirroring",
        false,
        TrayAction::StartMirroring,
    )?;
    menu.command(
        &mut actions,
        "Stop mirroring",
        false,
        TrayAction::StopMirroring,
    )?;

    let sharing = Menu::new()?;
    for mode in [
        SharingMode::Off,
        SharingMode::ComputerToPhone,
        SharingMode::PhoneToComputer,
    ] {
        sharing.command(
            &mut actions,
            mode.label(),
            state.sharing_mode == mode,
            TrayAction::SetSharing(mode),
        )?;
    }
    sharing.separator()?;
    sharing.command(
        &mut actions,
        "Stop sharing for this connection",
        false,
        TrayAction::StopSharing,
    )?;
    menu.submenu("Network sharing", sharing)?;
    menu.separator()?;

    menu.command(
        &mut actions,
        "Mirror automatically",
        state.auto_mirror,
        TrayAction::SetAutoMirror(!state.auto_mirror),
    )?;
    menu.command(
        &mut actions,
        "Keep phone screen dark while mirroring",
        state.dark_screen_while_mirroring,
        TrayAction::SetDarkScreenWhileMirroring(!state.dark_screen_while_mirroring),
    )?;
    menu.command(
        &mut actions,
        "Share automatically",
        state.auto_share,
        TrayAction::SetAutoShare(!state.auto_share),
    )?;
    menu.command(
        &mut actions,
        "Close phone VPN when the tunnel disconnects",
        state.close_vpn_on_disconnect,
        TrayAction::SetCloseVpnOnDisconnect(!state.close_vpn_on_disconnect),
    )?;
    menu.command(
        &mut actions,
        "Start at sign-in",
        startup_registered.unwrap_or(false),
        MenuAction::ToggleStartup,
    )?;
    if startup_registered.is_none() {
        menu.status("Sign-in", "Could not read startup registration")?;
    }
    menu.separator()?;
    menu.command(&mut actions, "Open log", false, MenuAction::OpenLog)?;
    menu.command(
        &mut actions,
        "Exit Android USB Tray",
        false,
        TrayAction::Quit,
    )?;
    Ok((menu, actions))
}

enum MenuAction {
    Core(TrayAction),
    ToggleStartup,
    OpenLog,
}

impl From<TrayAction> for MenuAction {
    fn from(action: TrayAction) -> Self {
        Self::Core(action)
    }
}

struct Menu(wm::HMENU);

impl Menu {
    fn new() -> io::Result<Self> {
        let handle = unsafe { wm::CreatePopupMenu() };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    fn insert(&self, flags: wm::MENU_ITEM_FLAGS, id: usize, label: &str) -> io::Result<()> {
        let label = menu_label(label);
        if unsafe { wm::AppendMenuW(self.0, flags, id, label.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn status(&self, name: &str, status: &str) -> io::Result<()> {
        self.insert(
            wm::MF_STRING | wm::MF_GRAYED,
            0,
            &format!("{name}: {status}"),
        )
    }

    fn separator(&self) -> io::Result<()> {
        self.insert(wm::MF_SEPARATOR, 0, "")
    }

    fn submenu(&self, label: &str, child: Self) -> io::Result<()> {
        self.insert(wm::MF_POPUP, child.0 as usize, label)?;
        // DestroyMenu frees all menus attached to the parent.
        std::mem::forget(child);
        Ok(())
    }

    fn command(
        &self,
        actions: &mut Vec<MenuAction>,
        label: &str,
        checked: bool,
        action: impl Into<MenuAction>,
    ) -> io::Result<()> {
        let flags = wm::MF_STRING
            | if checked {
                wm::MF_CHECKED
            } else {
                wm::MF_UNCHECKED
            };
        self.insert(flags, actions.len() + 1, label)?;
        actions.push(action.into());
        Ok(())
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe { wm::DestroyMenu(self.0) };
    }
}

fn menu_label(label: &str) -> Vec<u16> {
    let normalized = label.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let mut display: String = chars.by_ref().take(100).collect();
    if chars.next().is_some() {
        display.push('…');
    }
    display
        .replace('&', "&&")
        .encode_utf16()
        .chain([0])
        .collect()
}
