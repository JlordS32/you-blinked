use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::*;

use crate::clock;
use crate::eye::{self, Pose};
use crate::report::Report;

pub const WIDTH: i32 = 460;
pub const HEIGHT: i32 = 730;
pub const MIN_HEIGHT: i32 = LIST + 2 * ROW;

const PANEL: i32 = 520;
const ROW: i32 = 34;
const LIST: i32 = PANEL + 38;
const EDGE: i32 = 16;
const EYE: i32 = 80;
const CARD_TOP: i32 = 80;
const CARD_BOTTOM: i32 = PANEL - 58;
const BAR: i32 = 28;
const BORDER: i32 = 3;
const INSET: i32 = EDGE + 14;
const BUTTON_TOP: i32 = PANEL - 46;
const BUTTON_WIDTH: i32 = 101;
const BUTTON_HEIGHT: i32 = 32;
const BUTTON_GAP: i32 = 8;

const YELLOW: u32 = 0xFFD21F;
const AMBER: u32 = 0xD99400;
const INK: u32 = 0x17130F;
const SOOT: u32 = 0x30271C;
const PAPER: u32 = 0xFFF8E4;
const MUTED: u32 = 0x625742;
const DUST: u32 = 0xB9AD95;
const EMBER: u32 = 0xF2542D;
const RUST: u32 = 0x9E2F14;

pub struct View<'a> {
    pub reports: &'a [Report],
    pub selected: Option<u64>,
    pub scroll: usize,
    pub pose: Pose,
    pub copied: bool,
    pub unseen: usize,
    pub focus: Option<Spot>,
    pub scale: f32,
    pub width: i32,
    pub height: i32,
}

impl View<'_> {
    pub fn current(&self) -> Option<&Report> {
        self.selected.and_then(|id| self.reports.iter().find(|r| r.id == id)).or(self.reports.last())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Row(usize),
    Newest,
    Copy,
    ShowFile,
    SwitchTask,
    Ignore,
}

pub const BUTTONS: [Spot; 4] = [Spot::Copy, Spot::ShowFile, Spot::SwitchTask, Spot::Ignore];

struct Pen {
    dc: HDC,
    scale: f32,
}

#[derive(Clone, Copy)]
struct Text {
    size: i32,
    bold: bool,
    mono: bool,
    colour: u32,
}

const fn text(size: i32, colour: u32) -> Text {
    Text { size, bold: false, mono: false, colour }
}

const fn bold(size: i32, colour: u32) -> Text {
    Text { size, bold: true, mono: false, colour }
}

fn colour(rgb: u32) -> COLORREF {
    COLORREF((rgb & 0xFF) << 16 | (rgb & 0xFF00) | rgb >> 16)
}

impl Pen {
    fn px(&self, n: i32) -> i32 {
        (n as f32 * self.scale).round() as i32
    }

    fn fill(&self, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
        let r = RECT { left: self.px(x), top: self.px(y), right: self.px(x + w), bottom: self.px(y + h) };
        unsafe {
            let brush = CreateSolidBrush(colour(rgb));
            FillRect(self.dc, &r, brush);
            let _ = DeleteObject(brush.into());
        }
    }

