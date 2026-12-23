use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

use crate::clock;
use crate::procs::Proc;
use crate::tasks::Task;
use crate::watch::Sighting;
use crate::why::{self, Why};

#[derive(Clone, Debug)]
pub struct Report {
    pub id: u64,
    pub name: String,
    pub runner: Option<String>,
    pub why: String,
    pub short: String,
    pub command: String,
    pub trail: String,
    pub path: String,
    pub at: i64,
    pub lasted: Duration,
    pub times: u32,
    pub task_program: Option<Proc>,
    sure: bool,
}

impl Report {
    pub fn new(id: u64, seen: Sighting, scheduler: Option<u32>) -> Self {
        let culprit = &seen.chain[0];
        let friendly = friendly_name(culprit);
        let (name, runner) = match why::script(culprit) {
            Some(script) => (script, Some(friendly)),
            None => (friendly, None),
        };
        let mut task_program = None;
        let (cause, origin) = why::why(&seen.chain, scheduler);
        let (why, short) = match cause {
            Why::Task => {
                task_program = Some(seen.chain[origin - 1].clone());
                ("Task Scheduler ran it. Finding out which task...".into(), "Scheduled task".into())
            }
            Why::Service => {
                ("A Windows service started it in the background.".into(), "Windows service".into())
            }
            Why::Explorer => {
                ("You opened it, or a shortcut or startup item did.".into(), "You or a shortcut".into())
            }
            Why::Windows => ("Windows itself started it.".into(), "Windows".into()),
            Why::App => {
                let app = friendly_name(&seen.chain[origin]);
                (format!("{app} started it."), app)
            }
            Why::ParentGone => (
                "Whatever started it had already closed, so the trail ends here.".into(),
                "Starter already closed".into(),
            ),
        };
        let command = if culprit.command.is_empty() { &culprit.path } else { &culprit.command };
        Report {
            id,
            name,
            runner,
            why,
            short,
            command: if command.is_empty() { culprit.name.clone() } else { command.clone() },
            trail: why::trail(&seen.chain[..=origin]),
            path: culprit.path.clone(),
            at: seen.at,
            lasted: seen.lasted,
            times: 1,
            task_program,
            sure: seen.sure,
        }
    }

    pub fn explain_task(&mut self, task: Option<Task>) {
        self.task_program = None;
        let Some(task) = task else {
            self.why = "Task Scheduler ran it, but Windows won't show me which task.".into();
            return;
        };
        let name = task.path.rsplit('\\').next().unwrap_or(&task.path).to_string();
        self.why = format!(
            "Task Scheduler ran it{} for the task \"{name}\".",
            if task.sure { "" } else { ", most likely" }
        );
        if let Some(next) = task.next {
            self.why += &format!(" It runs again {}.", clock::when(next));
        }
        if !task.about.trim().is_empty() {
            self.why += &format!("\n{}", task.about.trim());
        }
        self.short = format!("Task: {name}");
    }

    pub fn same_program(&self, other: &Report) -> bool {
        self.command == other.command && self.trail == other.trail
    }

    pub fn opening(&self) -> &'static str {
        if self.sure {
            "That was"
        } else {
            "That was most likely"
        }
    }

    pub fn details(&self) -> String {
        let runner = self.runner.as_ref().map(|r| format!(" (run by {r})")).unwrap_or_default();
        let (opening, name, why, facts) = (self.opening(), &self.name, &self.why, self.facts());
        let (path, command, trail) = (&self.path, &self.command, &self.trail);
        format!(
            "{opening} {name}{runner}\r\n{}\r\nOn screen for {facts}\r\n\r\nProgram: {path}\r\nCommand: {command}\r\nStarted by: {trail}\r\n",
            why.replace('\n', "\r\n")
        )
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

pub fn friendly_name(proc: &Proc) -> String {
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

    fn report(scheduler: Option<u32>) -> Report {
        let make = |pid, name: &str, command: &str| Proc {
            pid,
            name: name.into(),
            command: command.into(),
            ..Default::default()
        };
        let chain = vec![make(3, "cmd.exe", "cmd /c go.bat"), make(2, "svchost.exe", "")];
        Report::new(
            1,
            Sighting { chain, at: clock::now(), lasted: Duration::from_millis(420), sure: true },
            scheduler,
        )
    }

    #[test]
    fn names_the_script_and_its_runner() {
        let r = report(None);
        assert_eq!((r.name.as_str(), r.runner.as_deref()), ("go.bat", Some("Command Prompt")));
        assert!(r.facts().starts_with("0.4 s at "));
        assert!(r.task_program.is_none());
    }

    #[test]
    fn explains_the_task() {
        let mut r = report(Some(2));
        assert_eq!(r.task_program.as_ref().unwrap().pid, 3);
        r.explain_task(Some(Task {
            path: r"Acme\Nightly".into(),
            about: "Cleans up.".into(),
            next: None,
            sure: true,
        }));
        assert_eq!(r.why, "Task Scheduler ran it for the task \"Nightly\".\nCleans up.");
        assert_eq!(r.short, "Task: Nightly");
        assert!(r.details().contains("Cleans up.\r\n"));
        assert!(r.details().contains("Started by: svchost.exe  >  cmd.exe"));
    }

    #[test]
    fn reads_descriptions() {
        let root = std::env::var("SystemRoot").unwrap();
        assert!(description(&format!(r"{root}\explorer.exe")).is_some());
        assert_eq!(description(r"C:\nope.exe"), None);
    }
}
