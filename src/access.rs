use accesskit::{
    Action, ActionHandler, ActionRequest, ActivationHandler, Live, Node, NodeId, Rect, Role, TreeId,
    TreeInfo, TreeUpdate,
};
use accesskit_windows::SubclassingAdapter;
use std::cell::RefCell;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::clock;
use crate::report::Report;
use crate::view::{self, Spot, View};

pub const PRESSED: u32 = WM_APP + 4;

const ROOT: u64 = 1;
const ANSWER: u64 = 2;
const LIST: u64 = 3;
const NEWEST: u64 = 9;
const FIRST_BUTTON: u64 = 10;
const FIRST_ROW: u64 = 1000;

pub enum Press {
    Spot(Spot),
    Report(u64),
}

thread_local! {
    static ADAPTER: RefCell<Option<SubclassingAdapter>> = const { RefCell::new(None) };
}

struct Asker(fn() -> Option<TreeUpdate>);

impl ActivationHandler for Asker {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        (self.0)()
    }
}

struct Presser(isize);

impl ActionHandler for Presser {
    fn do_action(&mut self, request: ActionRequest) {
        if matches!(request.action, Action::Click | Action::Focus) {
            let (window, target) = (HWND(self.0 as _), WPARAM(request.target_node.0 as usize));
            let only_focus = LPARAM(isize::from(request.action == Action::Focus));
            let _ = unsafe { PostMessageW(Some(window), PRESSED, target, only_focus) };
        }
    }
}

pub fn start(window: HWND, tree: fn() -> Option<TreeUpdate>) {
    ADAPTER.set(Some(SubclassingAdapter::new(window, Asker(tree), Presser(window.0 as isize))));
}

pub fn stop() {
    ADAPTER.set(None);
}

pub fn update(tree: fn() -> Option<TreeUpdate>) {
    let events = ADAPTER.with_borrow_mut(|adapter| {
        let tree = tree()?;
        adapter.as_mut()?.update_if_active(|| tree)
    });
    if let Some(events) = events {
        events.raise();
    }
}

pub fn pressed(target: usize) -> Option<Press> {
    match target as u64 {
        NEWEST => Some(Press::Spot(Spot::Newest)),
        id if id >= FIRST_ROW => Some(Press::Report(id - FIRST_ROW)),
        id => {
            let place = id.checked_sub(FIRST_BUTTON)? as usize;
            view::BUTTONS.get(place).copied().map(Press::Spot)
        }
    }
}

fn button_id(spot: Spot) -> NodeId {
    let place = view::BUTTONS.iter().position(|&b| b == spot).unwrap_or(0);
    NodeId(FIRST_BUTTON + place as u64)
}

pub fn tree(view: &View) -> TreeUpdate {
    let area = |(x, y, w, h): (i32, i32, i32, i32)| {
        let side = |n: i32| f64::from(n) * f64::from(view.scale);
        Rect { x0: side(x), y0: side(y), x1: side(x + w), y1: side(y + h) }
    };
    let mut nodes = vec![];
    let mut inside = vec![NodeId(ANSWER)];
    let mut answer = Node::new(Role::Label);
    answer.set_live(Live::Polite);
    answer.set_bounds(area(view::card_area(view.width)));
    let current = view.current();
    answer.set_value(current.map_or_else(|| view::WAITING.join(" "), spoken));
    nodes.push((NodeId(ANSWER), answer));
    if let Some(report) = current {
        for (place, spot) in view::buttons(report).into_iter().enumerate() {
            let words = view::label(spot, report, view.copied);
            nodes.push((button_id(spot), button(words, area(view::button_area(place)))));
            inside.push(button_id(spot));
        }
    }
    if view.unseen > 0 {
        let words = format!("{} new, show me", view.unseen);
        nodes.push((NodeId(NEWEST), button(&words, area(view::newest_area(view.width)))));
        inside.push(NodeId(NEWEST));
    }
    let mut list = Node::new(Role::ListBox);
    list.set_label("Caught so far");
    let rows = view.reports.iter().rev().skip(view.scroll).take(view::rows(view.height)).enumerate();
    let mut ids = vec![];
    for (place, report) in rows {
        let mut row = Node::new(Role::ListBoxOption);
        row.set_label(format!("{}, {}, {}", report.name, report.short, clock::time_of_day(report.at)));
        row.set_selected(current.is_some_and(|c| c.id == report.id));
        row.set_bounds(area(view::row_area(place, view.width)));
        row.add_action(Action::Click);
        row.add_action(Action::Focus);
        ids.push(NodeId(FIRST_ROW + report.id));
        nodes.push((NodeId(FIRST_ROW + report.id), row));
    }
    let focus = match (view.focus, current) {
        (Some(spot), Some(_)) => button_id(spot),
        (_, Some(report)) if ids.contains(&NodeId(FIRST_ROW + report.id)) => NodeId(FIRST_ROW + report.id),
        _ => NodeId(ROOT),
    };
    list.set_children(ids);
    nodes.push((NodeId(LIST), list));
    inside.push(NodeId(LIST));
    let mut root = Node::new(Role::Window);
    root.set_label("You Blinked");
    root.set_children(inside);
    nodes.push((NodeId(ROOT), root));
    TreeUpdate { nodes, tree: Some(TreeInfo::new(NodeId(ROOT))), tree_id: TreeId::ROOT, focus }
}

fn spoken(report: &Report) -> String {
    let runner = report.runner.as_ref().map(|r| format!(", run by {r}")).unwrap_or_default();
    format!("{}{runner}. {} {}", report.headline(), report.why, report.notes()).trim().to_string()
}

fn button(words: &str, area: Rect) -> Node {
    let mut node = Node::new(Role::Button);
    node.set_label(words);
    node.set_bounds(area);
    node.add_action(Action::Click);
    node.add_action(Action::Focus);
    node
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eye::AWAKE;

    #[test]
    fn reads_out_the_answer_and_the_buttons() {
        let report = Report {
            id: 7,
            name: "a.bat".into(),
            why: "Acme started it.".into(),
            sure: true,
            path: "x".into(),
            key: "x".into(),
            ..Default::default()
        };
        let reports = [report];
        let view = View {
            reports: &reports,
            selected: None,
            scroll: 0,
            unseen: 0,
            copied: false,
            focus: Some(Spot::Ignore),
            pose: AWAKE,
            scale: 1.0,
            width: view::WIDTH,
            height: view::HEIGHT,
        };
        let update = tree(&view);
        let find = |id: u64| update.nodes.iter().find(|(n, _)| *n == NodeId(id)).map(|(_, node)| node);
        assert_eq!(find(ANSWER).unwrap().value(), Some("That was a.bat. Acme started it."));
        assert_eq!(update.focus, button_id(Spot::Ignore));
        assert!(find(FIRST_ROW + 7).unwrap().is_selected().unwrap());
        assert!(matches!(pressed(FIRST_BUTTON as usize), Some(Press::Spot(Spot::Copy))));
        assert!(matches!(pressed(FIRST_ROW as usize + 7), Some(Press::Report(7))));
        assert!(pressed(ANSWER as usize).is_none());
    }
}
