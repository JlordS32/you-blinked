use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;

pub const QUIET: &str = "--quiet";

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const APPROVED: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const RUN_NAME: PCWSTR = w!("YouBlinked");
const OURS: PCWSTR = w!(r"Software\YouBlinked");
const TRAY_HINT: PCWSTR = w!("TrayHintShown");
const NOTIFY: PCWSTR = w!("Notify");
const IGNORED: PCWSTR = w!("Ignored");

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn read(key: PCWSTR, name: PCWSTR, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u16>> {
    let mut size = 0;
    unsafe {
        let asked = RegGetValueW(HKEY_CURRENT_USER, key, name, kind, None, None, Some(&mut size));
        if asked != ERROR_SUCCESS {
            return None;
        }
        let mut data = vec![0u16; size as usize / 2 + 2];
        size = (data.len() * 2) as u32;
        let into = Some(data.as_mut_ptr().cast());
        let asked = RegGetValueW(HKEY_CURRENT_USER, key, name, kind, None, into, Some(&mut size));
        data.truncate(size as usize / 2);
        (asked == ERROR_SUCCESS).then_some(data)
    }
}

fn write(key: PCWSTR, name: PCWSTR, kind: REG_VALUE_TYPE, data: &[u16]) {
    let size = size_of_val(data) as u32;
    let _ =
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, kind.0, Some(data.as_ptr().cast()), size) };
}

fn is_on(name: PCWSTR) -> bool {
    read(OURS, name, RRF_RT_REG_DWORD).is_some_and(|d| d.first() == Some(&1))
}

fn turn(name: PCWSTR, on: bool) {
    write(OURS, name, REG_DWORD, &[on.into(), 0]);
}

pub fn notifies() -> bool {
    is_on(NOTIFY)
}

pub fn notify(on: bool) {
    turn(NOTIFY, on);
}

pub fn first_time_in_tray() -> bool {
    let first = !is_on(TRAY_HINT);
    if first {
        turn(TRAY_HINT, true);
    }
    first
}

pub fn ignored() -> Vec<String> {
    let data = read(OURS, IGNORED, RRF_RT_REG_MULTI_SZ).unwrap_or_default();
    data.split(|&c| c == 0).filter(|t| !t.is_empty()).map(String::from_utf16_lossy).collect()
}

pub fn ignore(keys: &[String]) {
    let mut data: Vec<u16> = keys.iter().flat_map(|k| wide(k)).collect();
    data.push(0);
    write(OURS, IGNORED, REG_MULTI_SZ, &data);
}

pub fn is_in_temp() -> bool {
    std::env::current_exe().is_ok_and(|path| path.starts_with(std::env::temp_dir()))
}

fn start_command() -> Option<String> {
    let path = std::env::current_exe().ok()?;
    Some(format!("\"{}\" {QUIET}", path.display()))
}

pub fn starts_with_windows() -> bool {
    let found = read(RUN, RUN_NAME, RRF_RT_REG_SZ).map(|d| String::from_utf16_lossy(&d));
    found.is_some_and(|f| start_command().as_deref() == Some(f.trim_end_matches('\0')))
        && !is_turned_off(HKEY_CURRENT_USER, APPROVED, "YouBlinked")
}

pub fn start_with_windows(on: bool) {
    if !on {
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME) };
    } else if let Some(command) = start_command() {
        write(RUN, RUN_NAME, REG_SZ, &wide(&command));
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, RUN_NAME) };
    }
}

pub fn is_turned_off(root: HKEY, approvals: PCWSTR, name: &str) -> bool {
    let (mut data, mut size) = ([0u8; 64], 64u32);
    let into = Some(data.as_mut_ptr().cast());
    let name = HSTRING::from(name);
    let asked =
        unsafe { RegGetValueW(root, approvals, &name, RRF_RT_REG_BINARY, None, into, Some(&mut size)) };
    asked == ERROR_SUCCESS && size > 0 && data[0] & 1 == 1
}

pub fn texts_in(root: HKEY, path: PCWSTR) -> Vec<(String, String)> {
    let mut found = vec![];
    let mut key = HKEY::default();
    unsafe {
        if RegOpenKeyExW(root, path, None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return found;
        }
        for i in 0.. {
            let (mut name, mut length) = ([0u16; 512], 512u32);
            let into = Some(PWSTR(name.as_mut_ptr()));
            if RegEnumValueW(key, i, into, &mut length, None, None, None, None) != ERROR_SUCCESS {
                break;
            }
            let name = String::from_utf16_lossy(&name[..length as usize]);
            let (mut data, mut size) = (vec![0u16; 4096], 8192u32);
            let kinds = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
            let into = Some(data.as_mut_ptr().cast());
            let value = HSTRING::from(&name);
            if RegGetValueW(key, None, &value, kinds, None, into, Some(&mut size)) == ERROR_SUCCESS {
                let text = String::from_utf16_lossy(&data[..(size as usize / 2).saturating_sub(1)]);
                found.push((name, text));
            }
        }
        let _ = RegCloseKey(key);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_what_to_ignore() {
        let before = ignored();
        let keys = vec![r"c:\é\a.bat|svchost.exe".to_string(), "b.exe|c.exe".to_string()];
        ignore(&keys);
        assert_eq!(ignored(), keys);
        ignore(&[]);
        assert!(ignored().is_empty());
        ignore(&before);
    }

    #[test]
    fn starts_with_windows_can_be_switched() {
        let before = starts_with_windows();
        start_with_windows(true);
        assert!(starts_with_windows());
        let entries = texts_in(HKEY_CURRENT_USER, RUN);
        assert!(entries.iter().any(|(n, c)| n == "YouBlinked" && c.ends_with(QUIET)));
        let off = [3u16, 0, 0, 0, 0, 0];
        write(APPROVED, RUN_NAME, REG_BINARY, &off);
        assert!(!starts_with_windows());
        start_with_windows(true);
        assert!(starts_with_windows());
        start_with_windows(before);
        assert_eq!(starts_with_windows(), before);
    }
}
