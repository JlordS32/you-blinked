use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::*;

use crate::clock;
use crate::eye;
use crate::report::Report;

pub const WIDTH: i32 = 460;
pub const HEIGHT: i32 = 730;
pub const MIN_HEIGHT: i32 = LIST + 2 * ROW;

const PANEL: i32 = 480;
const ROW: i32 = 40;
const LIST: i32 = PANEL + 46;
const EDGE: i32 = 28;
const EYE: i32 = 76;
const BUTTON_TOP: i32 = PANEL - 50;
const BUTTON_WIDTH: i32 = 95;
const BUTTON_HEIGHT: i32 = 32;
const BUTTON_GAP: i32 = 8;

const YELLOW: u32 = 0xFFD60A;
const BLACK: u32 = 0x111111;
const DARKER: u32 = 0x2B2B2B;
const WHITE: u32 = 0xFFFFFF;
const GREY: u32 = 0xB5B5B5;
const BROWN: u32 = 0x4A3E00;

pub struct View<'a> {
    pub reports: &'a [Report],
    pub selected: Option<u64>,
    pub scroll: usize,
    pub openness: f32,
    pub copied: bool,
    pub unseen: usize,
    pub scale: f32,
    pub width: i32,
    pub height: i32,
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

const BUTTONS: [Spot; 4] = [Spot::Copy, Spot::ShowFile, Spot::SwitchTask, Spot::Ignore];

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

    fn write(
        &self,
        words: &str,
        (x, y, w): (i32, i32, i32),
        lines: i32,
        style: Text,
        extra: DRAW_TEXT_FORMAT,
    ) -> i32 {
        let face = if style.mono { "Consolas\0" } else { "Segoe UI\0" };
        let face: Vec<u16> = face.encode_utf16().collect();
        let mut words: Vec<u16> = words.encode_utf16().collect();
        words.reserve(8);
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
            let line = metrics.tmHeight;
            let (left, top) = (self.px(x), self.px(y));
            let mut r = RECT { left, top, right: left + self.px(w), bottom: top + line * lines };
            let wrap = if lines == 1 { DT_SINGLELINE } else { DT_WORDBREAK | DT_EDITCONTROL };
            let flags = DT_NOPREFIX | DT_END_ELLIPSIS | wrap | extra;
            let mut fit = r;
            DrawTextW(self.dc, &mut words.clone(), &mut fit, flags | DT_CALCRECT);
            DrawTextW(self.dc, &mut words, &mut r, flags);
            SelectObject(self.dc, old);
            let _ = DeleteObject(font.into());
            let used = (fit.bottom - fit.top).min(line * lines);
            y + (used as f32 / self.scale).ceil() as i32
        }
    }
}

pub fn eye_area(width: i32) -> (i32, i32, i32) {
    ((width - EYE) / 2, 10, EYE)
}

pub fn rows(height: i32) -> usize {
    ((height - LIST) / ROW).max(1) as usize
}

fn button_area(place: usize) -> (i32, i32, i32, i32) {
    (EDGE + place as i32 * (BUTTON_WIDTH + BUTTON_GAP), BUTTON_TOP, BUTTON_WIDTH, BUTTON_HEIGHT)
}

