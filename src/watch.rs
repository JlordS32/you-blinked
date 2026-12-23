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
const SECOND_LOOK: Duration = Duration::from_millis(1000);
const TERMINAL_DELAY: i64 = 8 * clock::SECOND;
const HANDOFF_DELAY: i64 = 3 * clock::SECOND;

const CONSOLE: &str = "ConsoleWindowClass";
const TERMINAL: &str = "CASCADIA_HOSTING_WINDOW_CLASS";

#[derive(Clone, Debug)]
pub struct Sighting {
    pub chain: Vec<Proc>,
    pub at: i64,
    pub lasted: Duration,
    pub sure: bool,
}

#[derive(Clone)]
struct Open {
    hwnd: HWND,
    class: String,
    pid: u32,
    at: i64,
    since: Instant,
}

struct Gone {
    open: Open,
    lasted: Duration,
    since: Instant,
}

pub struct Watcher {
    procs: Arc<Mutex<Procs>>,
    hook: HWINEVENTHOOK,
    open: Vec<Open>,
    gone: Vec<Gone>,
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
    let hook = unsafe {
        SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(on_event), 0, 0, flags)
    };
    WATCHER.set(Some(Watcher { procs, hook, open: vec![], gone: vec![], seen: vec![] }));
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
        w.look_again();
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
        let class = class_of(hwnd);
        if !worth_watching(hwnd, &class) {
            return;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        self.procs.lock().unwrap().scan();
        self.open.push(Open { hwnd, class, pid, at, since });
    }

    fn vanished(&mut self, hwnd: HWND) {
        let Some(i) = self.open.iter().position(|o| o.hwnd == hwnd) else { return };
        let open = self.open.swap_remove(i);
        let lasted = open.since.elapsed();
        if lasted < FLASH {
            self.gone.push(Gone { open, lasted, since: Instant::now() });
        }
    }

    fn look_again(&mut self) {
        let is_due = |g: &Gone| g.open.is_console() || g.since.elapsed() >= SECOND_LOOK;
        let (due, wait) = std::mem::take(&mut self.gone).into_iter().partition(is_due);
        self.gone = wait;
        for Gone { open, lasted, .. } in due {
            let still_there = if open.is_console() {
                unsafe { IsWindowVisible(open.hwnd) }.as_bool()
            } else {
                has_a_window(open.pid)
            };
            if still_there {
                continue;
            }
            let mut procs = self.procs.lock().unwrap();
            procs.scan();
            let Some((proc, sure)) = culprit(&procs, &open.class, open.pid, open.at) else { continue };
            if !open.is_console() && proc.is("explorer.exe") {
                continue;
            }
            let chain = procs.chain(proc);
            self.seen.push(Sighting { chain, at: open.at, lasted, sure });
        }
    }
}

impl Open {
    fn is_console(&self) -> bool {
        self.class == CONSOLE || self.class == TERMINAL
    }
}

fn culprit<'a>(procs: &'a Procs, class: &str, pid: u32, at: i64) -> Option<(&'a Proc, bool)> {
    if class == TERMINAL {
        if let Some(found) = handed_to_terminal(procs, at) {
            return Some(found);
        }
    }
    let owner = procs.at(pid, at)?;
    if owner.is("conhost.exe") {
        return Some((procs.at(owner.parent, owner.created).unwrap_or(owner), true));
    }
    Some((owner, true))
}

