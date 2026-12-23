use crate::procs::Proc;

#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Task,
    Service,
    Explorer,
    Windows,
    App,
    ParentGone,
}

const MIDDLEMEN: [&str; 11] = [
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "conhost.exe",
    "openconsole.exe",
    "wscript.exe",
    "cscript.exe",
    "bash.exe",
    "sh.exe",
    "py.exe",
    "rundll32.exe",
];
const WINDOWS_HOSTS: [&str; 6] =
    ["svchost.exe", "wmiprvse.exe", "dllhost.exe", "runtimebroker.exe", "wininit.exe", "winlogon.exe"];

fn is_one_of(proc: &Proc, names: &[&str]) -> bool {
    names.iter().any(|n| proc.is(n))
}

pub fn why(chain: &[Proc], scheduler: Option<u32>) -> (Why, usize) {
    for (i, proc) in chain.iter().enumerate().skip(1) {
        if is_one_of(proc, &MIDDLEMEN) && !proc.is_impostor() {
            continue;
        }
        let why = if proc.is_impostor() {
            Why::App
        } else if Some(proc.pid) == scheduler {
            Why::Task
        } else if proc.is("services.exe") {
            Why::Service
        } else if proc.is("explorer.exe") {
            Why::Explorer
        } else if is_one_of(proc, &WINDOWS_HOSTS) {
            Why::Windows
        } else {
            Why::App
        };
        return (why, i);
    }
    (Why::ParentGone, chain.len() - 1)
}

pub fn stem(name: &str) -> &str {
    let cut = name.len().saturating_sub(4);
    match name.get(cut..) {
        Some(ext) if ext.eq_ignore_ascii_case(".exe") => &name[..cut],
        _ => name,
    }
}

pub fn trail(chain: &[Proc]) -> String {
    chain.iter().rev().map(|p| p.name.as_str()).collect::<Vec<_>>().join("  >  ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(names: &[&str]) -> Vec<Proc> {
        let make =
            |(i, n): (usize, &&str)| Proc { pid: i as u32 + 10, name: n.to_string(), ..Default::default() };
        names.iter().enumerate().map(make).collect()
    }

    #[test]
    fn blames_the_program_behind_the_shells() {
        assert_eq!(why(&chain(&["ping.exe", "cmd.exe", "Discord.exe", "explorer.exe"]), None), (Why::App, 2));
        assert_eq!(why(&chain(&["cmd.exe", "explorer.exe"]), None), (Why::Explorer, 1));
        assert_eq!(why(&chain(&["cmd.exe", "services.exe"]), None), (Why::Service, 1));
        assert_eq!(why(&chain(&["cmd.exe", "powershell.exe"]), None), (Why::ParentGone, 1));
    }

    #[test]
    fn task_scheduler_is_told_apart_from_other_svchosts() {
        let chain = chain(&["cmd.exe", "wscript.exe", "svchost.exe", "services.exe"]);
        assert_eq!(why(&chain, Some(12)), (Why::Task, 2));
        assert_eq!(why(&chain, Some(99)), (Why::Windows, 2));
    }

    #[test]
    fn programs_that_borrow_a_windows_name_are_not_windows() {
        for name in ["svchost.exe", "winlogon.exe", "services.exe", "explorer.exe", "cmd.exe"] {
            let mut chain = chain(&["cmd.exe", name, "Discord.exe"]);
            chain[1].path = format!(r"C:\Users\me\AppData\Roaming\{name}");
            assert_eq!(why(&chain, None), (Why::App, 1), "{name}");
            chain[1].path = format!(r"{}\Temp\{name}", std::env::var("SystemRoot").unwrap());
            assert_eq!(why(&chain, None), (Why::App, 1), "{name}");
        }
        let mut chain = chain(&["cmd.exe", "svchost.exe"]);
        chain[1].path = format!(r"{}\System32\svchost.exe", std::env::var("SystemRoot").unwrap());
        assert_eq!(why(&chain, None), (Why::Windows, 1));
    }

    #[test]
    fn stems() {
        assert_eq!(stem("Discord.EXE"), "Discord");
        assert_eq!(stem("é"), "é");
    }
}
