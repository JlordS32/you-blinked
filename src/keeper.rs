use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::clock;
use crate::procs::{Newborns, Proc, Procs};
use crate::watch::{has_a_window, Flash, Kind};

const LOOK_EVERY: Duration = Duration::from_millis(15);
const SCAN_EVERY: Duration = Duration::from_secs(3);
const SCAN_EVERY_WITHOUT_NEWBORNS: Duration = Duration::from_millis(100);
const TERMINAL_DELAY: i64 = 15 * clock::SECOND;
const HANDOFF_DELAY: i64 = 6 * clock::SECOND;
const LATEST_HANDOFF: i64 = 60 * clock::SECOND;
const SAME_MOMENT: i64 = clock::SECOND / 4;
const CLEAR_LEAD: i64 = clock::SECOND / 20;
const NOT_A_MYSTERY: [&str; 2] = ["explorer.exe", "ApplicationFrameHost.exe"];
const MOST_CLAIMS: usize = 100;

pub enum Note {
    Opened { key: u64, at: i64, kind: Kind },
    Flashed(Flash),
}

#[derive(Clone, Debug)]
pub struct Sighting {
    pub chain: Vec<Proc>,
    pub at: i64,
    pub lasted: Duration,
    pub sure: bool,
}

struct Handoff<'a> {
    host: (u32, i64),
    client: &'a Proc,
    sure: bool,
}

struct Claim {
    key: u64,
    host: Option<(u32, i64)>,
    pid: u32,
    created: i64,
    sure: bool,
}

#[derive(Default)]
struct Keeper {
    procs: Procs,
    claims: Vec<Claim>,
}

pub fn start(seen: Sender<Sighting>) -> Sender<Note> {
    let (send, notes) = channel();
    std::thread::spawn(move || keep_up(notes, seen));
    send
}

