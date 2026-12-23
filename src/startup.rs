use std::path::Path;

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

use crate::procs::Proc;
use crate::script;
use crate::settings;
use crate::tasks::{expand, tidy, with_com};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_32: PCWSTR = w!(r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run");

const APPROVED: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");
const APPROVED_32: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32");
const APPROVED_FOLDER: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder");

pub fn find(proc: &Proc) -> Option<String> {
    let entries = [
        (HKEY_CURRENT_USER, RUN, APPROVED),
        (HKEY_LOCAL_MACHINE, RUN, APPROVED),
        (HKEY_LOCAL_MACHINE, RUN_32, APPROVED_32),
    ];
    entries
        .into_iter()
        .flat_map(|(root, key, approvals)| {
            let mut entries = settings::texts_in(root, key);
            entries.retain(|(name, _)| !settings::is_turned_off(root, approvals, name));
            entries
        })
        .find(|(_, command)| is_same(&expand(command), proc))
        .map(|(name, _)| name)
        .or_else(|| with_com(|| in_folders(proc)))
}

fn is_same(entry: &str, proc: &Proc) -> bool {
    let (entry, command) = (tidy(entry), tidy(&proc.command));
    !entry.is_empty() && (entry == command || (!proc.path.is_empty() && entry == tidy(&proc.path)))
}

fn in_folders(proc: &Proc) -> Option<String> {
    [("APPDATA", HKEY_CURRENT_USER), ("ProgramData", HKEY_LOCAL_MACHINE)]
        .into_iter()
        .filter_map(|(variable, root)| Some((std::env::var(variable).ok()?, root)))
        .filter_map(|(folder, root)| {
            let folder = Path::new(&folder).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
            Some(folder.read_dir().ok()?.flatten().map(move |entry| (entry, root)))
        })
        .flatten()
        .filter(|(entry, root)| {
            !settings::is_turned_off(*root, APPROVED_FOLDER, &entry.file_name().to_string_lossy())
        })
        .map(|(entry, _)| entry.path())
        .find(|path| target(path.as_path()).is_some_and(|t| starts(&t, proc)))
        .and_then(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
}

struct Target {
    file: String,
    arguments: String,
}

fn starts(target: &Target, proc: &Proc) -> bool {
    let (file, arguments, command) = (tidy(&target.file), tidy(&target.arguments), tidy(&proc.command));
    if !file.contains('\\') || !file.contains('.') {
        return false;
    }
    if file != tidy(&proc.path) {
        return command.contains(&file);
    }
    if arguments.is_empty() {
        !script::takes_commands(proc) || command == file
    } else {
        command.ends_with(&arguments)
    }
}

fn target(path: &Path) -> Option<Target> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
        return Some(Target { file: path.to_string_lossy().into_owned(), arguments: String::new() });
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path.as_os_str()), STGM_READ).ok()?;
        let (mut file, mut arguments) = ([0u16; 1024], [0u16; 1024]);
        link.GetPath(&mut file, std::ptr::null_mut(), 0).ok()?;
        let _ = link.GetArguments(&mut arguments);
        Some(Target { file: until_zero(&file), arguments: until_zero(&arguments) })
    }
}

fn until_zero(text: &[u16]) -> String {
    let length = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..length])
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
        let link = |file: &str, arguments: &str| Target { file: file.into(), arguments: arguments.into() };
        assert!(starts(&link(r"C:\Apps\Sync.exe", ""), &run));
        assert!(starts(&link(r"C:\Apps\Sync.exe", "--quiet"), &run));
        assert!(!starts(&link(r"C:\Apps\Sync.exe", "--other"), &run));
        assert!(!starts(&link("", ""), &run));
        let shell = |command: &str| Proc {
            name: "cmd.exe".into(),
            path: r"C:\W\cmd.exe".into(),
            command: command.into(),
            ..Default::default()
        };
        assert!(!starts(&link(r"C:\W\cmd.exe", ""), &shell("cmd /c other")));
        assert!(starts(&link(r"C:\W\cmd.exe", "/c a"), &shell("cmd /c a")));
    }
}
