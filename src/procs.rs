use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{s, w, PWSTR};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessBasicInformation, ProcessCommandLineInformation, ProcessImageFileName,
    PROCESSINFOCLASS,
};
use windows::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, NTSTATUS, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING, WAIT_OBJECT_0,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_BASIC_INFORMATION,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};

use crate::clock;

type NextProcess = unsafe extern "system" fn(HANDLE, u32, u32, u32, *mut HANDLE) -> NTSTATUS;

const KEEP_DEAD: Duration = Duration::from_secs(15 * 60);
const MOST_DEAD: usize = 5000;
const LONGEST_COMMAND: usize = 16 * 1024;
const HELPERS: [&str; 2] = ["conhost.exe", "OpenConsole.exe"];
const WINDOWS_PROGRAMS: [&str; 20] = [
    "mshta.exe",
    "taskhostw.exe",
    "lsass.exe",
    "csrss.exe",
    "smss.exe",
    "spoolsv.exe",
    "services.exe",
    "explorer.exe",
    "svchost.exe",
    "wmiprvse.exe",
    "dllhost.exe",
    "runtimebroker.exe",
    "wininit.exe",
    "winlogon.exe",
    "cmd.exe",
    "powershell.exe",
    "conhost.exe",
    "wscript.exe",
    "cscript.exe",
    "rundll32.exe",
];
const WINDOWS_FOLDERS: [&str; 7] = [
    "",
    r"\system32",
    r"\syswow64",
    r"\system32\wbem",
    r"\syswow64\wbem",
    r"\system32\windowspowershell\v1.0",
    r"\syswow64\windowspowershell\v1.0",
];
const DETAIL_TRIES: u8 = 5;

#[repr(C)]
struct RawProcess {
    next: u32,
    _threads: u32,
    _private: [u64; 3],
    created: i64,
    _user: i64,
    _kernel: i64,
    name: UNICODE_STRING,
    _priority: i32,
    pid: usize,
    parent: usize,
    _rest: [u8; 160],
}

const _: () = assert!(size_of::<RawProcess>() == 256);

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    pub created: i64,
    pub name: String,
    pub path: String,
    pub command: String,
    pub tries: u8,
    pub ended: Option<i64>,
    pub handle: Option<Arc<OwnedHandle>>,
    pub died: Option<Instant>,
    pub seen: u64,
}

impl Proc {
    pub fn comes_with_windows(&self) -> bool {
        self.path.to_ascii_lowercase().starts_with(&format!("{}\\", windows_folder()))
    }

    pub fn is_impostor(&self) -> bool {
        if self.path.is_empty() || !WINDOWS_PROGRAMS.iter().any(|n| self.is(n)) {
            return false;
        }
        let path = self.path.to_ascii_lowercase();
        let folder = path.rsplit_once('\\').map_or("", |(folder, _)| folder);
        !WINDOWS_FOLDERS.iter().any(|f| folder == format!("{}{f}", windows_folder()))
    }

    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    pub fn ended(&self) -> Option<i64> {
        let handle = match &self.handle {
            Some(handle) if self.ended.is_none() => HANDLE(handle.as_raw_handle()),
            _ => return self.ended,
        };
        let finished = unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0;
        finished.then(|| times(handle)).flatten().map(|(_, ended)| ended)
    }
}

fn windows_folder() -> &'static str {
    static FOLDER: OnceLock<String> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let mut text = [0u16; 260];
        let length = unsafe { GetSystemWindowsDirectoryW(Some(&mut text)) } as usize;
        String::from_utf16_lossy(&text[..length.min(text.len())]).to_ascii_lowercase()
    })
}

#[derive(Default)]
pub struct Procs {
    live: HashMap<u32, Proc>,
    dead: Vec<Proc>,
    buffer: Vec<u64>,
    round: u64,
}

