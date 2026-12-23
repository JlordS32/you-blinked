use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver};
use std::time::Instant;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::NIN_BALLOONUSERCLICK;
use windows::Win32::UI::WindowsAndMessaging::*;

use accesskit::TreeUpdate;

use crate::explain::{self, Mailbox, News};
use crate::report::Report;
use crate::view::Spot;
use crate::{access, eye, keeper, settings, system, tray, view, watch};

const CLASS: PCWSTR = w!("YouBlinkedWindow");
const TITLE: PCWSTR = w!("You Blinked");
const STYLE: WINDOW_STYLE = WS_OVERLAPPEDWINDOW;

const COME_FORWARD: u32 = WM_APP + 3;
const BLINK: usize = 2;
const BLINK_FRAME: u32 = 15;
const COPIED: usize = 3;
const COPY_COMMAND: usize = 100;
const COPIED_TIME: u32 = 1500;
const KEEP: usize = 200;

struct App {
    icon: HICON,
    taskbar_created: u32,
    reports: Vec<Report>,
    selected: Option<u64>,
    scroll: usize,
    unseen: usize,
    ignored: Vec<String>,
    blink: Option<Instant>,
    copied: bool,
    focus: Option<Spot>,
    mailbox: Mailbox,
    news: Receiver<News>,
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
        let side = GetSystemMetrics(SM_CXSMICON);
        let small = LoadImageW(Some(module.into()), PCWSTR(1 as _), IMAGE_ICON, side, side, LR_DEFAULTCOLOR)
            .map_or(icon, |image| HICON(image.0));
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module.into(),
            hIcon: icon,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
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
        let (send, news) = channel();
        let mailbox = Mailbox { send, window: window.0 as isize };
        APP.set(Some(App {
            icon: small,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            reports: vec![],
            selected: None,
            scroll: 0,
            unseen: 0,
            ignored: settings::ignored(),
            blink: None,
            copied: false,
            focus: None,
            mailbox: mailbox.clone(),
            news,
        }));
        access::start(window, accessible_tree);
        fit_to_screen(window);
        tray::show(window, small, "You Blinked is watching");
        watch::start(keeper::start(explain::start(mailbox)));
        if !std::env::args().any(|a| a == settings::QUIET) {
            let _ = ShowWindow(window, SW_SHOWNORMAL);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        watch::stop();
        access::stop();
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

fn read_news(window: HWND) {
    let (mut caught, mut told, mut failed) = (None, None, false);
    with_app(|app| {
        while let Ok(news) = app.news.try_recv() {
            match news {
                News::Report(report) if app.ignored.contains(&report.key) => {}
                News::Report(report) => {
                    caught = Some(report.clone());
                    if !report.searching {
                        told = Some(report.clone());
                    }
                    app.add(*report);
                }
                News::Task(id, task) => {
                    if let Some(report) = app.reports.iter_mut().find(|r| r.id == id) {
                        report.explain_task(task);
                        told = Some(Box::new(report.clone()));
                    }
                }
                News::Switched { id, on, done } => {
                    failed |= !done;
                    app.task_switched(id, on, done);
                }
            }
        }
        if caught.is_some() {
            app.blink = Some(Instant::now());
            unsafe { SetTimer(Some(window), BLINK, BLINK_FRAME, None) };
        }
    });
    if let Some(report) = caught {
        let icon = with_app(|app| app.icon).unwrap_or_default();
        tray::show(window, icon, &format!("You Blinked\nLast: {}", report.name));
    }
    if let Some(report) = told.filter(|_| settings::notifies() && !is_in_front(window)) {
        tray::say(window, &report.headline(), &report.why);
    }
    refresh(window);
    if failed {
        tell(window, "The task could not be changed. Windows may need an administrator for it.");
    }
}

fn is_in_front(window: HWND) -> bool {
    unsafe { GetForegroundWindow() == window }
}

fn refresh(window: HWND) {
    let title = with_app(|app| app.current().map(|r| format!("{} - You Blinked", r.headline()))).flatten();
    let title = HSTRING::from(title.unwrap_or_else(|| "You Blinked".into()));
    let _ = unsafe { SetWindowTextW(window, &title) };
    redraw(window);
    access::update(accessible_tree);
}

fn accessible_tree() -> Option<TreeUpdate> {
    let window = HWND(with_app(|app| app.mailbox.window)? as _);
    let page = page(window);
    with_app(|app| access::tree(&app.view(&page)))
}

fn tell(window: HWND, words: &str) {
    unsafe { MessageBoxW(Some(window), &HSTRING::from(words), TITLE, MB_OK | MB_ICONINFORMATION) };
}

fn ask(window: HWND, words: &str) -> bool {
    let style = MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2;
    unsafe { MessageBoxW(Some(window), &HSTRING::from(words), TITLE, style) == IDYES }
}

impl App {
    fn add(&mut self, mut report: Report) {
        report.compare_with(&self.reports);
        self.reports.push(report);
        if self.reports.len() > KEEP {
            let oldest = self.reports.remove(0);
            self.selected = self.selected.filter(|&id| id != oldest.id);
        }
        if self.selected.is_some() {
            self.scroll += 1;
            self.unseen += 1;
        } else {
            self.show_newest();
        }
    }

    fn show_newest(&mut self) {
        (self.selected, self.scroll, self.unseen, self.copied, self.focus) = (None, 0, 0, false, None);
    }

    fn task_switched(&mut self, id: u64, on: bool, done: bool) {
        let path = self.reports.iter().find(|r| r.id == id).and_then(|r| Some(r.task.as_ref()?.path.clone()));
        for report in self.reports.iter_mut().filter(|_| done) {
            if let Some(mut task) = report.task.clone().filter(|t| Some(&t.path) == path.as_ref()) {
                (task.on, task.next) = (on, None);
                report.explain_task(Some(task));
            }
        }
    }

    fn ignore(&mut self, key: String) {
        self.reports.retain(|r| r.key != key);
        self.ignored.push(key);
        settings::ignore(&self.ignored);
        self.show_newest();
    }

    fn pose(&self) -> eye::Pose {
        self.blink.map_or(eye::AWAKE, |start| eye::pose(start.elapsed().as_secs_f32()))
    }

    fn view(&self, page: &Page) -> view::View<'_> {
        view::View {
            reports: &self.reports,
            selected: self.selected,
            scroll: self.scroll,
            pose: self.pose(),
            copied: self.copied,
            unseen: self.unseen,
            focus: self.focus,
            scale: page.scale,
            width: page.width,
            height: page.height,
        }
    }

    fn move_focus(&mut self, back: bool) {
        let buttons = self.current().map(view::buttons).unwrap_or_default();
        let place = self.focus.and_then(|f| buttons.iter().position(|&b| b == f));
        let next = match (place, back) {
            (None, false) => Some(0),
            (None, true) => buttons.len().checked_sub(1),
            (Some(place), false) => Some(place + 1),
            (Some(place), true) => place.checked_sub(1),
        };
        self.focus = next.and_then(|n| buttons.get(n).copied());
    }

    fn current(&self) -> Option<&Report> {
        self.selected.and_then(|id| self.reports.iter().find(|r| r.id == id)).or(self.reports.last())
    }

    fn pick(&mut self, from_newest: usize) {
        let Some(id) = self.reports.iter().rev().nth(from_newest).map(|r| r.id) else { return };
        if from_newest == 0 {
            self.show_newest();
        } else {
            (self.selected, self.copied, self.focus) = (Some(id), false, None);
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

fn act(window: HWND, spot: Spot) {
    match spot {
        Spot::Row(row) => with_app(|app| app.pick(row + app.scroll)).unwrap_or_default(),
        Spot::Newest => with_app(App::show_newest).unwrap_or_default(),
        Spot::Copy => with_app(|app| app.copy(window)).unwrap_or_default(),
        Spot::ShowFile => {
            let file = with_app(|app| app.current().map(|r| r.file().to_string())).flatten();
            if let Some(file) = file.filter(|f| !f.is_empty()) {
                system::show_in_folder(&file);
            }
        }
        Spot::SwitchTask => switch_task(window),
        Spot::Ignore => {
            let found = with_app(|app| app.current().map(|r| (r.name.clone(), r.key.clone()))).flatten();
            let Some((name, key)) = found.filter(|(_, key)| !key.is_empty()) else { return };
            let words =
                format!("Ignore {name} from now on?\n\nTo undo this, right-click the eye next to the clock.");
            if ask(window, &words) {
                with_app(|app| app.ignore(key));
            }
        }
    }
    refresh(window);
}

fn switch_task(window: HWND) {
    let found = with_app(|app| {
        let report = app.current()?;
        Some((app.mailbox.clone(), report.id, report.task.clone()?))
    });
    let Some((mailbox, id, task)) = found.flatten() else { return };
    let name = task.name();
    let doubt =
        if task.sure { "" } else { "I think this is the task behind the flash, but I'm not sure.\n\n" };
    let words = if task.on {
        format!("{doubt}Turn off the scheduled task \"{name}\"?\n\nIt won't run again until you turn it back on. If it installs updates, those stop too.")
    } else {
        format!("{doubt}Turn the scheduled task \"{name}\" back on?")
    };
    if ask(window, &words) {
        explain::switch_task(mailbox, id, task.path, !task.on);
    }
}

fn spot(window: HWND, x: i32, y: i32) -> Option<Spot> {
    let page = page(window);
    let side = |n: i32| (n as f32 / page.scale) as i32;
    with_app(|app| {
        let buttons = app.current().map(view::buttons).unwrap_or_default();
        let spot = view::spot_at(side(x), side(y), page.height, &buttons)?;
        let is_real = match spot {
            Spot::Row(row) => row + app.scroll < app.reports.len(),
            Spot::Newest => app.unseen > 0,
            _ => true,
        };
        is_real.then_some(spot)
    })?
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
        VK_HOME => act(window, Spot::Newest),
        VK_TAB => {
            let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            with_app(|app| app.move_focus(back));
        }
        VK_RETURN | VK_SPACE => {
            if let Some(spot) = with_app(|app| app.focus).flatten() {
                act(window, spot);
            }
        }
        VK_DELETE if with_app(|app| app.current().is_some()).unwrap_or(false) => act(window, Spot::Ignore),
        _ => return,
    }
    refresh(window);
}

fn hide(window: HWND) {
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
    with_app(App::show_newest);
    refresh(window);
    if settings::first_time_in_tray() {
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
            view::paint(dc, &app.view(&page));
        });
        let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(canvas.into());
        let _ = DeleteDC(dc);
        let _ = EndPaint(window, &paint);
    }
}

fn choose_from_menu(window: HWND) {
    match tray::menu(window, with_app(|app| app.ignored.len()).unwrap_or(0)) {
        tray::OPEN => bring_back(window),
        tray::START_WITH_WINDOWS if settings::is_in_temp() => tell(
            window,
            "You Blinked is running from a temporary folder. Unzip it somewhere you will keep it first.",
        ),
        tray::START_WITH_WINDOWS => settings::start_with_windows(!settings::starts_with_windows()),
        tray::NOTIFY => settings::notify(!settings::notifies()),
        tray::FORGET_IGNORED => {
            with_app(|app| app.ignored.clear());
            settings::ignore(&[]);
        }
        tray::QUIT => {
            let _ = unsafe { DestroyWindow(window) };
        }
        _ => {}
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => paint(window),
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if w.0 == BLINK => {
            with_app(|app| {
                if app.blink.is_some_and(|b| b.elapsed().as_secs_f32() >= eye::SECONDS) {
                    app.blink = None;
                    let _ = KillTimer(Some(window), BLINK);
                }
            });
            redraw_eye(window);
        }
        access::PRESSED => match access::pressed(w.0) {
            Some(access::Press::Spot(spot)) if l.0 != 0 => {
                with_app(|app| {
                    if app.current().is_some_and(|r| view::buttons(r).contains(&spot)) {
                        app.focus = Some(spot);
                    }
                });
                refresh(window);
            }
            Some(access::Press::Spot(spot)) => act(window, spot),
            Some(access::Press::Report(id)) => {
                let place = with_app(|app| app.reports.iter().rev().position(|r| r.id == id)).flatten();
                if let Some(place) = place {
                    with_app(|app| app.pick(place));
                    refresh(window);
                }
            }
            None => {}
        },
        explain::NEWS => read_news(window),
        WM_LBUTTONDOWN => {
            if let Some(spot) = spot(window, l.0 as i16 as i32, (l.0 >> 16) as i16 as i32) {
                act(window, spot);
            }
        }
        WM_MOUSEWHEEL => {
            let rows = view::rows(page(window).height);
            with_app(|app| app.turn_wheel((w.0 >> 16) as i16 > 0, rows));
            refresh(window);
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
        WM_COMMAND if w.0 == COPY_COMMAND => act(window, Spot::Copy),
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
        WM_DESTROY => {
            tray::remove(window);
            PostQuitMessage(0);
        }
        COME_FORWARD => bring_back(window),
        tray::MESSAGE => match l.0 as u32 {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => bring_back(window),
            WM_RBUTTONUP => choose_from_menu(window),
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
