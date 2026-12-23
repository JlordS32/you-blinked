use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ,
    RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub const QUIET: &str = "--quiet";

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const OURS: PCWSTR = w!(r"Software\YouBlinked");
const NAME: PCWSTR = w!("YouBlinked");
const TRAY_HINT: PCWSTR = w!("TrayHintShown");

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn copy(window: HWND, text: &str) -> Result<()> {
    let text = wide(text);
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2)?;
        let to = GlobalLock(memory).cast::<u16>();
        to.copy_from_nonoverlapping(text.as_ptr(), text.len());
        let _ = GlobalUnlock(memory);
        OpenClipboard(Some(window))?;
        let put =
            EmptyClipboard().and_then(|()| SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0))));
        let _ = CloseClipboard();
        put.map(|_| ())
    }
}

pub fn show_in_folder(path: &str) {
    let select = wide(&format!("/select,\"{path}\""));
    unsafe {
        ShellExecuteW(None, None, w!("explorer.exe"), PCWSTR(select.as_ptr()), None, SW_SHOWNORMAL);
    }
}

fn start_command() -> Option<String> {
    let path = std::env::current_exe().ok()?;
    Some(format!("\"{}\" {QUIET}", path.display()))
}

pub fn starts_with_windows() -> bool {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let into = Some(text.as_mut_ptr().cast());
    let found =
        unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, NAME, RRF_RT_REG_SZ, None, into, Some(&mut size)) };
    let length = (size as usize / 2).saturating_sub(1);
    found == ERROR_SUCCESS && start_command().is_some_and(|c| c == String::from_utf16_lossy(&text[..length]))
}

pub fn start_with_windows(on: bool) {
    unsafe {
        if !on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME);
        } else if let Some(command) = start_command() {
            let command = wide(&command);
            let size = (command.len() * 2) as u32;
            let _ =
                RegSetKeyValueW(HKEY_CURRENT_USER, RUN, NAME, REG_SZ.0, Some(command.as_ptr().cast()), size);
        }
    }
}

pub fn first_time_in_tray() -> bool {
    let (mut value, mut size) = (0u32, 4u32);
    let into = Some((&raw mut value).cast());
    unsafe {
        let found =
            RegGetValueW(HKEY_CURRENT_USER, OURS, TRAY_HINT, RRF_RT_REG_DWORD, None, into, Some(&mut size));
        if found == ERROR_SUCCESS && value == 1 {
            return false;
        }
        value = 1;
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            OURS,
            TRAY_HINT,
            REG_DWORD.0,
            Some((&raw const value).cast()),
            4,
        );
    }
    true
}
