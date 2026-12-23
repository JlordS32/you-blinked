
use std::cell::RefCell;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::clock;
use crate::procs::{Newborns, Proc, Procs};

const FLASH: Duration = Duration::from_secs(5);
const LOOK_EVERY: Duration = Duration::from_millis(15);
const SCAN_EVERY: Duration = Duration::from_secs(3);
const SCAN_EVERY_WITHOUT_NEWBORNS: Duration = Duration::from_millis(100);
const TERMINAL_DELAY: i64 = 6 * clock::SECOND;

const CONSOLE: &str = "ConsoleWindowClass";
const TERMINAL: &str = "CASCADIA_HOSTING_WINDOW_CLASS";

#[derive(Clone, Debug)]
pub struct Sighting {
    pub chain: Vec<Proc>,
    pub at: i64,
    pub lasted: Duration,
    pub sure: bool,
}

struct Open {
    hwnd: HWND,
    class: String,
    pid: u32,
    at: i64,
    since: Instant,
}

pub struct Watcher {
    procs: Arc<Mutex<Procs>>,
    hook: HWINEVENTHOOK,
    open: Vec<Open>,
    seen: Vec<Sighting>,
}

thread_local! {
    static WATCHER: RefCell<Option<Watcher>> = const { RefCell::new(None) };
}

pub fn start() {
    let procs = Arc::new(Mutex::new(Procs::default()));
    procs.lock().unwrap().scan();
    let background = Arc::downgrade(&procs);
    std::thread::spawn(move || keep_up(background));
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let hook = unsafe { SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(on_event), 0, 0, flags) };
    WATCHER.set(Some(Watcher { procs, hook, open: vec![], seen: vec![] }));
}

fn keep_up(procs: Weak<Mutex<Procs>>) {
    let mut newborns = Newborns::new();
    let every = if newborns.is_some() { SCAN_EVERY } else { SCAN_EVERY_WITHOUT_NEWBORNS };
    let mut scanned = None::<Instant>;
    loop {
        let found = newborns.as_mut().map(Newborns::collect).unwrap_or_default();
        let Some(procs) = procs.upgrade() else { return };
        if !found.is_empty() {
            let mut procs = procs.lock().unwrap();
            found.into_iter().for_each(|p| procs.add_newborn(p));
        }
        if scanned.is_none_or(|s| s.elapsed() >= every) {
            procs.lock().unwrap().scan();
            scanned = Some(Instant::now());
        }
        drop(procs);
        std::thread::sleep(LOOK_EVERY);
    }
}

pub fn stop() {
    if let Some(watcher) = WATCHER.take() {
        let _ = unsafe { UnhookWinEvent(watcher.hook) };
    }
}

pub fn check() -> Vec<Sighting> {
    WATCHER.with_borrow_mut(|w| {
        let Some(w) = w else { return vec![] };
        let gone: Vec<HWND> =
            w.open.iter().map(|o| o.hwnd).filter(|&h| unsafe { !IsWindowVisible(h).as_bool() }).collect();
        for hwnd in gone {
            w.vanished(hwnd);
        }
        w.open.retain(|o| o.since.elapsed() < FLASH);
        std::mem::take(&mut w.seen)
    })
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 || hwnd.is_invalid() {
        return;
    }
    WATCHER.with(|w| {
        let Ok(mut w) = w.try_borrow_mut() else { return };
        let Some(w) = w.as_mut() else { return };
        match event {
            EVENT_OBJECT_SHOW => w.appeared(hwnd),
            EVENT_OBJECT_HIDE | EVENT_OBJECT_DESTROY => w.vanished(hwnd),
            _ => {}
        }
    });
}

impl Watcher {
    fn appeared(&mut self, hwnd: HWND) {
        if self.open.iter().any(|o| o.hwnd == hwnd) {
            return;
        }
        let (at, since) = (clock::now(), Instant::now());
        if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            self.already_gone(at);
            return;
        }
        let class = class_of(hwnd);
        if !worth_watching(hwnd, &class) {
            return;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        self.procs.lock().unwrap().scan();
        self.open.push(Open { hwnd, class, pid, at, since });
    }

    fn already_gone(&mut self, at: i64) {
        let procs = self.procs.lock().unwrap();
        let hosts = procs.started_between("conhost.exe", at - clock::SECOND / 2, at);
        let Some(host) = hosts.into_iter().find(|h| !h.command.contains("--headless")) else { return };
        let Some(client) = procs.at(host.parent, host.created) else { return };
        let chain = procs.chain(client);
        self.seen.push(Sighting { chain, at, lasted: Duration::ZERO, sure: false });
    }

    fn vanished(&mut self, hwnd: HWND) {
        let Some(i) = self.open.iter().position(|o| o.hwnd == hwnd) else { return };
        let open = self.open.swap_remove(i);
        let lasted = open.since.elapsed();
        let console = open.class == CONSOLE || open.class == TERMINAL;
        if lasted >= FLASH || (!console && has_another_window(open.pid)) {
            return;
        }
        let procs = self.procs.lock().unwrap();
        let Some((mut proc, sure)) = culprit(&procs, &open) else { return };
        if proc.is("conhost.exe") {
            proc = procs.at(proc.parent, proc.created).unwrap_or(proc);
        }
        let chain = procs.chain(proc);
        self.seen.push(Sighting { chain, at: open.at, lasted, sure });
    }
}