    fn with_font<T>(&self, style: Text, work: impl FnOnce(i32) -> T) -> T {
        let face = if style.mono { "Consolas\0" } else { "Segoe UI\0" };
        let face: Vec<u16> = face.encode_utf16().collect();
        unsafe {
            let font = CreateFontW(
                -self.px(style.size),
                0,
                0,
                0,
                if style.bold { 700 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                PCWSTR(face.as_ptr()),
            );
            let old = SelectObject(self.dc, font.into());
            SetBkMode(self.dc, TRANSPARENT);
            SetTextColor(self.dc, colour(style.colour));
            let mut metrics = TEXTMETRICW::default();
            let _ = GetTextMetricsW(self.dc, &mut metrics);
            let done = work(metrics.tmHeight);
            SelectObject(self.dc, old);
            let _ = DeleteObject(font.into());
            done
        }
    }

    fn line(&self, style: Text) -> i32 {
        self.with_font(style, |line| (line as f32 / self.scale).ceil() as i32)
    }

    fn lines_that_fit(&self, room: i32, most: i32, style: Text) -> i32 {
        (room / self.line(style).max(1)).clamp(0, most)
    }

    fn text(
        &self,
        words: &str,
        (x, y, w): (i32, i32, i32),
        lines: i32,
        style: Text,
        extra: DRAW_TEXT_FORMAT,
        shows: bool,
    ) -> i32 {
        if lines < 1 {
            return 0;
        }
        let mut words: Vec<u16> = words.encode_utf16().collect();
        words.reserve(8);
        self.with_font(style, |line| unsafe {
            let (left, top) = (self.px(x), self.px(y));
            let mut r = RECT { left, top, right: left + self.px(w), bottom: top + line * lines };
            let wrap = if lines == 1 { DT_SINGLELINE } else { DT_WORDBREAK | DT_EDITCONTROL };
            let flags = DT_NOPREFIX | DT_END_ELLIPSIS | wrap | extra;
            let mut fit = r;
            DrawTextW(self.dc, &mut words.clone(), &mut fit, flags | DT_CALCRECT);
            if shows {
                DrawTextW(self.dc, &mut words, &mut r, flags);
            }
            let used = (fit.bottom - fit.top).min(line * lines);
            (used as f32 / self.scale).ceil() as i32
        })
    }

    fn write(
        &self,
        words: &str,
        at: (i32, i32, i32),
        lines: i32,
        style: Text,
        extra: DRAW_TEXT_FORMAT,
    ) -> i32 {
        at.1 + self.text(words, at, lines, style, extra, true)
    }

    fn height(&self, words: &str, width: i32, lines: i32, style: Text) -> i32 {
        self.text(words, (0, 0, width), lines, style, DT_LEFT, false)
    }
}

pub fn eye_area(width: i32) -> (i32, i32, i32) {
    ((width - EYE) / 2, 0, EYE)
}

pub fn rows(height: i32) -> usize {
    ((height - LIST) / ROW).max(1) as usize
}

pub fn card_area(width: i32) -> (i32, i32, i32, i32) {
    (EDGE, CARD_TOP, width - 2 * EDGE, CARD_BOTTOM - CARD_TOP)
}

pub fn newest_area(width: i32) -> (i32, i32, i32, i32) {
    (width - EDGE - 140, PANEL + 6, 140, 27)
}

pub fn row_area(place: usize, width: i32) -> (i32, i32, i32, i32) {
    (0, LIST + place as i32 * ROW, width, ROW)
}

pub fn button_area(place: usize) -> (i32, i32, i32, i32) {
    (EDGE + place as i32 * (BUTTON_WIDTH + BUTTON_GAP), BUTTON_TOP, BUTTON_WIDTH, BUTTON_HEIGHT)
}

pub fn buttons(report: &Report) -> Vec<Spot> {
    let is_offered = |spot: &Spot| match spot {
        Spot::ShowFile => !report.file().is_empty(),
        Spot::SwitchTask => report.task.is_some(),
        Spot::Ignore => !report.key.is_empty(),
        _ => true,
    };
    BUTTONS.into_iter().filter(is_offered).collect()
}

pub fn label(spot: Spot, report: &Report, copied: bool) -> &'static str {
    match spot {
        Spot::Copy if copied => "Copied",
        Spot::Copy => "Copy details",
        Spot::ShowFile if report.script.is_some() => "Show script",
        Spot::ShowFile => "Show app",
        Spot::SwitchTask if report.task.as_ref().is_some_and(|t| !t.on) => "Turn task on",
        Spot::SwitchTask => "Turn task off",
        Spot::Ignore => "Ignore",
        Spot::Newest | Spot::Row(_) => "",
    }
}

pub fn spot_at(x: i32, y: i32, height: i32, buttons: &[Spot]) -> Option<Spot> {
    for (place, &spot) in buttons.iter().enumerate() {
        let (left, top, wide, high) = button_area(place);
        if (left..left + wide).contains(&x) && (top..top + high).contains(&y) {
            return Some(spot);
        }
    }
    if (PANEL..LIST).contains(&y) {
        return Some(Spot::Newest);
    }
    let row = (y - LIST).div_euclid(ROW);
    (0..rows(height) as i32).contains(&row).then_some(Spot::Row(row as usize))
}

