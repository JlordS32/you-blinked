use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::clock;
use crate::keeper::Note;

const FLASH: Duration = Duration::from_secs(5);
const TICK: u32 = 50;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Console,
    Terminal,
    Window,
}

impl Kind {
    fn of(class: &str) -> Self {
        match class {
            "ConsoleWindowClass" => Kind::Console,
            "CASCADIA_HOSTING_WINDOW_CLASS" => Kind::Terminal,
            _ => Kind::Window,
        }
    }

    fn second_look(self) -> Duration {
        Duration::from_millis(match self {
            Kind::Console => 0,
            Kind::Terminal => 300,
            Kind::Window => 1000,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Flash {
    pub key: u64,
    pub kind: Kind,
    pub pid: u32,
    pub at: i64,
    pub lasted: Duration,
}

struct Open {
    hwnd: HWND,
    flash: Flash,
    shown: Instant,
    gone: Option<Instant>,
}

struct Watcher {
    hook: HWINEVENTHOOK,
    notes: Sender<Note>,
    open: Vec<Open>,
    next_key: u64,
    timer: usize,
}

thread_local! {
    static WATCHER: RefCell<Option<Watcher>> = const { RefCell::new(None) };
}

pub fn start(notes: Sender<Note>) {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    let hook = unsafe {
        SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, None, Some(on_event), 0, 0, flags)
    };
    WATCHER.set(Some(Watcher { hook, notes, open: vec![], next_key: 1, timer: 0 }));
}

pub fn stop() {
    if let Some(mut watcher) = WATCHER.take() {
        watcher.open.clear();
        watcher.set_timer();
        let _ = unsafe { UnhookWinEvent(watcher.hook) };
    }
}

fn with_watcher(work: impl FnOnce(&mut Watcher)) {
    WATCHER.with(|w| {
        if let Ok(mut w) = w.try_borrow_mut() {
            if let Some(w) = w.as_mut() {
                work(w);
            }
        }
    });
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
    with_watcher(|w| match event {
        EVENT_OBJECT_SHOW => w.appeared(hwnd),
        EVENT_OBJECT_HIDE | EVENT_OBJECT_DESTROY => w.vanished(hwnd),
        _ => {}
    });
}

unsafe extern "system" fn on_timer(_: HWND, _: u32, _: usize, _: u32) {
    with_watcher(Watcher::tick);
}

impl Watcher {
    fn appeared(&mut self, hwnd: HWND) {
        let (at, shown) = (clock::now(), Instant::now());
        if self.open.iter().any(|o| o.hwnd == hwnd && o.gone.is_none()) {
            return;
        }
        let kind = Kind::of(&class_of(hwnd));
        if !worth_watching(hwnd, kind) {
            return;
        }
        let mut pid = 0;
        unsafe {
            let store_app = FindWindowExW(Some(hwnd), None, w!("Windows.UI.Core.CoreWindow"), None);
            GetWindowThreadProcessId(store_app.unwrap_or(hwnd), Some(&mut pid));
        }
        let key = self.next_key;
        self.next_key += 1;
        let _ = self.notes.send(Note::Opened { key, at, kind });
        let flash = Flash { key, kind, pid, at, lasted: Duration::ZERO };
        self.open.push(Open { hwnd, flash, shown, gone: None });
        self.set_timer();
    }

    fn vanished(&mut self, hwnd: HWND) {
        if let Some(open) = self.open.iter_mut().find(|o| o.hwnd == hwnd && o.gone.is_none()) {
            open.gone = Some(Instant::now());
            open.flash.lasted = open.shown.elapsed();
        }
    }

    fn tick(&mut self) {
        let hidden = |o: &&Open| o.gone.is_none() && !unsafe { IsWindowVisible(o.hwnd) }.as_bool();
        let missed: Vec<HWND> = self.open.iter().filter(hidden).map(|o| o.hwnd).collect();
        for hwnd in missed {
            self.vanished(hwnd);
        }
        self.open
            .retain(|o| if o.gone.is_some() { o.flash.lasted < FLASH } else { o.shown.elapsed() < FLASH });
        let is_due = |o: &Open| o.gone.is_some_and(|g| g.elapsed() >= o.flash.kind.second_look());
        let (due, wait) = std::mem::take(&mut self.open).into_iter().partition(is_due);
        self.open = wait;
        for Open { hwnd, flash, .. } in due {
            let still_there = match flash.kind {
                Kind::Window => has_a_window(flash.pid),
                _ => unsafe { IsWindowVisible(hwnd) }.as_bool(),
            };
            if !still_there {
                let _ = self.notes.send(Note::Flashed(flash));
            }
        }
        self.set_timer();
    }

    fn set_timer(&mut self) {
        match (self.open.is_empty(), self.timer) {
            (false, 0) => self.timer = unsafe { SetTimer(None, 0, TICK, Some(on_timer)) },
            (true, timer) if timer != 0 => {
                let _ = unsafe { KillTimer(None, timer) };
                self.timer = 0;
            }
            _ => {}
        }
    }
}

fn worth_watching(hwnd: HWND, kind: Kind) -> bool {
    unsafe {
        if GetAncestor(hwnd, GA_ROOT) != hwnd || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        if kind != Kind::Window {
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

pub fn has_a_window(pid: u32) -> bool {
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
