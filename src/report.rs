use std::path::Path;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

use crate::clock;
use crate::decode;
use crate::keeper::Sighting;
use crate::procs::Proc;
use crate::script;
use crate::signature::{self, Signature};
use crate::startup;
use crate::tasks::{tidy, Task};
use crate::why::{self, Why};

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub id: u64,
    pub key: String,
    pub name: String,
    pub runner: Option<String>,
    pub why: String,
    pub short: String,
    pub maker: String,
    pub rhythm: String,
    pub command: String,
    pub decoded: Option<String>,
    pub trail: String,
    pub path: String,
    pub starter: String,
    pub searching: bool,
    pub script: Option<String>,
    pub at: i64,
    pub lasted: Duration,
    pub times: u32,
    pub task: Option<Task>,
    pub sure: bool,
}

impl Report {
    pub fn new(id: u64, seen: Sighting, scheduler: Option<u32>) -> (Self, Option<Proc>) {
        let culprit = &seen.chain[0];
        let friendly = friendly_name(culprit);
        let found = script::of(culprit);
        let runner = found.is_some().then(|| friendly.clone());
        let (name, script) = match found {
            Some(script) => (script.name, script.path),
            None => (friendly, None),
        };
        let (cause, origin) = why::why(&seen.chain, scheduler);
        let first = &seen.chain[origin.saturating_sub(1)];
        let mut task_program = None;
        let (why, short) = match cause {
            Why::Task => {
                task_program = Some(first.clone());
                ("Task Scheduler ran it. Finding out which task...".into(), "Scheduled task".into())
            }
            Why::Service => {
                ("A Windows service started it in the background.".into(), "Windows service".into())
            }
            Why::Explorer => match startup::find(first) {
                Some(entry) => (
                    format!("It is set to start by itself when you sign in. The startup item is called \"{entry}\"."),
                    format!("Startup: {entry}"),
                ),
                None => ("You opened it, or a shortcut did.".into(), "You or a shortcut".into()),
            },
            Why::Windows => through_windows(&seen.chain[origin].name),
            Why::App if seen.chain[origin].is_impostor() => {
                let Proc { name, path, .. } = &seen.chain[origin];
                (format!("A program called {name} started it, but it is not the one that comes with Windows. Its file is {path}"), format!("Not Windows' {name}"))
            }
            Why::App => {
                let app = friendly_name(&seen.chain[origin]);
                (format!("{app} started it."), app)
            }
            Why::ParentGone => (
                "Whatever started it had already closed, so the trail ends here.".into(),
                "Starter already closed".into(),
            ),
        };
        let maker = if runner.is_some() && !culprit.is_impostor() { String::new() } else { maker(culprit) };
        let command = if culprit.command.is_empty() { &culprit.path } else { &culprit.command };
        let what = script.as_ref().filter(|_| runner.is_some()).unwrap_or(&culprit.path);
        let what = if what.is_empty() { &name } else { what };
        let mut key = format!("{what}|{name}|{}", seen.chain[origin].name).to_lowercase();
        if script.is_none() && (script::takes_commands(culprit) || culprit.comes_with_windows()) {
            key += &format!("|{:016x}", fingerprint(&tidy(&culprit.command)));
        }
        let report = Report {
            id,
            key,
            name: name.clone(),
            runner,
            why,
            short,
            maker,
            command: if command.is_empty() { culprit.name.clone() } else { command.clone() },
            decoded: decode::hidden_powershell(culprit),
            trail: why::trail(&seen.chain[..=origin]),
            path: culprit.path.clone(),
            starter: seen.chain[origin].path.clone(),
            searching: task_program.is_some(),
            script: script.filter(|s| Path::new(s).exists()),
            at: seen.at,
            lasted: seen.lasted,
            times: 1,
            sure: seen.sure,
            ..Default::default()
        };
        (report, task_program)
    }

    pub fn unknown(id: u64, at: i64, lasted: Duration) -> Self {
        Report {
            id,
            name: "too quick to name".into(),
            why: "A window flashed, but its program closed before I could read its name.".into(),
            short: "Unknown".into(),
            at,
            lasted,
            times: 1,
            sure: true,
            ..Default::default()
        }
    }

    pub fn explain_task(&mut self, task: Option<Task>) {
        self.searching = false;
        let Some(task) = task else {
            self.why = "Task Scheduler ran it, but Windows won't show me which task.".into();
            return;
        };
        let name = task.name().to_string();
        let guess = if task.sure { "" } else { ", most likely" };
        self.why = format!("Task Scheduler ran it{guess} for the task \"{name}\".");
        match task.next {
            _ if !task.on => self.why += " The task is turned off now.",
            Some(next) => self.why += &format!(" It runs again {}.", clock::when(next)),
            None => {}
        }
        if !task.about.trim().is_empty() {
            self.why += &format!("\n{}", task.about.trim());
        }
        self.short = format!("Task: {name}");
        self.task = Some(task);
    }

