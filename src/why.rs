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
const SCRIPTS: [&str; 10] = [".bat", ".cmd", ".ps1", ".vbs", ".vbe", ".js", ".wsf", ".py", ".pyw", ".sh"];
const SCRIPT_RUNNERS: [&str; 12] = [
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "wscript.exe",
    "cscript.exe",
    "bash.exe",
    "sh.exe",
    "python.exe",
    "pythonw.exe",
    "py.exe",
    "node.exe",
    "mshta.exe",
];

fn is_one_of(proc: &Proc, names: &[&str]) -> bool {
    names.iter().any(|n| proc.is(n))
}

pub fn why(chain: &[Proc], scheduler: Option<u32>) -> (Why, usize) {
    for (i, proc) in chain.iter().enumerate().skip(1) {
        if is_one_of(proc, &MIDDLEMEN) {
            continue;
        }
        let why = if Some(proc.pid) == scheduler {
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

pub fn script(proc: &Proc) -> Option<(String, Option<String>)> {
    if !is_one_of(proc, &SCRIPT_RUNNERS) {
        return None;
    }
    let text = &proc.command;
    let lower = text.to_ascii_lowercase();
    let (start, end) = SCRIPTS
        .iter()
        .flat_map(|ext| lower.match_indices(ext).map(move |(at, _)| (at, at + ext.len())))
        .filter(|&(_, end)| {
            lower[end..].chars().next().is_none_or(|c| c.is_whitespace() || "\"'&|)".contains(c))
        })
        .min()?;
    let quoted = lower[end..].starts_with(['"', '\'']);
    let from = text[..start]
        .rfind(|c: char| "\"'".contains(c) || (!quoted && c.is_whitespace()))
        .map_or(0, |i| i + 1);
    let file = &text[from..end];
    let name = file.rsplit(['\\', '/']).next()?.to_string();
    let is_full = file.get(1..3) == Some(":\\") || file.starts_with("\\\\");
    (name.len() > 3 && !name.starts_with('.')).then(|| (name, is_full.then(|| file.to_string())))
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

    fn run(name: &str, command: &str) -> Option<String> {
        script(&Proc { name: name.into(), command: command.into(), ..Default::default() }).map(|s| s.0)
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
    fn finds_the_script() {
        assert_eq!(
            run("cmd.exe", r#"cmd /c ""C:\My Tools\night update.bat" now""#).unwrap(),
            "night update.bat"
        );
        assert_eq!(run("cmd.exe", r"C:\Windows\system32\cmd.exe /c C:\x\go.CMD").unwrap(), "go.CMD");
        assert_eq!(run("powershell.exe", "powershell -File sync.ps1 -Quiet").unwrap(), "sync.ps1");
        assert_eq!(run("node.exe", "node config.json"), None);
        assert_eq!(run("cmd.exe", "cmd /c ping localhost"), None);
        assert_eq!(run("ping.exe", "ping a.bat"), None);
    }

    #[test]
    fn finds_where_the_script_is() {
        let at = |command: &str| {
            script(&Proc { name: "cmd.exe".into(), command: command.into(), ..Default::default() }).unwrap().1
        };
        assert_eq!(
            at(r#"cmd /c ""C:\My Tools\night update.bat" now""#).unwrap(),
            r"C:\My Tools\night update.bat"
        );
        assert_eq!(at(r"cmd /c C:\x\go.cmd").unwrap(), r"C:\x\go.cmd");
        assert_eq!(at("cmd /c go.cmd"), None);
    }

    #[test]
    fn stems() {
        assert_eq!(stem("Discord.EXE"), "Discord");
        assert_eq!(stem("é"), "é");
    }
}