impl Procs {
    pub fn scan(&mut self) {
        if !self.fill_buffer() {
            return;
        }
        self.round += 1;
        let mut at = self.buffer.as_ptr().cast::<u8>();
        loop {
            let raw = unsafe { at.cast::<RawProcess>().read_unaligned() };
            self.note(&raw);
            if raw.next == 0 {
                break;
            }
            at = unsafe { at.add(raw.next as usize) };
        }
        let round = self.round;
        let now = Instant::now();
        let gone: Vec<u32> = self.live.values().filter(|p| p.seen != round).map(|p| p.pid).collect();
        for pid in gone {
            self.bury(pid, now);
        }
        let too_many = self.dead.len().saturating_sub(MOST_DEAD);
        self.dead.drain(..too_many);
        self.dead.retain(|p| p.died.is_some_and(|d| now - d < KEEP_DEAD));
    }

    fn fill_buffer(&mut self) -> bool {
        if self.buffer.is_empty() {
            self.buffer.resize(64 * 1024, 0);
        }
        for _ in 0..8 {
            let mut needed = 0;
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.buffer.as_mut_ptr().cast::<c_void>(),
                    (self.buffer.len() * 8) as u32,
                    &mut needed,
                )
            };
            if status.is_ok() {
                return true;
            }
            if status != STATUS_INFO_LENGTH_MISMATCH {
                return false;
            }
            let bigger = (needed as usize / 8 + 8 * 1024).max(self.buffer.len() * 2);
            self.buffer.resize(bigger, 0);
        }
        false
    }

    fn note(&mut self, raw: &RawProcess) {
        let pid = raw.pid as u32;
        if self.live.get(&pid).is_some_and(|p| p.created != raw.created) {
            self.bury(pid, Instant::now());
        }
        let round = self.round;
        let proc = self.live.entry(pid).or_insert_with(|| Proc {
            pid,
            parent: raw.parent as u32,
            created: raw.created,
            name: unicode(&raw.name),
            ..Default::default()
        });
        proc.seen = round;
        if proc.command.is_empty() && proc.tries < DETAIL_TRIES {
            proc.tries += 1;
            if let Ok(handle) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
                read_details(proc, handle);
                let _ = unsafe { CloseHandle(handle) };
            }
        }
    }

    pub fn add_newborn(&mut self, mut proc: Proc) {
        if self.live.get(&proc.pid).is_some_and(|p| p.created == proc.created) {
            return;
        }
        self.bury(proc.pid, Instant::now());
        proc.seen = self.round;
        self.live.insert(proc.pid, proc);
    }

    fn bury(&mut self, pid: u32, now: Instant) {
        if let Some(mut proc) = self.live.remove(&pid) {
            proc.ended = proc.ended().or_else(|| Some(clock::now()));
            proc.handle = None;
            proc.died = Some(now);
            self.dead.push(proc);
        }
    }

    fn all(&self) -> impl Iterator<Item = &Proc> {
        self.live.values().chain(self.dead.iter().rev())
    }

    pub fn at(&self, pid: u32, time: i64) -> Option<&Proc> {
        self.all().filter(|p| p.pid == pid && p.created <= time).max_by_key(|p| p.created)
    }

    pub fn started_between(&self, name: &str, from: i64, to: i64) -> Vec<&Proc> {
        let mut found: Vec<_> =
            self.all().filter(|p| p.is(name) && (from..=to).contains(&p.created)).collect();
        found.sort_by_key(|p| std::cmp::Reverse(p.created));
        found
    }

    pub fn living_children(&self, proc: &Proc) -> Vec<u32> {
        let is_child = |p: &&Proc| p.parent == proc.pid && p.created >= proc.created;
        self.live.values().filter(is_child).map(|p| p.pid).collect()
    }

    pub fn chain(&self, proc: &Proc) -> Vec<Proc> {
        let mut chain = vec![proc.clone()];
        while chain.len() < 16 {
            let last = &chain[chain.len() - 1];
            match self.at(last.parent, last.created) {
                Some(parent) if parent.pid > 4 && parent.pid != last.pid => chain.push(parent.clone()),
                _ => break,
            }
        }
        chain
    }
}

pub struct Newborns {
    next: NextProcess,
    last: HANDLE,
}

