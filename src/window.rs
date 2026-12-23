use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::report::Report;
use crate::tasks::{self, Task};
use crate::{tray, view, watch};

const CLASS: PCWSTR = w!("YouBlinkedWindow");
const TITLE: PCWSTR = w!("You Blinked");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);

const TASK_FOUND: u32 = WM_APP + 2;
const COME_FORWARD: u32 = WM_APP + 3;
const CHECK: usize = 1;
const CHECK_EVERY: u32 = 50;
const BLINK: usize = 2;
const BLINK_FRAME: u32 = 15;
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
        let icon = LoadIconW(Some(module.into()), PCWSTR(1 as _)).or_else(|_| LoadIconW(None, IDI_APPLICATION))?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module.into(),
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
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
        let _ = ShowWindow(window, SW_SHOWNORMAL);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        watch::stop();
        tray::remove(window);
    }
    Ok(())
}

fn scale(window: HWND) -> f32 {
    unsafe { GetDpiForWindow(window) }.max(96) as f32 / 96.0
}

fn fit_to_screen(window: HWND) {
    let scale = scale(window);
    let side = |n: i32| (n as f32 * scale).round() as i32;
    let mut r = RECT { left: 0, top: 0, right: side(view::WIDTH), bottom: side(view::HEIGHT) };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut r, STYLE, false, Default::default(), GetDpiForWindow(window));
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info);
        let area = info.rcWork;
        let (x, y) = ((area.left + area.right - w) / 2, (area.top + area.bottom - h) / 2);
        let _ = SetWindowPos(window, None, x, y.max(area.top), w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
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
    let (x, y, size) = view::eye_area();
    let side = |n: i32| (n as f32 * scale(window)) as i32;
    let r = RECT { left: side(x) - 1, top: side(y) - 1, right: side(x + size) + 1, bottom: side(y + size) + 1 };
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
        self.reports.push(report);
        if self.reports.len() > KEEP {
            self.reports.remove(0);
        }
        self.selected = None;
        self.scroll = 0;
    }

    fn openness(&self) -> f32 {
        self.blink.map_or(1.0, |start| {
            let t = start.elapsed().as_secs_f32() / BLINK_TIME.as_secs_f32();
            1.0 - (t.min(1.0) * std::f32::consts::PI).sin()
        })
    }

    fn click(&mut self, y: i32) {
        let row = view::row_at(y).map(|r| r + self.scroll);
        if let Some(report) = row.and_then(|r| self.reports.iter().rev().nth(r)) {
            self.selected = Some(report.id);
        }
    }

    fn turn_wheel(&mut self, up: bool) {
        let last = self.reports.len().saturating_sub(view::ROWS);
        self.scroll = if up { self.scroll.saturating_sub(1) } else { (self.scroll + 1).min(last) };
    }
}

fn paint(window: HWND) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let screen = BeginPaint(window, &mut paint);
        let mut r = RECT::default();
        let _ = GetClientRect(window, &mut r);
        let dc = CreateCompatibleDC(Some(screen));
        let page = CreateCompatibleBitmap(screen, r.right, r.bottom);
        let old = SelectObject(dc, page.into());
        with_app(|app| {
            let view = view::View {
                reports: &app.reports,
                selected: app.selected,
                scroll: app.scroll,
                openness: app.openness(),
                scale: scale(window),
            };
            view::paint(dc, &view);
        });
        let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(page.into());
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
            let y = (l.0 >> 16) as i16 as f32 / scale(window);
            with_app(|app| app.click(y as i32));
            redraw(window);
        }
        WM_MOUSEWHEEL => {
            with_app(|app| app.turn_wheel((w.0 >> 16) as i16 > 0));
            redraw(window);
        }
        WM_DPICHANGED => {
            let r = &*(l.0 as *const RECT);
            let (wide, high) = (r.right - r.left, r.bottom - r.top);
            let _ = SetWindowPos(window, None, r.left, r.top, wide, high, SWP_NOZORDER | SWP_NOACTIVATE);
            redraw(window);
        }
        WM_CLOSE => {
            let _ = ShowWindow(window, SW_HIDE);
        }
        WM_DESTROY => PostQuitMessage(0),
        COME_FORWARD => bring_back(window),
        tray::MESSAGE => match l.0 as u32 {
            WM_LBUTTONUP => bring_back(window),
            WM_RBUTTONUP => match tray::menu(window) {
                tray::OPEN => bring_back(window),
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
