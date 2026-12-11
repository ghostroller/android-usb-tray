mod menu;
mod startup;

use std::cell::Cell;
use std::io;
use std::path::Path;
use std::ptr::{from_ref, null, null_mut};
use std::sync::{Arc, Mutex, mpsc::Sender};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT,
    POINT, WPARAM,
};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETFOCUS,
    NIM_SETVERSION, NIN_SELECT, NINF_KEY, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging as wm;
use windows_sys::core::w;

use crate::i18n::{Locale, Message};

use super::{TrayAction, TrayState};

const CLASS: *const u16 = w!("AndroidUsbTray.NotificationWindow");
const TITLE: *const u16 = w!("Android USB Tray");
const ICON_ID: u32 = 1;
const ICON_EVENT: u32 = wm::WM_APP + 1;
const ACTIVATE: u32 = wm::WM_APP + 2;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const ICON_RETRY_TIMER: usize = 1;
const ICON_RETRIES: u8 = 10;

pub struct SingleInstance(HANDLE);

impl SingleInstance {
    pub fn acquire() -> io::Result<Option<Self>> {
        // Local named objects are scoped to the interactive Windows session.
        let name = w!(r"Local\AndroidUsbTray.26207f81-7049-4b5d-b26d-95b43b89ef82");
        let handle = unsafe { CreateMutexW(null(), 0, name) };
        let code = unsafe { GetLastError() };
        if handle.is_null() {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let lock = Self(handle);
        if code == ERROR_ALREADY_EXISTS {
            unsafe {
                let window = wm::FindWindowW(CLASS, TITLE);
                if !window.is_null() {
                    let mut process = 0;
                    if wm::GetWindowThreadProcessId(window, &mut process) != 0 {
                        wm::AllowSetForegroundWindow(process);
                    }
                    wm::PostMessageW(window, ACTIVATE, 0, 0);
                }
            }
            return Ok(None);
        }
        Ok(Some(lock))
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub fn attach_console() {
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

pub fn show_error(locale: Locale, message: &str) {
    message_box(
        null_mut(),
        locale,
        &Message::StartupError.with(message).localized(locale),
    );
}

pub fn run_tray(
    actions: Sender<TrayAction>,
    state: Arc<Mutex<TrayState>>,
    config_path: &Path,
) -> io::Result<()> {
    let taskbar_created = unsafe { wm::RegisterWindowMessageW(w!("TaskbarCreated")) };
    if taskbar_created == 0 {
        return Err(io::Error::last_os_error());
    }
    let tray = TrayWindow {
        actions,
        state,
        config_path,
        taskbar_created,
        version4: Cell::new(false),
        menu_open: Cell::new(false),
        icon_retries: Cell::new(0),
        icon_error: Cell::new(None),
    };
    let result = run_window(&tray);
    let _ = tray.actions.send(TrayAction::Quit);
    result
}

fn run_window(tray: &TrayWindow<'_>) -> io::Result<()> {
    let instance = unsafe { GetModuleHandleW(null()) };
    if instance.is_null() {
        return Err(io::Error::last_os_error());
    }
    let class = wm::WNDCLASSW {
        hInstance: instance,
        lpszClassName: CLASS,
        lpfnWndProc: Some(window_proc),
        ..Default::default()
    };
    if unsafe { wm::RegisterClassW(&class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _registration = WindowClass(instance);

    // A hidden top-level window receives both tray notifications and the
    // TaskbarCreated broadcast after Explorer restarts.
    let hwnd = unsafe {
        wm::CreateWindowExW(
            wm::WS_EX_TOOLWINDOW,
            CLASS,
            TITLE,
            wm::WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            from_ref(tray).cast(),
        )
    };
    if hwnd.is_null() {
        return Err(io::Error::last_os_error());
    }
    let window = Window(hwnd);
    tray.ensure_icon(window.0)?;

    let mut message = wm::MSG::default();
    loop {
        match unsafe { wm::GetMessageW(&mut message, null_mut(), 0, 0) } {
            -1 => return Err(io::Error::last_os_error()),
            0 => return tray.icon_error.take().map_or(Ok(()), Err),
            _ => unsafe {
                wm::TranslateMessage(&message);
                wm::DispatchMessageW(&message);
            },
        }
    }
}

struct WindowClass(HINSTANCE);

impl Drop for WindowClass {
    fn drop(&mut self) {
        unsafe { wm::UnregisterClassW(CLASS, self.0) };
    }
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &icon_data(self.0));
            wm::DestroyWindow(self.0);
        }
    }
}

struct TrayWindow<'a> {
    actions: Sender<TrayAction>,
    state: Arc<Mutex<TrayState>>,
    config_path: &'a Path,
    taskbar_created: u32,
    version4: Cell<bool>,
    menu_open: Cell<bool>,
    icon_retries: Cell<u8>,
    icon_error: Cell<Option<io::Error>>,
}

impl TrayWindow<'_> {
    fn ensure_icon(&self, hwnd: HWND) -> io::Result<()> {
        if self.add_icon(hwnd) {
            self.cancel_icon_retry(hwnd);
        } else {
            // The sign-in entry can run while Explorer is still starting.
            self.icon_retries.set(ICON_RETRIES);
            if unsafe { wm::SetTimer(hwnd, ICON_RETRY_TIMER, 1000, None) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    fn retry_icon(&self, hwnd: HWND) -> io::Result<()> {
        let remaining = self.icon_retries.get();
        if remaining == 0 {
            return Ok(());
        }
        if self.add_icon(hwnd) {
            self.cancel_icon_retry(hwnd);
        } else if remaining == 1 {
            self.cancel_icon_retry(hwnd);
            return Err(io::Error::other(
                Message::TrayUnavailable.localized(self.locale()),
            ));
        } else {
            self.icon_retries.set(remaining - 1);
        }
        Ok(())
    }

    fn cancel_icon_retry(&self, hwnd: HWND) {
        self.icon_retries.set(0);
        unsafe { wm::KillTimer(hwnd, ICON_RETRY_TIMER) };
    }

    fn add_icon(&self, hwnd: HWND) -> bool {
        let mut data = icon_data(hwnd);
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = ICON_EVENT;
        data.hIcon = unsafe { wm::LoadIconW(null_mut(), wm::IDI_APPLICATION) };
        data.szTip = tooltip(self.locale());
        // TaskbarCreated can arrive while an existing notification icon is live.
        if unsafe {
            Shell_NotifyIconW(NIM_ADD, &data) == 0 && Shell_NotifyIconW(NIM_MODIFY, &data) == 0
        } {
            return false;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        self.version4
            .set(unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) } != 0);
        true
    }

    fn finish(&self, result: io::Result<()>) {
        if let Err(err) = result {
            self.icon_error.set(Some(err));
            unsafe { wm::PostQuitMessage(0) };
        }
    }

    fn locale(&self) -> Locale {
        self.state
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .language
            .locale()
    }

    fn open_menu(&self, hwnd: HWND, position: Option<POINT>) {
        // TrackPopupMenu pumps messages. Avoid opening a second menu if the
        // same icon is clicked or another instance requests activation.
        if self.menu_open.replace(true) {
            return;
        }
        let state = self
            .state
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        let locale = state.language.locale();
        let mut icon = icon_data(hwnd);
        icon.uFlags = NIF_TIP | NIF_SHOWTIP;
        icon.szTip = tooltip(locale);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &icon) };
        let result = menu::show(
            hwnd,
            &state,
            locale,
            self.config_path,
            position,
            &self.actions,
        );
        self.menu_open.set(false);
        unsafe { Shell_NotifyIconW(NIM_SETFOCUS, &icon_data(hwnd)) };
        if let Err(err) = result {
            message_box(
                hwnd,
                locale,
                &Message::MenuError.with(err).localized(locale),
            );
        }
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        ..Default::default()
    }
}

fn tooltip(locale: Locale) -> [u16; 128] {
    let mut buffer = [0; 128];
    for (slot, character) in buffer[..127]
        .iter_mut()
        .zip(Message::Product.localized(locale).encode_utf16())
    {
        *slot = character;
    }
    buffer
}

fn message_box(hwnd: HWND, locale: Locale, message: &str) {
    let text: Vec<u16> = message.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = Message::Product
        .localized(locale)
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe {
        wm::MessageBoxW(
            hwnd,
            text.as_ptr(),
            title.as_ptr(),
            wm::MB_OK | wm::MB_ICONERROR,
        )
    };
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == wm::WM_NCCREATE {
        let create = unsafe { &*(lparam as *const wm::CREATESTRUCTW) };
        unsafe { wm::SetWindowLongPtrW(hwnd, wm::GWLP_USERDATA, create.lpCreateParams as isize) };
    }
    // CreateWindowExW receives a TrayWindow reference. Window::drop destroys
    // the window before this callback can outlive that reference.
    let tray = unsafe { wm::GetWindowLongPtrW(hwnd, wm::GWLP_USERDATA) as *const TrayWindow<'_> };
    if let Some(tray) = unsafe { tray.as_ref() } {
        match message {
            ICON_EVENT => {
                let event = lparam as u16 as u32;
                if tray.version4.get() {
                    match event {
                        NIN_SELECT | NIN_KEYSELECT => {
                            let position = POINT {
                                x: wparam as i16 as i32,
                                y: (wparam >> 16) as i16 as i32,
                            };
                            tray.open_menu(hwnd, Some(position));
                        }
                        wm::WM_CONTEXTMENU => tray.open_menu(hwnd, None),
                        _ => {}
                    }
                } else if matches!(event, wm::WM_LBUTTONUP | wm::WM_RBUTTONUP) {
                    tray.open_menu(hwnd, None);
                }
                return 0;
            }
            ACTIVATE => {
                tray.open_menu(hwnd, None);
                return 0;
            }
            wm::WM_TIMER if wparam == ICON_RETRY_TIMER => {
                tray.finish(tray.retry_icon(hwnd));
                return 0;
            }
            wm::WM_CLOSE | wm::WM_ENDSESSION if message == wm::WM_CLOSE || wparam != 0 => {
                unsafe {
                    if tray.menu_open.get() {
                        wm::EndMenu();
                    }
                    wm::PostQuitMessage(0);
                }
                return 0;
            }
            wm::WM_NCDESTROY => unsafe {
                wm::SetWindowLongPtrW(hwnd, wm::GWLP_USERDATA, 0);
            },
            other if other == tray.taskbar_created => {
                tray.finish(tray.ensure_icon(hwnd));
                return 0;
            }
            _ => {}
        }
    }
    unsafe { wm::DefWindowProcW(hwnd, message, wparam, lparam) }
}