pub fn paint(dc: HDC, view: &View) {
    let pen = Pen { dc, scale: view.scale };
    pen.fill(0, 0, view.width + 1, PANEL, YELLOW);
    pen.fill(0, PANEL, view.width + 1, view.height - PANEL + 1, INK);
    match view.current() {
        Some(report) => answer(&pen, view, report),
        None => waiting(&pen, view),
    }
    list(&pen, view);
}

fn header(pen: &Pen, view: &View, pose: Pose, left: &str, right: &str) {
    let (x, y, size) = eye_area(view.width);
    eye::draw(pen.dc, pen.px(x), pen.px(y), pen.px(size), pose, YELLOW);
    let style = bold(20, INK);
    pen.write(left, (EDGE, 32, x - EDGE - 12), 1, style, DT_RIGHT);
    pen.write(right, (x + size + 12, 32, view.width - x - size - 12 - EDGE), 1, style, DT_LEFT);
}

fn card(pen: &Pen, view: &View, title: &str) {
    let wide = view.width - 2 * EDGE;
    let high = CARD_BOTTOM - CARD_TOP;
    pen.fill(EDGE + 5, CARD_TOP + 5, wide, high, AMBER);
    pen.fill(EDGE, CARD_TOP, wide, high, INK);
    pen.fill(EDGE + BORDER, CARD_TOP + BAR, wide - 2 * BORDER, high - BAR - BORDER, PAPER);
    let right = EDGE + wide;
    pen.write(title, (INSET, CARD_TOP + 5, wide - 100), 1, text(13, PAPER), DT_LEFT);
    pen.fill(right - 58, CARD_TOP + 17, 10, 2, DUST);
    pen.fill(right - 41, CARD_TOP + 9, 10, 10, DUST);
    pen.fill(right - 39, CARD_TOP + 11, 6, 6, INK);
    pen.fill(right - 25, CARD_TOP + 6, 18, 16, EMBER);
    pen.write("\u{00D7}", (right - 25, CARD_TOP + 3, 18), 1, bold(16, INK), DT_CENTER);
}

pub const WAITING: [&str; 3] = [
    "What just flashed?",
    "Leave me running. When a window pops up and vanishes, I'll tell you what it was and why.",
    "Close this window and I'll keep watching from the tray, next to the clock.",
];

fn waiting(pen: &Pen, view: &View) {
    header(pen, view, eye::SLEEPY, "All quiet.", "z z z");
    card(pen, view, "Keeping an eye out");
    let wide = view.width - 2 * INSET;
    let y = pen.write(WAITING[0], (INSET, 150, wide), 2, bold(32, INK), DT_CENTER);
    let y = pen.write(WAITING[1], (INSET + 8, y + 18, wide - 16), 4, text(18, INK), DT_CENTER);
    pen.fill(view.width / 2 - 24, y + 22, 48, 4, YELLOW);
    pen.write(WAITING[2], (INSET + 8, y + 46, wide - 16), 4, text(15, MUTED), DT_CENTER);
}

fn answer(pen: &Pen, view: &View, report: &Report) {
    header(pen, view, view.pose, "You blinked.", "I didn't.");
    card(pen, view, &format!("On screen for {}", report.facts()));
    let wide = view.width - 2 * INSET;
    let limit = evidence(pen, view, report) - 4;
    let fit = |y: i32, most: i32, style: Text| pen.lines_that_fit(limit - y, most, style);
    let put = |words: &str, y: i32, most: i32, style: Text| {
        pen.write(words, (INSET, y, wide), fit(y, most, style), style, DT_LEFT)
    };
    let y = put(report.opening(), CARD_TOP + BAR + 6, 1, text(16, MUTED));
    let mut y = put(&report.name, y, 2, bold(30, INK));
    if let Some(runner) = &report.runner {
        y = put(&format!("run by {runner}"), y, 1, text(15, MUTED));
    }
    y = put(&report.why, y + 8, 4, text(16, INK));
    let notes = report.notes();
    if !notes.is_empty() {
        let tone = if notes.starts_with("Not signed") { RUST } else { MUTED };
        put(&notes, y + 4, 2, text(13, tone));
    }
    for (place, spot) in buttons(report).into_iter().enumerate() {
        if view.focus == Some(spot) {
            let (x, y, wide, high) = button_area(place);
            pen.fill(x - 3, y - 3, wide + 6, high + 6, RUST);
        }
        button(pen, place, spot, label(spot, report, view.copied));
    }
}

