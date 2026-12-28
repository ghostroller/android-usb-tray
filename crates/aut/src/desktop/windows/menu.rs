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
use crate::i18n::{LanguagePreference, Locale, Message, Text};

use super::startup;

pub(super) fn show(
    hwnd: HWND,
    state: &TrayState,
    locale: Locale,
    config: &Path,
    position: Option<POINT>,
    sender: &Sender<TrayAction>,
) -> io::Result<()> {
    let startup = startup::registered();
    let (menu, actions) = build(state, locale, startup.as_ref().ok().copied())?;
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
                .map_err(|_| io::Error::other(Message::WorkerExited.localized(locale)))?;
        }
        Some(MenuAction::ToggleStartup) => match startup? {
            true => startup::unregister()?,
            false => startup::register(config, locale)?,
        },
        Some(MenuAction::OpenLog) => open_log(hwnd, &state.log_file, locale)?,
        None => {}
    }
    Ok(())
}

fn open_log(hwnd: HWND, path: &Path, locale: Locale) -> io::Result<()> {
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
        return Err(io::Error::other(
            Message::OpenLogFailed
                .with(result as usize)
                .localized(locale),
        ));
    }
    Ok(())
}

fn build(
    state: &TrayState,
    locale: Locale,
    startup_registered: Option<bool>,
) -> io::Result<(Menu, Vec<MenuAction>)> {
    let mut actions = Vec::new();
    let menu = Menu::new()?;
    menu.status(locale, Message::Device, &state.device_status)?;
    menu.status(locale, Message::Mirroring, &state.mirror_status)?;
    if state.dark_screen_while_mirroring
        || (!state.screen_status.is_empty() && state.screen_status != Text::from(Message::Off))
    {
        menu.status(locale, Message::PhoneDisplay, &state.screen_status)?;
    }
    menu.status(locale, Message::Network, &state.sharing_status)?;
    if let Some(recent) = &state.recent_result {
        menu.status(locale, Message::Recent, recent)?;
    }
    menu.separator()?;

    let devices = Menu::new()?;
    devices.command(
        &mut actions,
        Message::SelectAutomatically.localized(locale),
        state.selected_device.is_none(),
        TrayAction::SelectDevice(None),
    )?;
    for (serial, label) in &state.devices {
        devices.command(
            &mut actions,
            &label.localized(locale),
            state.selected_device.as_ref() == Some(serial),
            TrayAction::SelectDevice(Some(serial.clone())),
        )?;
    }
    if let Some(serial) = &state.selected_device
        && !state.devices.iter().any(|(device, _)| device == serial)
    {
        devices.command(
            &mut actions,
            &Message::DisconnectedDevice.with(serial).localized(locale),
            true,
            TrayAction::SelectDevice(Some(serial.clone())),
        )?;
    }
    menu.submenu(Message::TargetDevice.localized(locale), devices)?;
    menu.command(
        &mut actions,
        Message::ReconnectMirroring.localized(locale),
        false,
        TrayAction::StartMirroring,
    )?;
    menu.command(
        &mut actions,
        Message::StopMirroring.localized(locale),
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
            mode.label().localized(locale),
            state.sharing_mode == mode,
            TrayAction::SetSharing(mode),
        )?;
    }
    sharing.separator()?;
    sharing.command(
        &mut actions,
        Message::StopSharing.localized(locale),
        false,
        TrayAction::StopSharing,
    )?;
    menu.submenu(Message::NetworkSharing.localized(locale), sharing)?;
    menu.separator()?;

    menu.command(
        &mut actions,
        Message::MirrorAutomatically.localized(locale),
        state.auto_mirror,
        TrayAction::SetAutoMirror(!state.auto_mirror),
    )?;
    menu.command(
        &mut actions,
        Message::KeepScreenDark.localized(locale),
        state.dark_screen_while_mirroring,
        TrayAction::SetDarkScreenWhileMirroring(!state.dark_screen_while_mirroring),
    )?;
    menu.command(
        &mut actions,
        Message::ShareAutomatically.localized(locale),
        state.auto_share,
        TrayAction::SetAutoShare(!state.auto_share),
    )?;
    menu.command(
        &mut actions,
        Message::CloseVpnOnDisconnect.localized(locale),
        state.close_vpn_on_disconnect,
        TrayAction::SetCloseVpnOnDisconnect(!state.close_vpn_on_disconnect),
    )?;
    menu.command(
        &mut actions,
        Message::StartAtSignIn.localized(locale),
        startup_registered.unwrap_or(false),
        MenuAction::ToggleStartup,
    )?;
    if startup_registered.is_none() {
        menu.status(locale, Message::SignIn, Message::StartupReadFailed)?;
    }
    let language = Menu::new()?;
    for (preference, label) in [
        (LanguagePreference::Auto, Message::LanguageAuto),
        (LanguagePreference::En, Message::LanguageEnglish),
        (LanguagePreference::ZhCn, Message::LanguageChinese),
    ] {
        language.command(
            &mut actions,
            label.localized(locale),
            preference == state.language,
            TrayAction::SetLanguage(preference),
        )?;
    }
    menu.submenu(Message::Language.localized(locale), language)?;
    menu.separator()?;
    menu.command(
        &mut actions,
        Message::OpenLog.localized(locale),
        false,
        MenuAction::OpenLog,
    )?;
    menu.command(
        &mut actions,
        Message::Exit.localized(locale),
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

    fn status(&self, locale: Locale, name: Message, status: impl Into<Text>) -> io::Result<()> {
        let label = Message::StatusRow.with_text(name).with_text(status);
        self.insert(wm::MF_STRING | wm::MF_GRAYED, 0, &label.localized(locale))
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::HiDpi as dpi;

    #[test]
    fn tray_manifest_enables_per_monitor_menu_scaling() {
        // The binary's test harness links the same manifest as the tray.
        let v2 = dpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2;
        let expected = if unsafe { dpi::IsValidDpiAwarenessContext(v2) } != 0 {
            v2
        } else {
            dpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE
        };
        let actual = unsafe { dpi::GetThreadDpiAwarenessContext() };
        assert_ne!(
            unsafe { dpi::AreDpiAwarenessContextsEqual(actual, expected) },
            0
        );
    }

    fn label_at(menu: &Menu, index: u32) -> String {
        let mut buffer = [0; 128];
        let count = unsafe {
            wm::GetMenuStringW(
                menu.0,
                index,
                buffer.as_mut_ptr(),
                buffer.len() as i32,
                wm::MF_BYPOSITION,
            )
        };
        assert!(count > 0);
        String::from_utf16(&buffer[..count as usize]).unwrap()
    }

    #[test]
    fn rebuilt_menu_translates_existing_statuses_and_commands() {
        let mut state = TrayState {
            language: LanguagePreference::En,
            device_status: Message::DeviceStatus
                .with("Test device")
                .with_text(Message::AdbOnline),
            mirror_status: Message::Off.into(),
            screen_status: Message::Off.into(),
            sharing_status: Message::Off.into(),
            ..TrayState::default()
        };
        let (english, _) = build(&state, state.language.locale(), Some(true)).unwrap();
        assert_eq!(label_at(&english, 0), "Device: Test device · ADB online");
        assert_eq!(label_at(&english, 1), "Mirroring: Off");
        assert_eq!(label_at(&english, 2), "Network: Off");
        assert_eq!(label_at(&english, 5), "Reconnect mirroring");

        state.language = LanguagePreference::ZhCn;
        let (chinese, _) = build(&state, state.language.locale(), Some(true)).unwrap();
        assert_eq!(label_at(&chinese, 0), "设备：Test device · ADB 已连接");
        assert_eq!(label_at(&chinese, 1), "投屏：关闭");
        assert_eq!(label_at(&chinese, 2), "网络：关闭");
        assert_eq!(label_at(&chinese, 5), "重新投屏");
    }
}
