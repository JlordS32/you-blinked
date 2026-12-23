use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::report::Report;
use crate::tasks::{self, Task};
use crate::view::Spot;
use crate::{system, tray, view, watch};

const CLASS: PCWSTR = w!("YouBlinkedWindow");
const TITLE: PCWSTR = w!("You Blinked");
const STYLE: WINDOW_STYLE = WS_OVERLAPPEDWINDOW;

const TASK_FOUND: u32 = WM_APP + 2;
const COME_FORWARD: u32 = WM_APP + 3;
const CHECK: usize = 1;
const CHECK_EVERY: u32 = 50;
const BLINK: usize = 2;
const BLINK_FRAME: u32 = 15;
const COPIED: usize = 3;
const COPIED_TIME: u32 = 1500;
const BLINK_TIME: Duration = Duration::from_millis(320);
const KEEP: usize = 200;

struct App {
    icon: HICON,
    taskbar_created: u32,
    reports: Vec<Report>,
    selected: Option<u64>,
    scroll: usize,
    next_id: u64,
    blink: Option<Instant>,
    copied: bool,
    send: Sender<(u64, Option<Task>)>,
    found: Receiver<(u64, Option<Task>)>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<T>(work: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|app| app.try_borrow_mut().ok()?.as_mut().map(work))
}

pub fn run() -> Result<()> {
    unsafe {
        if let Ok(running) = FindWindowW(CLASS, None) {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = PostMessageW(Some(running), COME_FORWARD, WPARAM(0), LPARAM(0));
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module = GetModuleHandleW(None)?;
        let icon =
            LoadIconW(Some(module.into()), PCWSTR(1 as _)).or_else(|_| LoadIconW(None, IDI_APPLICATION))?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module.into(),
            hIcon: icon,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let (send, found) = channel();
        APP.set(Some(App {
            icon,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            reports: vec![],
            selected: None,
            scroll: 0,
            next_id: 1,
            blink: None,
            copied: false,
            send,
            found,
        }));
        let window = CreateWindowExW(
            Default::default(),
            CLASS,
            TITLE,
            STYLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            view::WIDTH,
            view::HEIGHT,
            None,
            None,
            Some(module.into()),
            None,
        )?;
        fit_to_screen(window);
        tray::show(window, icon, "You Blinked is watching");
        watch::start();
        SetTimer(Some(window), CHECK, CHECK_EVERY, None);
        if !std::env::args().any(|a| a == system::QUIET) {
            let _ = ShowWindow(window, SW_SHOWNORMAL);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        watch::stop();
        tray::remove(window);
    }
    Ok(())
}

fn screen_scale(window: HWND) -> f32 {
    unsafe { GetDpiForWindow(window) }.max(96) as f32 / 96.0
}

struct Page {
    scale: f32,
    width: i32,
    height: i32,
}

fn page(window: HWND) -> Page {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(window, &mut r) };
    let (wide, high) = (r.right.max(1) as f32, r.bottom.max(1) as f32);
    let scale =
        screen_scale(window).min(wide / view::WIDTH as f32).min(high / view::MIN_HEIGHT as f32).max(0.2);
    Page { scale, width: (wide / scale).ceil() as i32, height: (high / scale) as i32 }
}

fn outer_size(window: HWND, width: i32, height: i32) -> (i32, i32) {
    let scale = screen_scale(window);
    let side = |n: i32| (n as f32 * scale).round() as i32;
    let mut r = RECT { left: 0, top: 0, right: side(width), bottom: side(height) };
    let _ = unsafe {
        AdjustWindowRectExForDpi(&mut r, STYLE, false, Default::default(), GetDpiForWindow(window))
    };
    (r.right - r.left, r.bottom - r.top)
}

fn work_area(window: HWND) -> RECT {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info) };
    info.rcWork
}