fn culprit<'a>(procs: &'a Procs, open: &Open) -> Option<(&'a Proc, bool)> {
    if open.class == TERMINAL {
        let hosts = procs.started_between("conhost.exe", open.at - TERMINAL_DELAY, open.at + clock::SECOND);
        let mut clients: Vec<&Proc> = hosts
            .into_iter()
            .filter(|h| !h.command.contains("--headless"))
            .filter_map(|h| procs.at(h.parent, h.created))
            .filter(|p| !p.is("WindowsTerminal.exe") && !p.is("OpenConsole.exe"))
            .collect();
        clients.dedup_by_key(|p| p.pid);
        if let Some(first) = clients.first() {
            return Some((first, clients.len() == 1));
        }
    }
    let now = clock::now();
    procs.at(open.pid, now).map(|p| (p, true))
}

fn worth_watching(hwnd: HWND, class: &str) -> bool {
    unsafe {
        if GetAncestor(hwnd, GA_ROOT) != hwnd || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        if class == CONSOLE || class == TERMINAL {
            return true;
        }
        let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| IsWindowVisible(o).as_bool());
        !owned && is_normal(hwnd) && !cloaked(hwnd)
    }
}

fn is_normal(hwnd: HWND) -> bool {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let extra = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        style & WS_CAPTION.0 == WS_CAPTION.0
            && extra & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0
            && r.right - r.left > 40
            && r.bottom - r.top > 20
    }
}

fn cloaked(hwnd: HWND) -> bool {
    let mut value = 0u32;
    let asked = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut value).cast(), 4) };
    asked.is_ok() && value != 0
}

fn class_of(hwnd: HWND) -> String {
    let mut text = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut text) }.max(0) as usize;
    String::from_utf16_lossy(&text[..len])
}

fn has_another_window(pid: u32) -> bool {
    struct Search {
        pid: u32,
        found: bool,
    }
    unsafe extern "system" fn each(hwnd: HWND, search: windows::Win32::Foundation::LPARAM) -> windows::core::BOOL {
        let search = &mut *(search.0 as *mut Search);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        search.found |= pid == search.pid && IsWindowVisible(hwnd).as_bool() && is_normal(hwnd) && !cloaked(hwnd);
        (!search.found).into()
    }
    let mut search = Search { pid, found: false };
    let _ = unsafe { EnumWindows(Some(each), windows::Win32::Foundation::LPARAM(&raw mut search as isize)) };
    search.found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const NEW_CONSOLE: u32 = 0x10;

    fn watch_for(time: Duration) -> Vec<Sighting> {
        let end = Instant::now() + time;
        let mut seen = vec![];
        while Instant::now() < end {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
            }
            seen.extend(check());
            std::thread::sleep(Duration::from_millis(10));
        }
        seen
    }

    fn running_in_wine() -> bool {
        std::env::var("WINEPREFIX").is_ok()
    }

    #[test]
    fn catches_a_real_console_that_flashes() {
        start();
        watch_for(Duration::from_millis(300));
        let me = std::process::id();
        let mut child = Command::new("cmd.exe")
            .args(["/c", "ping -n 2 127.0.0.1 >nul & rem flash-test"])
            .creation_flags(NEW_CONSOLE)
            .spawn()
            .unwrap();
        let seen = watch_for(Duration::from_secs(8));
        child.wait().unwrap();
        stop();
        println!("{seen:#?}");
        let ours = seen.iter().find(|s| s.chain[0].pid == child.id()).expect("the flash was missed");
        let command = &ours.chain[0].command;
        assert!(command.contains("flash-test") || running_in_wine(), "{command}");
        assert_eq!(ours.chain[1].pid, me);
        assert!(ours.lasted < FLASH);
    }

    #[test]
    fn looking_for_newborns_is_cheap() {
        if running_in_wine() {
            return;
        }
        let mut newborns = Newborns::new().expect("NtGetNextProcess is missing");
        let mut child = Command::new("cmd.exe").args(["/c", "rem newborn"]).creation_flags(NEW_CONSOLE).spawn().unwrap();
        let mut found = vec![];
        while child.try_wait().unwrap().is_none() {
            found.extend(newborns.collect());
            std::thread::sleep(LOOK_EVERY);
        }
        found.extend(newborns.collect());
        let ours = found.iter().find(|p| p.pid == child.id()).expect("the newborn was missed");
        assert_eq!(ours.name.to_lowercase(), "cmd.exe");
        println!("caught as {:?}", ours.command);
        let start = Instant::now();
        for _ in 0..100 {
            newborns.collect();
        }
        let each = start.elapsed() / 100;
        println!("one look takes {each:?}");
        assert!(each < Duration::from_millis(1), "one look takes {each:?}");
        let mut procs = Procs::default();
        let start = Instant::now();
        procs.scan();
        println!("one full scan takes {:?}", start.elapsed());
    }
}
