
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::core::PWSTR;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows::Win32::Foundation::{CloseHandle, HANDLE, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

const KEEP_DEAD: Duration = Duration::from_secs(15 * 60);
const DETAIL_TRIES: u8 = 5;

#[repr(C)]
struct RawProcess {
    next: u32,
    threads: u32,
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

#[repr(C)]
struct RawThread {
    _times: [i64; 3],
    _wait: u32,
    _start: usize,
    _pid: usize,
    tid: usize,
    _rest: [u32; 6],
}

const _: () = assert!(size_of::<RawProcess>() == 256 && size_of::<RawThread>() == 80);

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    pub created: i64,
    pub name: String,
    pub path: String,
    pub command: String,
    pub threads: Vec<u32>,
    pub tries: u8,
    pub died: Option<Instant>,
    pub seen: u64,
}

impl Proc {
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }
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
            self.note(&raw, unsafe { at.add(size_of::<RawProcess>()) }.cast());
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

    fn note(&mut self, raw: &RawProcess, threads: *const RawThread) {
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
        if proc.threads.is_empty() {
            proc.threads = (0..raw.threads as usize)
                .map(|i| unsafe { threads.add(i).read_unaligned() }.tid as u32)
                .collect();
        }
        if proc.command.is_empty() && proc.tries < DETAIL_TRIES {
            proc.tries += 1;
            read_details(proc);
        }
    }

    fn bury(&mut self, pid: u32, now: Instant) {
        if let Some(mut proc) = self.live.remove(&pid) {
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

    pub fn by_thread(&self, tid: u32) -> Option<&Proc> {
        self.all().filter(|p| p.threads.contains(&tid)).max_by_key(|p| p.created)
    }

    pub fn started_between(&self, name: &str, from: i64, to: i64) -> Vec<&Proc> {
        let mut found: Vec<_> =
            self.all().filter(|p| p.is(name) && (from..=to).contains(&p.created)).collect();
        found.sort_by_key(|p| std::cmp::Reverse(p.created));
        found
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

fn unicode(text: &UNICODE_STRING) -> String {
    if text.Buffer.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text.Buffer.0, text.Length as usize / 2) })
}

fn read_details(proc: &mut Proc) {
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, proc.pid) }) else {
        return;
    };
    if proc.path.is_empty() {
        proc.path = image_path(handle);
    }
    proc.command = command_line(handle);
    let _ = unsafe { CloseHandle(handle) };
}

fn image_path(handle: HANDLE) -> String {
    let mut text = vec![0u16; 2048];
    let mut len = text.len() as u32;
    match unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut len) } {
        Ok(()) => String::from_utf16_lossy(&text[..len as usize]),
        Err(_) => String::new(),
    }
}

fn command_line(handle: HANDLE) -> String {
    let mut buffer = vec![0u64; 512];
    for _ in 0..2 {
        let mut needed = 0;
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                ProcessCommandLineInformation,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut needed,
            )
        };
        if status.is_ok() {
            return unicode(unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() }).trim().to_string();
        }
        if needed as usize <= buffer.len() * 8 {
            break;
        }
        buffer.resize(needed as usize / 8 + 1, 0);
    }
    String::new()
}