    pub fn compare_with(&mut self, earlier: &[Report]) {
        if self.key.is_empty() {
            return;
        }
        let mut times: Vec<i64> = earlier.iter().filter(|r| r.key == self.key).map(|r| r.at).collect();
        times.push(self.at);
        self.times = times.len() as u32;
        self.rhythm = rhythm(&times).map(|r| format!("Comes back about every {r}.")).unwrap_or_default();
    }

    pub fn opening(&self) -> &'static str {
        if self.sure {
            "That was"
        } else {
            "That was most likely"
        }
    }

    pub fn headline(&self) -> String {
        format!("{} {}", self.opening(), self.name)
    }

    pub fn file(&self) -> &str {
        self.script.as_ref().unwrap_or(&self.path)
    }

    pub fn notes(&self) -> String {
        [self.maker.as_str(), self.rhythm.as_str()].join(" ").trim().to_string()
    }

    pub fn shown_command(&self) -> String {
        match &self.decoded {
            Some(decoded) => format!("Hidden command: {decoded}"),
            None => self.command.clone(),
        }
    }

    pub fn details(&self) -> String {
        let runner = self.runner.as_ref().map(|r| format!(" (run by {r})")).unwrap_or_default();
        let mut text = format!("{}{runner}\n{}\n", self.headline(), self.why);
        if !self.notes().is_empty() {
            text += &format!("{}\n", self.notes());
        }
        text += &format!("On screen for {}\n\n", self.facts());
        if let Some(script) = &self.script {
            text += &format!("Script: {script}\n");
        }
        if !self.path.is_empty() {
            text += &format!("Program: {}\n", self.path);
        }
        if !self.command.is_empty() {
            text += &format!("Command: {}\n", self.command);
        }
        if let Some(decoded) = &self.decoded {
            text += &format!("Hidden command: {decoded}\n");
        }
        if let Some(task) = &self.task {
            text += &format!("Task: {}\n", task.path);
        }
        if !self.starter.is_empty() && self.starter != self.path {
            text += &format!("Started by: {}\n", self.starter);
        }
        if !self.trail.is_empty() {
            text += &format!("How it started: {}\n", self.trail);
        }
        text.replace('\n', "\r\n")
    }

    pub fn facts(&self) -> String {
        let lasted = match self.lasted.as_secs_f32() {
            s if s < 0.1 => "under 0.1 s".to_string(),
            s => format!("{s:.1} s"),
        };
        let mut facts = format!("{lasted} at {}", clock::time_of_day(self.at));
        if self.times > 1 {
            facts += &format!(", seen {} times", self.times);
        }
        facts
    }
}

fn through_windows(host: &str) -> (String, String) {
    let words = match host.to_ascii_lowercase().as_str() {
        "wininit.exe" | "winlogon.exe" => "Windows itself started it.",
        "wmiprvse.exe" => {
            "It was started through Windows' management service (WMI). Another program may have asked for it, and Windows doesn't say which."
        }
        _ => {
            "It was started through a Windows service. Another program may have asked for it, and Windows doesn't say which."
        }
    };
    (words.into(), "Through Windows".into())
}

fn maker(proc: &Proc) -> String {
    if proc.is_impostor() {
        return format!("Not the {} that comes with Windows. Its file is {}", proc.name, proc.path);
    }
    match signature::of(&proc.path) {
        Some(Signature::By(_)) if script::is_windows_shell(proc) => {
            format!("{} itself is part of Windows. What matters is the command below.", friendly_name(proc))
        }
        Some(Signature::By(who)) => format!("Signed by {who}."),
        Some(Signature::Missing) => "Not signed, so there is no proof of who made it.".into(),
        Some(Signature::Unconfirmed) => "It has a signature, but Windows could not confirm it.".into(),
        None => String::new(),
    }
}

fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn rhythm(times: &[i64]) -> Option<String> {
    let gaps: Vec<i64> = times.windows(2).map(|t| (t[1] - t[0]) / clock::SECOND).collect();
    let (least, most) = (*gaps.iter().min()?, *gaps.iter().max()?);
    if gaps.len() < 2 || least < 5 || most * 4 > least * 5 {
        return None;
    }
    let average = gaps.iter().sum::<i64>() / gaps.len() as i64;
    let round = |unit: i64| (average + unit / 2) / unit;
    Some(match average {
        ..90 => format!("{average} seconds"),
        90..5400 => format!("{} minutes", round(60)),
        _ => format!("{} hours", round(3600)),
    })
}

pub fn friendly_name(proc: &Proc) -> String {
    if proc.is_impostor() {
        return proc.name.clone();
    }
    match proc.name.to_ascii_lowercase().as_str() {
        "cmd.exe" => "Command Prompt".into(),
        "powershell.exe" | "pwsh.exe" => "PowerShell".into(),
        "wscript.exe" | "cscript.exe" => "Windows Script Host".into(),
        _ => description(&proc.path).unwrap_or_else(|| why::stem(&proc.name).to_string()),
    }
}