impl Newborns {
    pub fn new() -> Option<Self> {
        let next = unsafe {
            let address = GetProcAddress(GetModuleHandleW(w!("ntdll.dll")).ok()?, s!("NtGetNextProcess"))?;
            std::mem::transmute::<unsafe extern "system" fn() -> isize, NextProcess>(address)
        };
        let mut newborns = Newborns { next, last: HANDLE::default() };
        while newborns.step() {}
        (!newborns.last.is_invalid()).then_some(newborns)
    }

    fn step(&mut self) -> bool {
        let mut found = HANDLE::default();
        let status = unsafe { (self.next)(self.last, PROCESS_QUERY_LIMITED_INFORMATION.0, 0, 0, &mut found) };
        if status.is_err() || found.is_invalid() {
            return false;
        }
        self.close();
        self.last = found;
        true
    }

    fn close(&self) {
        if !self.last.is_invalid() {
            let _ = unsafe { CloseHandle(self.last) };
        }
    }

    pub fn collect(&mut self) -> Vec<Proc> {
        let mut found = vec![];
        while self.step() {
            found.extend(describe(self.last));
        }
        found
    }
}

impl Drop for Newborns {
    fn drop(&mut self) {
        self.close();
    }
}

fn times(handle: HANDLE) -> Option<(i64, i64)> {
    let mut times = [FILETIME::default(); 4];
    let [created, ended, kernel, user] = &mut times;
    unsafe { GetProcessTimes(handle, created, ended, kernel, user) }.ok()?;
    Some((clock::join(times[0]), clock::join(times[1])))
}

fn describe(handle: HANDLE) -> Option<Proc> {
    let mut basic = PROCESS_BASIC_INFORMATION::default();
    let size = size_of_val(&basic) as u32;
    let asked = (&raw mut basic).cast();
    unsafe { NtQueryInformationProcess(handle, ProcessBasicInformation, asked, size, &mut 0) }.ok().ok()?;
    let mut proc = Proc {
        pid: basic.UniqueProcessId as u32,
        parent: basic.InheritedFromUniqueProcessId as u32,
        created: times(handle)?.0,
        ..Default::default()
    };
    read_details(&mut proc, handle);
    let path =
        if proc.path.is_empty() { text_about(handle, ProcessImageFileName) } else { proc.path.clone() };
    proc.name = path.rsplit('\\').next()?.to_string();
    if HELPERS.iter().any(|h| proc.is(h)) {
        proc.handle = keep_open(proc.pid);
    }
    (!proc.name.is_empty()).then_some(proc)
}

fn keep_open(pid: u32) -> Option<Arc<OwnedHandle>> {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let handle = unsafe { OpenProcess(rights, false, pid) }.ok()?;
    Some(Arc::new(unsafe { OwnedHandle::from_raw_handle(handle.0) }))
}

fn unicode(text: &UNICODE_STRING) -> String {
    if text.Buffer.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text.Buffer.0, text.Length as usize / 2) })
}

fn read_details(proc: &mut Proc, handle: HANDLE) {
    if proc.path.is_empty() {
        proc.path = image_path(handle);
    }
    proc.command = command_line(handle);
}

fn image_path(handle: HANDLE) -> String {
    let mut text = vec![0u16; 2048];
    let mut len = text.len() as u32;
    match unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut len)
    } {
        Ok(()) => String::from_utf16_lossy(&text[..len as usize]),
        Err(_) => String::new(),
    }
}

fn command_line(handle: HANDLE) -> String {
    let text = text_about(handle, ProcessCommandLineInformation);
    text.trim().chars().take(LONGEST_COMMAND).collect()
}

fn text_about(handle: HANDLE, what: PROCESSINFOCLASS) -> String {
    let mut buffer = vec![0u64; 512];
    for _ in 0..2 {
        let mut needed = 0;
        let size = (buffer.len() * 8) as u32;
        let status =
            unsafe { NtQueryInformationProcess(handle, what, buffer.as_mut_ptr().cast(), size, &mut needed) };
        if status.is_ok() {
            return unicode(unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() });
        }
        if needed <= size {
            break;
        }
        buffer.resize(needed as usize / 8 + 1, 0);
    }
    String::new()
}
