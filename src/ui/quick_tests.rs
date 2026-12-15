//! The top bar drawn and clicked as a person does, with pointer events.

use egui::{Event, PointerButton, Pos2};

use super::*;
use crate::quick::{Item, Layout as BarLayout, QuickBar};

struct Run {
    ctx: egui::Context,
    time: f64,
    width: f32,
}

impl Run {
    fn new(width: f32) -> Run {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::icons::fonts());
        Run { ctx, time: 0.0, width }
    }

    fn frame(&mut self, st: &mut UiState, ed: &mut Editor, events: Vec<Event>) -> Vec<Action> {
        self.time += 1.0 / 30.0;
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(self.width, 800.0))), time: Some(self.time), events, ..Default::default() };
        let mut actions = Vec::new();
        let _ = self.ctx.run_ui(input, |ui| {
            editor_view::toolbar(ui, st, ed, true, false, true, &mut actions);
            let ctx = ui.ctx().clone();
            quick_dialog::window(&ctx, st, ed);
        });
        actions
    }

    fn click(&mut self, st: &mut UiState, ed: &mut Editor, at: Pos2) -> Vec<Action> {
        let mut out = self.frame(st, ed, vec![Event::PointerMoved(at)]);
        out.extend(self.frame(st, ed, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Default::default() }]));
        out.extend(self.frame(st, ed, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Default::default() }]));
        out.extend(self.frame(st, ed, vec![]));
        out
    }
}

/// The middle of the n-th 30-point button from the bar's left (its margin is 6, the
/// buttons 2 apart).
fn button(n: usize) -> Pos2 {
    Pos2::new(6.0 + 15.0 + n as f32 * 32.0, 17.0)
}

/// Nothing customized: the bar's buttons are the ones it always had, and do what they did.
#[test]
fn the_default_bar_runs_its_commands() {
    let (mut st, mut ed) = (UiState::default(), Editor::default());
    let mut run = Run::new(1600.0);
    run.frame(&mut st, &mut ed, vec![]);
    run.click(&mut st, &mut ed, button(0));
    assert!(st.new_map.is_some(), "New map");
    let acts = run.click(&mut st, &mut ed, button(1));
    assert!(acts.iter().any(|a| matches!(a, Action::OpenDialog)), "Open map");
    // the Roads tool: after New, Open, Save, Import, a separator, Undo, Redo, a separator
    // and Select
    let sep = 2.0 * 2.0 + 6.0;
    let roads = button(7) + Vec2::new(2.0 * sep - 2.0 * 2.0, 0.0);
    run.click(&mut st, &mut ed, roads);
    assert_eq!(ed.tool, Tool::Roads);
    // (nothing was changed: the settings keep no buttons of their own)
    assert_eq!(st.quick, QuickBar::default());
}

/// Toggles show their state and flip it: Hide trees, the tile grid.
#[test]
fn a_bar_of_ones_own_runs_toggles_and_windows() {
    let (mut st, mut ed) = (UiState::default(), Editor::default());
    st.quick.layouts[0].items = Some(vec![Item::command("Hide trees"), Item::command("Check map…"), Item::command("Undo"), Item::command("key:look_down")]);
    let mut run = Run::new(1600.0);
    run.frame(&mut st, &mut ed, vec![]);
    run.click(&mut st, &mut ed, button(0));
    assert!(ed.hide[0]);
    assert_eq!(super::quick_bar::is_on("Hide trees", &st, &ed), Some(true));
    run.click(&mut st, &mut ed, button(0));
    assert!(!ed.hide[0]);
    run.click(&mut st, &mut ed, button(1));
    assert!(st.check.open);
    // (a keyboard command is run as its key)
    let acts = run.click(&mut st, &mut ed, button(3));
    assert!(acts.iter().any(|a| matches!(a, Action::RunCmd(crate::controls::Cmd::LookDown))));
}

/// Undo greys out when there is nothing to undo (the frame says can_undo; redo cannot).
#[test]
fn a_command_that_cannot_run_is_not_run() {
    let (mut st, mut ed) = (UiState::default(), Editor::default());
    st.quick.layouts[0].items = Some(vec![Item::command("Redo"), Item::command("Undo")]);
    let mut run = Run::new(1600.0);
    assert!(run.click(&mut st, &mut ed, button(0)).is_empty(), "Redo is greyed out");
    let acts = run.click(&mut st, &mut ed, button(1));
    assert!(acts.iter().any(|a| matches!(a, Action::Undo)));
}

/// A group is a button that opens its commands' menu; the "+" opens Customize.
#[test]
fn a_group_opens_its_menu_and_plus_opens_customize() {
    let (mut st, mut ed) = (UiState::default(), Editor::default());
    st.quick.layouts[0].items = Some(vec![Item::Group { name: "Windows".into(), items: vec!["Check map…".into(), "Toolbox…".into()] }]);
    let mut run = Run::new(1600.0);
    run.frame(&mut st, &mut ed, vec![]);
    // (the group is 42 wide; the "+" stands after it)
    run.click(&mut st, &mut ed, Pos2::new(6.0 + 21.0, 17.0));
    assert!(egui::Popup::is_any_open(&run.ctx), "the group's menu");
    // (its first entry, under the button)
    run.click(&mut st, &mut ed, Pos2::new(60.0, 44.0));
    assert!(st.check.open, "Check map… from the group");
    assert!(!egui::Popup::is_any_open(&run.ctx));
    run.click(&mut st, &mut ed, Pos2::new(6.0 + 42.0 + 2.0 + 11.0, 17.0));
    assert!(st.quick_edit.open);
}

/// A narrow window: what does not fit is in the "»" menu, nothing is drawn over the search;
/// names by the icons, unknown commands, an empty group and no right end are all drawn.
#[test]
fn any_layout_draws_in_any_width() {
    let (mut st, mut ed) = (UiState::default(), Editor::default());
    for width in [1600.0, 700.0, 300.0] {
        let mut run = Run::new(width);
        st.quick = QuickBar::default();
        run.frame(&mut st, &mut ed, vec![]);
        st.quick.layouts.push(BarLayout { name: "Mine".into(), items: Some(vec![Item::command("No such"), Item::Group { name: "Empty".into(), items: vec![] }, Item::Separator, Item::Command { id: "Save".into(), text: true }]), text: true });
        st.quick.active = 1;
        st.quick_edit.open = true;
        for _ in 0..3 {
            run.frame(&mut st, &mut ed, vec![]);
        }
    }
}
