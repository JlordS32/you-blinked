use windows::core::{Interface, Result, BSTR, PCWSTR};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
    SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_STATUS_PROCESS,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TaskScheduler, TASK_ACTION_EXEC,
    TASK_ENUM_HIDDEN,
};
use windows::Win32::System::Variant::VARIANT;

use crate::clock;
use crate::procs::Proc;

#[derive(Clone, Debug)]
pub struct Task {
    pub path: String,
    pub about: String,
    pub next: Option<i64>,
    pub sure: bool,
    pub on: bool,
}

const NEAR: i64 = 15 * clock::SECOND;

pub fn scheduler_pid() -> Option<u32> {
    unsafe {
        let manager = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).ok()?;
        let service = OpenServiceW(manager, windows::core::w!("Schedule"), SERVICE_QUERY_STATUS);
        let _ = CloseServiceHandle(manager);
        let service = service.ok()?;
        let mut status = SERVICE_STATUS_PROCESS::default();
        let bytes = std::slice::from_raw_parts_mut((&raw mut status).cast::<u8>(), size_of_val(&status));
        let mut needed = 0;
        let asked = QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO, Some(bytes), &mut needed);
        let _ = CloseServiceHandle(service);
        asked.ok()?;
        (status.dwProcessId != 0).then_some(status.dwProcessId)
    }
}

pub fn with_com<T>(work: impl FnOnce() -> T) -> T {
    let started = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let result = work();
    if started {
        unsafe { CoUninitialize() };
    }
    result
}

pub fn find(proc: &Proc) -> Option<Task> {
    with_com(|| unsafe { search(proc) }.unwrap_or_default())
}

pub fn set_enabled(path: &str, on: bool) -> Result<()> {
    with_com(|| unsafe {
        let task = connect()?.GetFolder(&BSTR::from("\\"))?.GetTask(&BSTR::from(path))?;
        task.SetEnabled(VARIANT_BOOL::from(on))
    })
}

unsafe fn connect() -> Result<ITaskService> {
    let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
    let empty = VARIANT::default();
    service.Connect(&empty, &empty, &empty, &empty)?;
    Ok(service)
}

unsafe fn search(proc: &Proc) -> Result<Option<Task>> {
    let mut folders = vec![connect()?.GetFolder(&BSTR::from("\\"))?];
    let mut best: Option<(Fit, IRegisteredTask)> = None;
    while let Some(folder) = folders.pop() {
        let _ = add_subfolders(&folder, &mut folders);
        let Ok(tasks) = folder.GetTasks(TASK_ENUM_HIDDEN.0) else { continue };
        for i in 1..=tasks.Count().unwrap_or(0) {
            let Ok(task) = tasks.get_Item(&VARIANT::from(i)) else { continue };
            let Some(fit) = fit_of(&task, proc) else { continue };
            if best.as_ref().is_none_or(|(b, _)| fit.score() > b.score()) {
                best = Some((fit, task));
            }
        }
    }
    let Some((fit, task)) = best else { return Ok(None) };
    let mut about = BSTR::new();
    if let Ok(info) = task.Definition().and_then(|d| d.RegistrationInfo()) {
        let _ = info.Description(&mut about);
    }
    let about = about.to_string();
    Ok(Some(Task {
        path: task.Path()?.to_string(),
        about: if about.starts_with("$(") { String::new() } else { about },
        next: task.NextRunTime().ok().and_then(clock::from_ole).filter(|&t| t > clock::now()),
        sure: fit.same_arguments && fit.gap <= NEAR,
        on: task.Enabled().map_or(true, |e| e.as_bool()),
    }))
}

unsafe fn add_subfolders(folder: &ITaskFolder, folders: &mut Vec<ITaskFolder>) -> Result<()> {
    let inside = folder.GetFolders(0)?;
    for i in 1..=inside.Count()? {
        folders.push(inside.get_Item(&VARIANT::from(i))?);
    }
    Ok(())
}

unsafe fn fit_of(task: &IRegisteredTask, proc: &Proc) -> Option<Fit> {
    let actions = task.Definition().ok()?.Actions().ok()?;
    let mut count = 0;
    actions.Count(&mut count).ok()?;
    let gap = task.LastRunTime().ok().and_then(clock::from_ole).map(|t| (t - proc.created).abs());
    (1..=count)
        .filter_map(|i| {
            let action = actions.get_Item(i).ok()?;
            let mut kind = Default::default();
            action.Type(&mut kind).ok()?;
            if kind != TASK_ACTION_EXEC {
                return None;
            }
            let exec: IExecAction = action.cast().ok()?;
            let (mut path, mut args) = (BSTR::new(), BSTR::new());
            exec.Path(&mut path).ok()?;
            let _ = exec.Arguments(&mut args);
            fit(&expand(&path.to_string()), &expand(&args.to_string()), gap, proc)
        })
        .max_by_key(Fit::score)
}

#[derive(Debug, PartialEq)]
struct Fit {
    same_arguments: bool,
    gap: i64,
}

impl Task {
    pub fn name(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or(&self.path)
    }
}

impl Fit {
    fn score(&self) -> (bool, bool, i64) {
        (self.gap <= NEAR, self.same_arguments, -self.gap)
    }
}

fn fit(path: &str, args: &str, gap: Option<i64>, proc: &Proc) -> Option<Fit> {
    let file = tidy(path).rsplit(['\\', '/']).next()?.to_string();
    let name = proc.name.to_lowercase();
    if file != name && format!("{file}.exe") != name {
        return None;
    }
    let args = tidy(args);
    let same_arguments = if args.is_empty() {
        tidy(&proc.command).ends_with(&file) || tidy(&proc.command).ends_with(&name)
    } else {
        tidy(&proc.command).ends_with(&args)
    };
    let gap = gap.unwrap_or(i64::MAX);
    (same_arguments || gap <= NEAR).then_some(Fit { same_arguments, gap })
}

pub fn tidy(text: &str) -> String {
    text.replace('"', "").split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

pub fn expand(text: &str) -> String {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let mut out = vec![0u16; 4096];
    let len = unsafe { ExpandEnvironmentStringsW(PCWSTR(wide.as_ptr()), Some(&mut out)) } as usize;
    if len == 0 || len > out.len() {
        return text.to_string();
    }
    String::from_utf16_lossy(&out[..len - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(name: &str, command: &str) -> Proc {
        Proc { name: name.into(), command: command.into(), ..Default::default() }
    }

    #[test]
    fn matches_program_and_arguments() {
        let run = proc("cmd.exe", r#""C:\Windows\System32\cmd.exe"  /c "C:\a b\go.bat""#);
        assert!(
            fit(r"C:\Windows\System32\cmd.exe", r#"/c "C:\a b\go.bat""#, None, &run).unwrap().same_arguments
        );
        assert!(fit("cmd", r#"/c "C:\a b\go.bat""#, None, &run).unwrap().same_arguments);
        assert_eq!(fit("cmd.exe", "/c other.bat", None, &run), None);
        assert_eq!(fit("cmd.exe", "", None, &run), None);
        assert_eq!(fit("powershell.exe", r#"/c "C:\a b\go.bat""#, Some(0), &run), None);
    }

    #[test]
    fn a_run_at_that_moment_beats_matching_arguments() {
        let run = proc("up.exe", "up.exe /silent");
        let old = fit("up.exe", "/silent", Some(NEAR * 100), &run).unwrap();
        let now = fit("up.exe", "$(Arg0)", Some(clock::SECOND), &run).unwrap();
        assert!(now.score() > old.score());
    }
}