fn fit_to_screen(window: HWND) {
    let (w, h) = outer_size(window, view::WIDTH, view::HEIGHT);
    let area = work_area(window);
    let (w, h) = (w.min(area.right - area.left), h.min(area.bottom - area.top));
    let (x, y) = ((area.left + area.right - w) / 2, (area.top + area.bottom - h) / 2);
    let _ = unsafe { SetWindowPos(window, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
}

fn bring_back(window: HWND) {
    unsafe {
        let _ = ShowWindow(window, if IsIconic(window).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(window);
    }
}

fn redraw(window: HWND) {
    let _ = unsafe { InvalidateRect(Some(window), None, false) };
}

fn redraw_eye(window: HWND) {
    let page = page(window);
    let (x, y, size) = view::eye_area(page.width);
    let side = |n: i32| (n as f32 * page.scale) as i32;
    let r =
        RECT { left: side(x) - 1, top: side(y) - 1, right: side(x + size) + 2, bottom: side(y + size) + 2 };
    let _ = unsafe { InvalidateRect(Some(window), Some(&r), false) };
}

fn check(window: HWND) {
    let seen = watch::check();
    if seen.is_empty() {
        return;
    }
    let scheduler = tasks::scheduler_pid();
    with_app(|app| {
        for sighting in seen {
            app.add(window, Report::new(app.next_id, sighting, scheduler));
        }
        app.blink = Some(Instant::now());
        unsafe { SetTimer(Some(window), BLINK, BLINK_FRAME, None) };
    });
    redraw(window);
}

impl App {
    fn add(&mut self, window: HWND, mut report: Report) {
        self.next_id += 1;
        if let Some(old) = self.reports.iter().rfind(|r| r.same_program(&report)) {
            report.times = old.times + 1;
        }
        if let Some(program) = report.task_program.clone() {
            let (send, id, window) = (self.send.clone(), report.id, window.0 as isize);
            std::thread::spawn(move || {
                let _ = send.send((id, tasks::find(&program)));
                let _ = unsafe { PostMessageW(Some(HWND(window as _)), TASK_FOUND, WPARAM(0), LPARAM(0)) };
            });
        }
        tray::show(window, self.icon, &format!("You Blinked\nLast: {}", report.name));
        let title = HSTRING::from(format!("{} {} - You Blinked", report.opening(), report.name));
        let _ = unsafe { SetWindowTextW(window, &title) };
        self.reports.push(report);
        if self.reports.len() > KEEP {
            let oldest = self.reports.remove(0);
            self.selected = self.selected.filter(|&id| id != oldest.id);
        }
        self.scroll = if self.selected.is_some() { self.scroll + 1 } else { 0 };
    }

    fn openness(&self) -> f32 {
        self.blink.map_or(1.0, |start| {
            let t = start.elapsed().as_secs_f32() / BLINK_TIME.as_secs_f32();
            1.0 - (t.min(1.0) * std::f32::consts::PI).sin()
        })
    }

    fn current(&self) -> Option<&Report> {
        self.selected.and_then(|id| self.reports.iter().find(|r| r.id == id)).or(self.reports.last())
    }

    fn pick(&mut self, from_newest: usize) {
        if let Some(report) = self.reports.iter().rev().nth(from_newest) {
            self.selected = (from_newest > 0).then_some(report.id);
            self.copied = false;
        }
    }

    fn click(&mut self, window: HWND, spot: Spot) {
        match spot {
            Spot::Row(row) => self.pick(row + self.scroll),
            Spot::Copy => self.copy(window),
            Spot::ShowFile => {
                if let Some(report) = self.current().filter(|r| !r.path.is_empty()) {
                    system::show_in_folder(&report.path);
                }
            }
        }
    }

    fn copy(&mut self, window: HWND) {
        let Some(report) = self.current() else { return };
        self.copied = system::copy(window, &report.details()).is_ok();
        unsafe { SetTimer(Some(window), COPIED, COPIED_TIME, None) };
    }

    fn step(&mut self, down: bool, rows: usize) {
        let place =
            self.selected.and_then(|id| self.reports.iter().rev().position(|r| r.id == id)).unwrap_or(0);
        let place = if down { place + 1 } else { place.saturating_sub(1) };
        let place = place.min(self.reports.len().saturating_sub(1));
        self.pick(place);
        self.scroll = self.scroll.clamp((place + 1).saturating_sub(rows), place);
    }

    fn turn_wheel(&mut self, up: bool, rows: usize) {
        let last = self.reports.len().saturating_sub(rows);
        self.scroll = if up { self.scroll.saturating_sub(1) } else { (self.scroll + 1).min(last) };
    }
}

fn spot(window: HWND, x: i32, y: i32) -> Option<Spot> {
    let page = page(window);
    let side = |n: i32| (n as f32 / page.scale) as i32;
    let spot = view::spot_at(side(x), side(y), page.height)?;
    with_app(|app| match spot {
        Spot::Row(row) => row + app.scroll < app.reports.len(),
        Spot::Copy => !app.reports.is_empty(),
        Spot::ShowFile => app.current().is_some_and(|r| !r.path.is_empty()),
    })?
    .then_some(spot)
}

fn choose_cursor(window: HWND) {
    let mut at = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut at);
        let _ = ScreenToClient(window, &mut at);
        let shape = if spot(window, at.x, at.y).is_some() { IDC_HAND } else { IDC_ARROW };
        if let Ok(cursor) = LoadCursorW(None, shape) {
            SetCursor(Some(cursor));
        }
    }
}

fn press_key(window: HWND, key: u16) {
    let rows = view::rows(page(window).height);
    let control = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    match VIRTUAL_KEY(key) {
        VK_ESCAPE => hide(window),
        VK_UP => with_app(|app| app.step(false, rows)).unwrap_or_default(),
        VK_DOWN => with_app(|app| app.step(true, rows)).unwrap_or_default(),
        VK_C if control => with_app(|app| app.copy(window)).unwrap_or_default(),
        VK_RETURN => with_app(|app| app.click(window, Spot::ShowFile)).unwrap_or_default(),
        _ => return,
    }
    redraw(window);
}

fn hide(window: HWND) {
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
    if system::first_time_in_tray() {
        tray::say(
            window,
            "Still watching",
            "Click the eye next to the clock to see what flashed. Right-click it to quit.",
        );
    }
}

fn paint(window: HWND) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let screen = BeginPaint(window, &mut paint);
        let mut r = RECT::default();
        let _ = GetClientRect(window, &mut r);
        let dc = CreateCompatibleDC(Some(screen));
        let canvas = CreateCompatibleBitmap(screen, r.right, r.bottom);
        let old = SelectObject(dc, canvas.into());
        let page = page(window);
        with_app(|app| {
            let view = view::View {
                reports: &app.reports,
                selected: app.selected,
                scroll: app.scroll,
                openness: app.openness(),
                copied: app.copied,
                scale: page.scale,
                width: page.width,
                height: page.height,
            };
            view::paint(dc, &view);
        });
        let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(canvas.into());
        let _ = DeleteDC(dc);
        let _ = EndPaint(window, &paint);
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => paint(window),
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if w.0 == CHECK => check(window),
        WM_TIMER if w.0 == BLINK => {
            with_app(|app| {
                if app.blink.is_some_and(|b| b.elapsed() >= BLINK_TIME) {
                    app.blink = None;
                    let _ = KillTimer(Some(window), BLINK);
                }
            });
            redraw_eye(window);
        }
        TASK_FOUND => {
            with_app(|app| {
                while let Ok((id, task)) = app.found.try_recv() {
                    if let Some(report) = app.reports.iter_mut().find(|r| r.id == id) {
                        report.explain_task(task);
                    }
                }
            });
            redraw(window);
        }
        WM_LBUTTONDOWN => {
            if let Some(spot) = spot(window, l.0 as i16 as i32, (l.0 >> 16) as i16 as i32) {
                with_app(|app| app.click(window, spot));
                redraw(window);
            }
        }
        WM_MOUSEWHEEL => {
            let rows = view::rows(page(window).height);
            with_app(|app| app.turn_wheel((w.0 >> 16) as i16 > 0, rows));
            redraw(window);
        }
        WM_DPICHANGED => {
            let r = &*(l.0 as *const RECT);
            let (wide, high) = (r.right - r.left, r.bottom - r.top);
            let _ = SetWindowPos(window, None, r.left, r.top, wide, high, SWP_NOZORDER | SWP_NOACTIVATE);
            redraw(window);
        }
        WM_TIMER if w.0 == COPIED => {
            let _ = KillTimer(Some(window), COPIED);
            with_app(|app| app.copied = false);
            redraw(window);
        }
        WM_KEYDOWN => press_key(window, w.0 as u16),
        WM_SIZE => redraw(window),
        WM_SETCURSOR if l.0 as u16 as u32 == HTCLIENT => {
            choose_cursor(window);
            return LRESULT(1);
        }
        WM_GETMINMAXINFO => {
            let (wide, high) = outer_size(window, view::WIDTH, view::MIN_HEIGHT);
            let area = work_area(window);
            let info = &mut *(l.0 as *mut MINMAXINFO);
            info.ptMinTrackSize =
                POINT { x: wide.min(area.right - area.left), y: high.min(area.bottom - area.top) };
        }
        WM_CLOSE => hide(window),
        WM_DESTROY => PostQuitMessage(0),
        COME_FORWARD => bring_back(window),
        tray::MESSAGE => match l.0 as u32 {
            WM_LBUTTONUP => bring_back(window),
            WM_RBUTTONUP => match tray::menu(window, system::starts_with_windows()) {
                tray::OPEN => bring_back(window),
                tray::START_WITH_WINDOWS => system::start_with_windows(!system::starts_with_windows()),
                tray::QUIT => {
                    let _ = DestroyWindow(window);
                }
                _ => {}
            },
            _ => {}
        },
        _ => {
            if with_app(|app| app.taskbar_created == message).unwrap_or(false) {
                with_app(|app| tray::show(window, app.icon, "You Blinked is watching"));
            }
            return DefWindowProcW(window, message, w, l);
        }
    }
    LRESULT(0)
}
