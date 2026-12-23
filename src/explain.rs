use std::sync::mpsc::{channel, Sender};

use windows::Win32::Foundation::{ERROR_CANCELLED, E_ACCESSDENIED, HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::keeper::Sighting;
use crate::report::Report;
use crate::system;
use crate::tasks::{self, Task};

pub const NEWS: u32 = WM_APP + 2;
pub const TASK_OFF: &str = "--task-off";
pub const TASK_ON: &str = "--task-on";

pub enum News {
    Report(Box<Report>),
    Task(u64, Option<Task>),
    Switched { id: u64, on: bool, done: bool },
}

#[derive(Clone)]
pub struct Mailbox {
    pub send: Sender<News>,
    pub window: isize,
}

impl Mailbox {
    fn post(&self, news: News) {
        let _ = self.send.send(news);
        let _ = unsafe { PostMessageW(Some(HWND(self.window as _)), NEWS, WPARAM(0), LPARAM(0)) };
    }
}

pub fn start(mailbox: Mailbox) -> Sender<Sighting> {
    let (send, seen) = channel::<Sighting>();
    std::thread::spawn(move || {
        for (id, sighting) in (1..).zip(seen) {
            if sighting.chain.is_empty() {
                let report = Report::unknown(id, sighting.at, sighting.lasted);
                mailbox.post(News::Report(Box::new(report)));
                continue;
            }
            let (report, task_program) = Report::new(id, sighting, tasks::scheduler_pid());
            mailbox.post(News::Report(Box::new(report)));
            if let Some(program) = task_program {
                let mailbox = mailbox.clone();
                std::thread::spawn(move || mailbox.post(News::Task(id, tasks::find(&program))));
            }
        }
    });
    send
}

pub fn switch_task(mailbox: Mailbox, id: u64, path: String, on: bool) {
    std::thread::spawn(move || {
        let done = tasks::set_enabled(&path, on).or_else(|e| match e.code() {
            E_ACCESSDENIED => {
                let flag = if on { TASK_ON } else { TASK_OFF };
                system::run_as_admin(&format!("{flag} \"{path}\""))
            }
            _ => Err(e),
        });
        match done {
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => {}
            done => mailbox.post(News::Switched { id, on, done: done.is_ok() }),
        }
    });
}

pub fn switch_task_from_arguments() -> Option<i32> {
    let mut arguments = std::env::args().skip(1);
    let on = match arguments.next()?.as_str() {
        TASK_ON => true,
        TASK_OFF => false,
        _ => return None,
    };
    let done = arguments.next().is_some_and(|path| tasks::set_enabled(&path, on).is_ok());
    Some(if done { 0 } else { 1 })
}
