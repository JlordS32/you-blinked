use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::settings;

pub const MESSAGE: u32 = WM_APP + 1;
pub const OPEN: usize = 1;
pub const QUIT: usize = 2;
pub const START_WITH_WINDOWS: usize = 3;
pub const NOTIFY: usize = 4;
pub const FORGET_IGNORED: usize = 5;

fn data(window: HWND, icon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: MESSAGE,
        hIcon: icon,
        ..Default::default()
    };
    fill(&mut data.szTip, tip);
    data
}

fn fill(space: &mut [u16], text: &str) {
    let end = space.len() - 1;
    for (to, from) in space[..end].iter_mut().zip(text.encode_utf16()) {
        *to = from;
    }
}

pub fn say(window: HWND, title: &str, words: &str) {
    let mut data = data(window, HICON::default(), "");
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO;
    fill(&mut data.szInfoTitle, title);
    fill(&mut data.szInfo, words);
    let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
}

pub fn show(window: HWND, icon: HICON, tip: &str) {
    let data = data(window, icon, tip);
    unsafe {
        if !Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
            let _ = Shell_NotifyIconW(NIM_ADD, &data);
        }
    }
}

pub fn remove(window: HWND) {
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &data(window, HICON::default(), "")) };
}

pub fn menu(window: HWND, ignored: usize) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        let _ = AppendMenuW(menu, MF_STRING, OPEN, w!("Open"));
        let tick = |on| MF_STRING | if on { MF_CHECKED } else { MF_UNCHECKED };
        let starts = tick(settings::starts_with_windows());
        let _ = AppendMenuW(menu, starts, START_WITH_WINDOWS, w!("Start with Windows"));
        let _ = AppendMenuW(menu, tick(settings::notifies()), NOTIFY, w!("Tell me about each flash"));
        if ignored > 0 {
            let words = HSTRING::from(format!("Stop ignoring {ignored}"));
            let _ = AppendMenuW(menu, MF_STRING, FORGET_IGNORED, &words);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Quit"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(window);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
        picked.0 as usize
    }
}