fn evidence(pen: &Pen, view: &View, report: &Report) -> i32 {
    let wide = view.width - 2 * INSET;
    let small = text(13, MUTED);
    let mono = Text { mono: true, ..text(13, PAPER) };
    let trail = format!("How it started: {}", report.trail);
    let command = report.shown_command();
    let trail_high = pen.height(&trail, wide, 2, small);
    let command_high = pen.height(&command, wide - 16, 3, mono);
    let strip = CARD_BOTTOM - BORDER - 8 - command_high - 12;
    let top = strip - 6 - trail_high;
    pen.write(&trail, (INSET, top, wide), 2, small, DT_LEFT);
    pen.fill(INSET - 4, strip, wide + 8, command_high + 12, INK);
    pen.write(&command, (INSET + 4, strip + 6, wide - 8), 3, mono, DT_LEFT);
    top
}

fn button(pen: &Pen, place: usize, spot: Spot, words: &str) {
    let (x, y, wide, high) = button_area(place);
    let main = spot == Spot::Copy;
    pen.fill(x + 3, y + 3, wide, high, AMBER);
    pen.fill(x, y, wide, high, INK);
    if !main {
        pen.fill(x + 2, y + 2, wide - 4, high - 4, PAPER);
    }
    let style = bold(13, if main { YELLOW } else { INK });
    pen.write(words, (x, y + 7, wide), 1, style, DT_CENTER);
}

fn list(pen: &Pen, view: &View) {
    let wide = view.width - 2 * EDGE;
    let head = PANEL + 10;
    if view.reports.is_empty() {
        pen.write("Nothing has flashed yet.", (EDGE, head, wide), 1, text(15, DUST), DT_LEFT);
        return;
    }
    pen.write("Caught so far", (EDGE, head, wide), 1, bold(15, YELLOW), DT_LEFT);
    if view.unseen == 0 {
        pen.write(&view.reports.len().to_string(), (EDGE, head, wide), 1, text(15, DUST), DT_RIGHT);
    } else {
        let (left, top, wide, high) = newest_area(view.width);
        pen.fill(left, top, wide, high, YELLOW);
        let words = format!("{} new, show me", view.unseen);
        pen.write(&words, (left, head, wide), 1, bold(14, INK), DT_CENTER);
    }
    let current = view.selected.or(view.reports.last().map(|r| r.id));
    let name_width = (wide - 70) * 50 / 100;
    let short_left = 70 + name_width + 10;
    for (i, report) in view.reports.iter().rev().skip(view.scroll).take(rows(view.height)).enumerate() {
        let y = LIST + i as i32 * ROW;
        if Some(report.id) == current {
            pen.fill(0, y, view.width + 1, ROW, SOOT);
            pen.fill(0, y, 5, ROW, YELLOW);
        }
        let time = clock::time_of_day(report.at);
        pen.write(&time, (EDGE, y + 8, 64), 1, text(14, DUST), DT_LEFT);
        pen.write(&report.name, (EDGE + 70, y + 7, name_width), 1, bold(15, PAPER), DT_LEFT);
        pen.write(&report.short, (EDGE + short_left, y + 8, wide - short_left), 1, text(14, DUST), DT_RIGHT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_was_clicked() {
        let mut report = Report { path: "a.exe".into(), key: "a".into(), ..Default::default() };
        let offered = buttons(&report);
        assert_eq!(offered, [Spot::Copy, Spot::ShowFile, Spot::Ignore]);
        for (place, &spot) in offered.iter().enumerate() {
            let (x, y, wide, _) = button_area(place);
            assert_eq!(spot_at(x + 5, y + 5, HEIGHT, &offered), Some(spot));
            assert_eq!(spot_at(x + wide + 2, y + 5, HEIGHT, &offered), None);
        }
        report.path.clear();
        assert_eq!(buttons(&report), [Spot::Copy, Spot::Ignore]);
        assert_eq!(spot_at(50, PANEL + 5, HEIGHT, &[]), Some(Spot::Newest));
        assert_eq!(spot_at(50, LIST + ROW + 1, HEIGHT, &[]), Some(Spot::Row(1)));
        assert_eq!(rows(HEIGHT), 5);
    }
}