pub fn buttons(report: &Report) -> Vec<Spot> {
    let is_offered = |spot: &Spot| match spot {
        Spot::ShowFile => !report.file().is_empty(),
        Spot::SwitchTask => report.task.is_some(),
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
    pen.fill(0, PANEL, view.width + 1, view.height - PANEL + 1, BLACK);
    let (x, y, size) = eye_area(view.width);
    eye::draw(dc, pen.px(x), pen.px(y), pen.px(size), view.openness, YELLOW);
    let shown = view.selected.and_then(|id| view.reports.iter().find(|r| r.id == id));
    match shown.or(view.reports.last()) {
        Some(report) => answer(&pen, view, report),
        None => waiting(&pen, view),
    }
    list(&pen, view);
}

fn waiting(pen: &Pen, view: &View) {
    let wide = view.width - 2 * EDGE;
    let y = pen.write("What just flashed?", (EDGE, 122, wide), 1, bold(32, BLACK), DT_CENTER);
    let words = "Leave me running. When a window pops up and vanishes, I'll tell you what it was and why.";
    let y = pen.write(words, (EDGE, y + 14, wide), 4, text(18, BLACK), DT_CENTER);
    let words = "Close this window and I'll keep watching from the tray, next to the clock.";
    pen.write(words, (EDGE, y + 14, wide), 4, text(15, BROWN), DT_CENTER);
}

fn answer(pen: &Pen, view: &View, report: &Report) {
    let wide = view.width - 2 * EDGE;
    let left = DT_LEFT;
    pen.write(&report.facts(), (EDGE + 150, 91, wide - 150), 1, text(13, BROWN), DT_RIGHT);
    let y = pen.write(report.opening(), (EDGE, 88, wide), 1, text(16, BLACK), left);
    let mut y = pen.write(&report.name, (EDGE, y, wide), 2, bold(30, BLACK), left);
    if let Some(runner) = &report.runner {
        y = pen.write(&format!("run by {runner}"), (EDGE, y, wide), 1, text(15, BROWN), left);
    }
    y = pen.write(&report.why, (EDGE, y + 10, wide), 4, text(17, BLACK), left);
    if !report.notes().is_empty() {
        y = pen.write(&report.notes(), (EDGE, y + 4, wide), 1, text(13, BROWN), left);
    }
    y = pen.write(
        &format!("How it started: {}", report.trail),
        (EDGE, y + 10, wide),
        2,
        text(13, BROWN),
        left,
    );
    let mono = Text { mono: true, ..text(13, BLACK) };
    pen.write(&report.shown_command(), (EDGE, y + 6, wide), 3, mono, left);
    for (place, spot) in buttons(report).into_iter().enumerate() {
        let (x, y, wide, high) = button_area(place);
        pen.fill(x, y, wide, high, BLACK);
        pen.write(label(spot, report, view.copied), (x, y + 7, wide), 1, bold(13, YELLOW), DT_CENTER);
    }
}

fn list(pen: &Pen, view: &View) {
    let wide = view.width - 2 * EDGE;
    if view.reports.is_empty() {
        pen.write("Nothing has flashed yet.", (EDGE, PANEL + 16, wide), 1, text(15, GREY), DT_LEFT);
        return;
    }
    pen.write("Caught so far", (EDGE, PANEL + 14, wide), 1, bold(15, YELLOW), DT_LEFT);
    let count = match view.unseen {
        0 => view.reports.len().to_string(),
        new => format!("{new} new, show me"),
    };
    pen.write(&count, (EDGE, PANEL + 14, wide), 1, text(15, GREY), DT_RIGHT);
    let current = view.selected.or(view.reports.last().map(|r| r.id));
    let name_width = (wide - 70) * 48 / 100;
    let short_left = 70 + name_width + 10;
    for (i, report) in view.reports.iter().rev().skip(view.scroll).take(rows(view.height)).enumerate() {
        let y = LIST + i as i32 * ROW;
        if Some(report.id) == current {
            pen.fill(0, y, view.width + 1, ROW, DARKER);
            pen.fill(0, y, 5, ROW, YELLOW);
        }
        let time = clock::time_of_day(report.at);
        pen.write(&time, (EDGE, y + 11, 64), 1, text(14, GREY), DT_LEFT);
        pen.write(&report.name, (EDGE + 70, y + 9, name_width), 1, bold(15, WHITE), DT_LEFT);
        pen.write(&report.short, (EDGE + short_left, y + 11, wide - short_left), 1, text(14, GREY), DT_RIGHT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_was_clicked() {
        let mut report = Report { path: "a.exe".into(), ..Default::default() };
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
