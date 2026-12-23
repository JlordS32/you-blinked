use std::path::Path;

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

use crate::procs::Proc;
use crate::settings;
use crate::tasks::{expand, tidy, with_com};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_32: PCWSTR = w!(r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run");

pub fn find(proc: &Proc) -> Option<String> {
    let entries = [(HKEY_CURRENT_USER, RUN), (HKEY_LOCAL_MACHINE, RUN), (HKEY_LOCAL_MACHINE, RUN_32)];
    entries
        .into_iter()
        .flat_map(|(root, key)| settings::texts_in(root, key))
        .find(|(_, command)| is_same(&expand(command), proc))
        .map(|(name, _)| name)
        .or_else(|| with_com(|| in_folders(proc)))
}

fn is_same(entry: &str, proc: &Proc) -> bool {
    let (entry, command) = (tidy(entry), tidy(&proc.command));
    !entry.is_empty() && (entry == command || (!proc.path.is_empty() && entry == tidy(&proc.path)))
}

fn in_folders(proc: &Proc) -> Option<String> {
    ["APPDATA", "ProgramData"]
        .iter()
        .filter_map(|root| std::env::var(root).ok())
        .filter_map(|root| {
            Path::new(&root).join(r"Microsoft\Windows\Start Menu\Programs\Startup").read_dir().ok()
        })
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| target(path.as_path()).is_some_and(|t| starts(&t, proc)))
        .and_then(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
}

fn starts(target: &str, proc: &Proc) -> bool {
    let target = tidy(target);
    let is_file = target.contains('\\') && target.contains('.');
    is_file && (target == tidy(&proc.path) || tidy(&proc.command).contains(&target))
}

fn target(path: &Path) -> Option<String> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
        return Some(path.to_string_lossy().into_owned());
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path.as_os_str()), STGM_READ).ok()?;
        let mut text = [0u16; 1024];
        link.GetPath(&mut text, std::ptr::null_mut(), 0).ok()?;
        let length = text.iter().position(|&c| c == 0)?;
        Some(String::from_utf16_lossy(&text[..length]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_startup_entries() {
        let run = Proc {
            path: r"C:\Apps\Sync.exe".into(),
            command: r#""C:\Apps\Sync.exe" --quiet"#.into(),
            ..Default::default()
        };
        assert!(is_same(r#""C:\apps\sync.exe" --quiet"#, &run));
        assert!(!is_same(r"C:\Apps\Other.exe", &run));
        assert!(!is_same("", &run));
        assert!(starts(r"C:\Apps\Sync.exe", &run));
        assert!(!starts("", &run));
    }
}