fn keep_up(notes: Receiver<Note>, seen: Sender<Sighting>) {
    let mut keeper = Keeper::default();
    let mut newborns = Newborns::new();
    let every = if newborns.is_some() { SCAN_EVERY } else { SCAN_EVERY_WITHOUT_NEWBORNS };
    keeper.procs.scan();
    let mut scanned = Instant::now();
    loop {
        let note = notes.recv_timeout(LOOK_EVERY);
        for proc in newborns.as_mut().map(Newborns::collect).unwrap_or_default() {
            keeper.procs.add_newborn(proc);
        }
        if note.is_ok() || scanned.elapsed() >= every {
            keeper.procs.scan();
            scanned = Instant::now();
        }
        match note {
            Ok(Note::Opened { key, at, kind: Kind::Terminal }) => keeper.claim(key, at),
            Ok(Note::Opened { .. }) => {}
            Ok(Note::Flashed(flash)) => {
                keeper.settle(flash.key);
                if let Some(sighting) = keeper.explain(&flash) {
                    let _ = seen.send(sighting);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl Keeper {
    fn claim(&mut self, key: u64, at: i64) {
        let is_ours = |p: &&Proc| {
            let is_taken = self.claims.iter().any(|c| (c.pid, c.created) == (p.pid, p.created));
            let is_stale = p.ended().is_some_and(|e| e < at - clock::SECOND);
            !self.is_by_terminal(p) && !is_taken && !is_stale
        };
        let started = self.procs.started_between("OpenConsole.exe", at - TERMINAL_DELAY, at);
        let handoffs: Vec<&Proc> = started.into_iter().filter(is_ours).collect();
        if let Some(oldest) = handoffs.last() {
            let (pid, created, sure) = (oldest.pid, oldest.created, handoffs.len() == 1);
            self.claims.push(Claim { key, host: None, pid, created, sure });
            let too_many = self.claims.len().saturating_sub(MOST_CLAIMS);
            self.claims.drain(..too_many);
        }
    }

    fn settle(&mut self, key: u64) {
        let Some(i) = self.claims.iter().position(|c| c.key == key) else { return };
        self.claims[i].host = self.handed_over(&self.claims[i]).map(|h| h.host);
    }

    fn explain(&self, flash: &Flash) -> Option<Sighting> {
        let Some((proc, sure)) = self.culprit(flash) else {
            return Some(Sighting { chain: vec![], at: flash.at, lasted: flash.lasted, sure: false });
        };
        if flash.kind == Kind::Window {
            let opened_something = || self.procs.living_children(proc).into_iter().any(has_a_window);
            let expected = NOT_A_MYSTERY.iter().any(|n| proc.is(n)) && !proc.is_impostor();
            if expected || opened_something() {
                return None;
            }
        }
        Some(Sighting { chain: self.procs.chain(proc), at: flash.at, lasted: flash.lasted, sure })
    }

    fn culprit(&self, flash: &Flash) -> Option<(&Proc, bool)> {
        if let Some(claim) = self.claims.iter().find(|c| c.key == flash.key) {
            if let Some(handoff) = self.handed_over(claim) {
                return Some((handoff.client, handoff.sure && claim.sure));
            }
        }
        let owner = self.procs.at(flash.pid, flash.at)?;
        if owner.is("conhost.exe") {
            return Some(self.procs.at(owner.parent, owner.created).map_or((owner, false), |p| (p, true)));
        }
        Some((owner, flash.kind != Kind::Terminal || !self.may_be_a_handoff(flash)))
    }

    fn may_be_a_handoff(&self, flash: &Flash) -> bool {
        let started = self.procs.started_between("OpenConsole.exe", flash.at - LATEST_HANDOFF, flash.at);
        started.into_iter().any(|p| {
            let claim = self.claims.iter().find(|c| (c.pid, c.created) == (p.pid, p.created));
            !self.is_by_terminal(p) && claim.is_none_or(|c| c.key == flash.key)
        })
    }

    fn is_by_terminal(&self, proc: &Proc) -> bool {
        self.procs.at(proc.parent, proc.created).is_some_and(|p| p.is("WindowsTerminal.exe"))
    }

    fn handed_over(&self, claim: &Claim) -> Option<Handoff<'_>> {
        let receiver = self.procs.at(claim.pid, claim.created)?;
        let from = receiver.created - HANDOFF_DELAY;
        let is_free = |h: &&Proc| {
            let taken = self.claims.iter().any(|c| c.key != claim.key && c.host == Some((h.pid, h.created)));
            !taken && !h.command.contains("--headless")
        };
        let gap = |host: &Proc| match (receiver.ended(), host.ended()) {
            (Some(receiver), Some(host)) => (host - receiver).abs(),
            (None, None) => 0,
            _ => i64::MAX,
        };
        let started = self.procs.started_between("conhost.exe", from, receiver.created);
        let mut hosts: Vec<(i64, &Proc)> = started.into_iter().filter(is_free).map(|h| (gap(h), h)).collect();
        hosts.sort_by_key(|(gap, _)| *gap);
        let (best, host) = *hosts.first()?;
        let runner_up = hosts.get(1).map_or(i64::MAX, |(gap, _)| *gap);
        let sure = best <= SAME_MOMENT && runner_up > SAME_MOMENT.min(best.saturating_mul(4).max(CLEAR_LEAD));
        let client = self.procs.at(host.parent, host.created)?;
        Some(Handoff { host: (host.pid, host.created), client, sure })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch;
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use windows::Win32::UI::WindowsAndMessaging::*;

    const NEW_CONSOLE: u32 = 0x10;
    const NO_WINDOW: u32 = 0x0800_0000;

    fn wait_for(seen: &Receiver<Sighting>, time: Duration) -> Vec<Sighting> {
        let end = Instant::now() + time;
        while Instant::now() < end {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        seen.try_iter().collect()
    }

    fn begin() -> Receiver<Sighting> {
        let (send, seen) = channel();
        watch::start(start(send));
        wait_for(&seen, Duration::from_millis(300));
        seen
    }

    fn running_in_wine() -> bool {
        std::env::var("WINEPREFIX").is_ok()
    }

    fn tenths(n: i64) -> i64 {
        n * clock::SECOND / 10
    }

    impl Keeper {
        fn born(&mut self, pid: u32, parent: u32, name: &str, created: i64, ended: Option<i64>) {
            let (created, ended) = (tenths(created), ended.map(tenths));
            self.procs.add_newborn(Proc {
                pid,
                parent,
                created,
                ended,
                name: name.into(),
                ..Default::default()
            });
        }

        fn flash(&mut self, pid: u32, name: &str, start: i64, end: i64) {
            self.born(pid, 1, name, start, Some(end));
            self.born(pid + 1, pid, "conhost.exe", start, Some(end));
            self.born(pid + 2, 1, "OpenConsole.exe", start + 2, Some(end));
        }

        fn hidden(&mut self, pid: u32, name: &str, start: i64, end: i64) {
            self.born(pid, 1, name, start, Some(end));
            self.born(pid + 1, pid, "conhost.exe", start, Some(end));
        }

        fn blamed(&self, key: u64) -> (String, bool) {
            let flash =
                Flash { key, kind: Kind::Terminal, pid: 5, at: tenths(200), lasted: Duration::from_secs(1) };
            let (proc, sure) = self.culprit(&flash).unwrap();
            (proc.name.clone(), sure)
        }
    }

    fn keeper() -> Keeper {
        let mut keeper = Keeper::default();
        keeper.born(1, 0, "svchost.exe", 0, None);
        keeper.born(5, 1, "WindowsTerminal.exe", 1, None);
        keeper
    }

    #[test]
    fn hidden_consoles_are_not_blamed_for_terminal_windows() {
        let mut k = keeper();
        k.flash(10, "backup.exe", 100, 130);
        k.hidden(20, "git.exe", 101, 105);
        k.hidden(30, "node.exe", 104, 130);
        k.claim(1, tenths(107));
        assert_eq!(k.blamed(1), ("backup.exe".into(), true));
    }

    #[test]
    fn a_close_call_is_not_called_sure() {
        let mut k = keeper();
        k.flash(10, "backup.exe", 100, 130);
        k.hidden(20, "node.exe", 101, 130);
        k.claim(1, tenths(107));
        assert!(!k.blamed(1).1);
    }

    #[test]
    fn two_flashes_close_together_get_two_names() {
        let mut k = keeper();
        k.flash(10, "first.exe", 100, 130);
        k.flash(20, "second.exe", 101, 131);
        k.claim(1, tenths(107));
        k.claim(2, tenths(108));
        k.settle(1);
        k.settle(2);
        assert_eq!(k.blamed(1).0, "first.exe");
        assert_eq!(k.blamed(2).0, "second.exe");
    }

    #[test]
    fn a_terminal_you_opened_is_just_terminal() {
        let mut k = keeper();
        k.hidden(20, "git.exe", 80, 85);
        k.born(6, 5, "OpenConsole.exe", 101, None);
        k.claim(1, tenths(105));
        assert_eq!(k.blamed(1), ("WindowsTerminal.exe".into(), true));
    }

    #[test]
    fn a_very_slow_start_is_not_called_sure() {
        let mut k = keeper();
        k.born(10, 1, "backup.exe", 10, Some(200));
        k.born(11, 10, "conhost.exe", 10, Some(200));
        k.born(12, 1, "OpenConsole.exe", 100, Some(200));
        k.claim(1, tenths(190));
        assert_eq!(k.blamed(1), ("WindowsTerminal.exe".into(), false));
        k.claims.clear();
        assert!(!k.blamed(1).1);
    }

    #[test]
    fn catches_a_real_console_that_flashes() {
        let seen = begin();
        let mut child = Command::new("cmd.exe")
            .args(["/c", "ping -n 2 127.0.0.1 >nul & rem flash-test"])
            .creation_flags(NEW_CONSOLE)
            .spawn()
            .unwrap();
        let mut noise = vec![];
        for _ in 0..12 {
            noise.push(Command::new("cmd.exe").args(["/c", "rem hidden"]).creation_flags(NO_WINDOW).spawn());
            std::thread::sleep(Duration::from_millis(50));
        }
        let seen = wait_for(&seen, Duration::from_secs(5));
        noise.into_iter().for_each(|n| drop(n.unwrap().wait()));
        child.wait().unwrap();
        watch::stop();
        for s in &seen {
            println!("{} ({}) for {:?}, sure: {}", s.chain[0].name, s.chain[0].command, s.lasted, s.sure);
        }
        let ours = seen.iter().find(|s| s.chain[0].pid == child.id()).expect("the flash was missed");
        let command = &ours.chain[0].command;
        assert!(command.contains("flash-test") || running_in_wine(), "{command}");
        assert_eq!(ours.chain[1].pid, std::process::id());
        assert_eq!(seen.len(), 1);
    }

    #[test]
    fn looking_for_newborns_is_cheap() {
        if running_in_wine() {
            return;
        }
        let mut newborns = Newborns::new().expect("NtGetNextProcess is missing");
        let mut child =
            Command::new("cmd.exe").args(["/c", "rem newborn"]).creation_flags(NO_WINDOW).spawn().unwrap();
        let mut found = vec![];
        while child.try_wait().unwrap().is_none() {
            found.extend(newborns.collect());
            std::thread::sleep(LOOK_EVERY);
        }
        found.extend(newborns.collect());
        let ours = found.iter().find(|p| p.pid == child.id()).expect("the newborn was missed");
        assert!(ours.is("cmd.exe"));
        let start = Instant::now();
        for _ in 0..100 {
            newborns.collect();
        }
        let each = start.elapsed() / 100;
        let start = Instant::now();
        Procs::default().scan();
        println!("one look takes {each:?}, one full scan takes {:?}", start.elapsed());
        assert!(each < Duration::from_millis(1));
    }
}