fn description(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let path = PCWSTR(path.as_ptr());
    unsafe {
        let size = GetFileVersionInfoSizeW(path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(path, None, size, data.as_mut_ptr().cast()).ok()?;
        let (mut found, mut len) = (std::ptr::null_mut(), 0);
        let block = data.as_ptr().cast();
        if !VerQueryValueW(block, w!("\\VarFileInfo\\Translation"), &mut found, &mut len).as_bool() || len < 4
        {
            return None;
        }
        let language = std::slice::from_raw_parts(found.cast::<u16>(), 2);
        let key = format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription\0", language[0], language[1]);
        let key: Vec<u16> = key.encode_utf16().collect();
        if !VerQueryValueW(block, PCWSTR(key.as_ptr()), &mut found, &mut len).as_bool() || len < 2 {
            return None;
        }
        let text = std::slice::from_raw_parts(found.cast::<u16>(), len as usize);
        let text = String::from_utf16_lossy(text);
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(scheduler: Option<u32>) -> (Report, Option<Proc>) {
        let make = |pid, name: &str, command: &str| Proc {
            pid,
            name: name.into(),
            command: command.into(),
            ..Default::default()
        };
        let chain = vec![make(3, "cmd.exe", "cmd /c go.bat"), make(2, "svchost.exe", "")];
        let seen = Sighting { chain, at: clock::now(), lasted: Duration::from_millis(420), sure: true };
        Report::new(1, seen, scheduler)
    }

    #[test]
    fn names_the_script_and_its_runner() {
        let (r, task_program) = report(None);
        assert_eq!((r.name.as_str(), r.runner.as_deref()), ("go.bat", Some("Command Prompt")));
        assert!(r.facts().starts_with("0.4 s at "));
        assert!(task_program.is_none());
    }

    #[test]
    fn different_commands_are_different_things() {
        let key = |command: &str| {
            let shell =
                Proc { pid: 3, name: "powershell.exe".into(), command: command.into(), ..Default::default() };
            let chain = vec![shell, Proc { pid: 2, name: "svchost.exe".into(), ..Default::default() }];
            let seen = Sighting { chain, at: 0, lasted: Duration::ZERO, sure: true };
            Report::new(1, seen, Some(2)).0.key
        };
        assert_ne!(key("powershell Get-Date"), key("powershell -w hidden -enc AAAA"));
        assert_eq!(key("powershell  Get-Date"), key("powershell Get-Date"));
        assert!(!key("powershell -p secret").contains("secret"));
        let reg = |command: &str| {
            let path = format!(r"{}\System32\reg.exe", std::env::var("SystemRoot").unwrap());
            let proc =
                Proc { pid: 3, name: "reg.exe".into(), path, command: command.into(), ..Default::default() };
            let seen = Sighting { chain: vec![proc], at: 0, lasted: Duration::ZERO, sure: true };
            Report::new(1, seen, None).0.key
        };
        assert_ne!(reg("reg add A"), reg("reg delete B"));
    }

    #[test]
    fn points_out_programs_that_borrow_a_windows_name() {
        let fake = |pid, name: &str| Proc {
            pid,
            name: name.into(),
            path: format!(r"C:\Odd\{name}"),
            ..Default::default()
        };
        let chain = vec![fake(3, "powershell.exe"), fake(2, "svchost.exe")];
        let seen = Sighting { chain, at: 0, lasted: Duration::ZERO, sure: true };
        let r = Report::new(1, seen, None).0;
        assert_eq!(r.name, "powershell.exe");
        assert!(
            r.why.contains("not the one that comes with Windows") && r.why.contains(r"C:\Odd\svchost.exe")
        );
        assert!(r.maker.starts_with("Not the powershell.exe"));
        assert!(r.details().contains(r"Started by: C:\Odd\svchost.exe"));
    }

    #[test]
    fn explains_the_task() {
        let (mut r, task_program) = report(Some(2));
        assert_eq!(task_program.unwrap().pid, 3);
        let path = r"\Acme\Nightly".to_string();
        let mut task = Task { path, about: "Cleans up.".into(), next: None, sure: true, on: true };
        r.explain_task(Some(task.clone()));
        assert_eq!(r.why, "Task Scheduler ran it for the task \"Nightly\".\nCleans up.");
        assert_eq!(r.short, "Task: Nightly");
        assert!(r.details().contains("Cleans up.\r\n"));
        assert!(r.details().contains("How it started: svchost.exe  >  cmd.exe"));
        task.on = false;
        r.explain_task(Some(task));
        assert!(r.why.contains("turned off now"));
    }

    #[test]
    fn hears_a_rhythm() {
        let at =
            |minutes: &[i64]| rhythm(&minutes.iter().map(|m| m * 60 * clock::SECOND).collect::<Vec<_>>());
        assert_eq!(at(&[0, 10, 20, 31]).as_deref(), Some("10 minutes"));
        assert_eq!(at(&[0, 60, 120]).as_deref(), Some("60 minutes"));
        assert_eq!(at(&[0, 180, 360]).as_deref(), Some("3 hours"));
        assert_eq!(at(&[0, 10]), None);
        assert_eq!(at(&[0, 10, 50]), None);
    }

    #[test]
    fn reads_descriptions() {
        let root = std::env::var("SystemRoot").unwrap();
        assert!(description(&format!(r"{root}\explorer.exe")).is_some());
        assert_eq!(description(r"C:\nope.exe"), None);
    }
}