fn handed_to_terminal(procs: &Procs, at: i64) -> Option<(&Proc, bool)> {
    let is_handoff = |p: &&Proc| !procs.at(p.parent, p.created).is_some_and(|q| q.is("WindowsTerminal.exe"));
    let receiver =
        procs.started_between("OpenConsole.exe", at - TERMINAL_DELAY, at).into_iter().find(is_handoff)?;
    let mut clients: Vec<&Proc> = procs
        .started_between("conhost.exe", receiver.created - HANDOFF_DELAY, receiver.created)
        .into_iter()
        .filter(|h| !h.command.contains("--headless"))
        .filter_map(|h| procs.at(h.parent, h.created))
        .collect();
    if clients.iter().any(|p| p.is_dead()) {
        clients.retain(|p| p.is_dead());
    }
    clients.first().map(|first| (*first, clients.len() == 1))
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

fn has_a_window(pid: u32) -> bool {
    struct Search {
        pid: u32,
        found: bool,
    }
    unsafe extern "system" fn each(
        hwnd: HWND,
        search: windows::Win32::Foundation::LPARAM,
    ) -> windows::core::BOOL {
        let search = &mut *(search.0 as *mut Search);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        search.found |=
            pid == search.pid && IsWindowVisible(hwnd).as_bool() && is_normal(hwnd) && !cloaked(hwnd);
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

    fn born(procs: &mut Procs, pid: u32, parent: u32, name: &str, tenths: i64) {
        let created = tenths * clock::SECOND / 10;
        procs.add_newborn(Proc { pid, parent, created, name: name.into(), ..Default::default() });
    }

    fn blamed(procs: &Procs, tenths: i64) -> (String, bool) {
        let (proc, sure) = culprit(procs, TERMINAL, 5, tenths * clock::SECOND / 10).unwrap();
        (proc.name.clone(), sure)
    }

    fn terminal_with_a_flash() -> Procs {
        let mut procs = Procs::default();
        born(&mut procs, 1, 0, "svchost.exe", 0);
        born(&mut procs, 10, 1, "backup.exe", 100);
        born(&mut procs, 11, 10, "conhost.exe", 100);
        born(&mut procs, 12, 1, "OpenConsole.exe", 102);
        born(&mut procs, 5, 1, "WindowsTerminal.exe", 103);
        procs
    }

    #[test]
    fn hidden_consoles_are_not_blamed_for_terminal_windows() {
        let mut procs = terminal_with_a_flash();
        assert_eq!(blamed(&procs, 107), ("backup.exe".into(), true));
        born(&mut procs, 20, 1, "git.exe", 104);
        born(&mut procs, 21, 20, "conhost.exe", 104);
        assert_eq!(blamed(&procs, 107), ("backup.exe".into(), true));
    }

    #[test]
    fn a_close_call_is_not_called_sure() {
        let mut procs = terminal_with_a_flash();
        born(&mut procs, 20, 1, "git.exe", 101);
        born(&mut procs, 21, 20, "conhost.exe", 101);
        assert!(!blamed(&procs, 107).1);
    }

    #[test]
    fn a_terminal_you_opened_is_just_terminal() {
        let mut procs = Procs::default();
        born(&mut procs, 20, 1, "git.exe", 80);
        born(&mut procs, 21, 20, "conhost.exe", 80);
        born(&mut procs, 5, 1, "WindowsTerminal.exe", 100);
        born(&mut procs, 6, 5, "OpenConsole.exe", 101);
        assert_eq!(blamed(&procs, 105).0, "WindowsTerminal.exe");
    }

    #[test]
    fn a_splash_screen_is_not_a_flash() {
        start();
        watch_for(Duration::from_millis(200));
        let window = |title| unsafe {
            CreateWindowExW(
                Default::default(),
                windows::core::w!("Static"),
                title,
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                300,
                200,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let us = std::process::id();
        let open =
            |hwnd| Open { hwnd, class: "Static".into(), pid: us, at: clock::now(), since: Instant::now() };
        let splash = window(windows::core::w!("Splash"));
        WATCHER.with_borrow_mut(|w| w.as_mut().unwrap().open.push(open(splash)));
        watch_for(Duration::from_millis(200));
        unsafe { DestroyWindow(splash) }.unwrap();
        watch_for(Duration::from_millis(100));
        let main = window(windows::core::w!("Main"));
        assert!(watch_for(Duration::from_millis(1200)).iter().all(|s| s.chain[0].pid != us));
        WATCHER.with_borrow_mut(|w| w.as_mut().unwrap().open.push(open(main)));
        unsafe { DestroyWindow(main) }.unwrap();
        assert!(watch_for(Duration::from_millis(1200)).iter().any(|s| s.chain[0].pid == us));
        stop();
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
        let mut child =
            Command::new("cmd.exe").args(["/c", "rem newborn"]).creation_flags(NEW_CONSOLE).spawn().unwrap();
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
