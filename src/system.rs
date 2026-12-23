use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GlobalFree, E_FAIL, HANDLE, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{ShellExecuteExW, ShellExecuteW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

pub fn copy(window: HWND, text: &str) -> Result<()> {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        OpenClipboard(Some(window))?;
        let put = put_text(&text);
        let _ = CloseClipboard();
        put
    }
}

unsafe fn put_text(text: &[u16]) -> Result<()> {
    EmptyClipboard()?;
    let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(text))?;
    let to = GlobalLock(memory).cast::<u16>();
    let put = if to.is_null() {
        Err(E_FAIL.into())
    } else {
        to.copy_from_nonoverlapping(text.as_ptr(), text.len());
        let _ = GlobalUnlock(memory);
        SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(memory.0))).map(|_| ())
    };
    if put.is_err() {
        let _ = GlobalFree(Some(memory));
    }
    put
}

pub fn show_in_folder(path: &str) {
    let select = HSTRING::from(format!("/select,\"{path}\""));
    unsafe {
        ShellExecuteW(None, None, w!("explorer.exe"), &select, None, SW_SHOWNORMAL);
    }
}

pub fn run_as_admin(arguments: &str) -> Result<()> {
    let us = HSTRING::from(std::env::current_exe().map_err(|_| E_FAIL)?.as_os_str());
    let arguments = HSTRING::from(arguments);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(us.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info)?;
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        let asked = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        asked?;
        if code == 0 {
            Ok(())
        } else {
            Err(E_FAIL.into())
        }
    }
}
