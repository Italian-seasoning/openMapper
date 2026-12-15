//! The signal plan assistant in a junction's properties, and the light program check.
//!
//! The assistant proposes a plan for the junction's movements (see [`crate::signal_plan`]):
//! the template that fits it, with each stage's green and the yellow, all-red and red-yellow
//! times, all editable before it is applied; it shows the movements' conflict matrix and what
//! the check finds in the plan as it stands. Apply makes the junction again with it (one undo
//! step). The check also runs on whatever program the crossing editor's lights page shows: red
//! marks on its timeline and a list under it.

use std::sync::Arc;

use egui::{Color32, Pos2, RichText, Sense, Stroke, Vec2};

use crate::crossing_edit::Crossing;
use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::junction::Options;
use crate::signal_conflicts::{self as sc, Finding, Kind, Stream};
use crate::signal_plan::{self as sp, Choice, Layout, Template};
use crate::theme::pal;

const CLASH: Color32 = Color32::from_rgb(232, 84, 72);
const GIVES_WAY: Color32 = Color32::from_rgb(222, 168, 64);

/// The junction as a plan sees it: its arms as the lane connector last read them (their
/// widths give the crossings' lengths), else only their headings.
fn layout(ed: &Editor, id: i64, arms: &[f64], new: &Options) -> Layout {
    let left_hand = ed.doc.as_ref().is_some_and(|d| d.global.left_hand_traffic);
    if let Some((_, view)) = ed.lane_links.view.as_ref().filter(|v| v.0 == id) {
        let outs: Vec<f64> = view.arms.iter().map(|a| a.out).collect();
        let ways = new.lanes.as_deref().map(|l| view.ways(Some(l)).into_iter().map(|w| (w.0, w.1, w.2)).collect());
        let walks = view.arms.iter().enumerate().filter(|(_, a)| new.crossing_at(a.out)).map(|(i, a)| (i, a.right_w + a.left_w + 1.0)).collect();
        return Layout { outs, ways, walks, left_hand };
    }
    let walks = arms.iter().enumerate().filter(|(_, h)| new.crossing_at(**h)).map(|(i, _)| (i, 9.0)).collect();
    Layout { outs: arms.to_vec(), ways: None, walks, left_hand }
}

/// The assistant, inside a junction's section: the plan chosen goes into `new`, and `apply` is
/// set when it changes. Shown while the junction has its lights on, and on a crossing piece.
pub fn section(ui: &mut egui::Ui, ed: &mut Editor, id: i64, arms: &[f64], new: &mut Options, apply: &mut bool) {
    if !(new.lights || new.mid_crossing) {
        return;
    }
    let l = layout(ed, id, arms, new);
    let Some(proposed) = sp::propose(&l) else { return };
    ui.add_space(4.0);
    ui.label(RichText::new(tr("Signal plan", "План светофорного регулирования")).strong());
    // (the plan being edited, kept until it is applied)
    let key = egui::Id::new(("signal plan", id));
    let mut draft: Choice = ui.data_mut(|d| d.get_temp::<Choice>(key)).or_else(|| new.plan.clone()).unwrap_or_else(|| proposed.clone());
    egui::ComboBox::from_id_salt(("signal template", id)).selected_text(draft.template.name()).width(ui.available_width().min(260.0)).show_ui(ui, |ui| {
        for t in Template::ALL.into_iter().filter(|t| t.fits(&l)) {
            let label = if t == proposed.template { format!("{} ({})", t.name(), tr("proposed", "предложен")) } else { t.name().to_string() };
            if ui.selectable_label(draft.template == t, label).clicked() && draft.template != t {
                // (another template has other stages: their greens start afresh)
                draft.template = t;
                draft.times.greens.clear();
            }
        }
    });
    let Some(plan) = sp::build(&draft, &l) else { return };
    draft.times.greens = plan.times.greens.clone();
    let titles = plan.stage_titles();
    egui::Grid::new(("signal times", id)).num_columns(2).spacing(Vec2::new(6.0, 3.0)).show(ui, |ui| {
        for (k, g) in draft.times.greens.iter_mut().enumerate() {
            ui.label(RichText::new(format!("{} {}", tr("Green, stage", "Зелёный, фаза"), k + 1)).small()).on_hover_text(&titles[k]);
            ui.add(egui::DragValue::new(g).speed(0.5).range(3.0..=180.0).suffix(" s")).on_hover_text(&titles[k]);
            ui.end_row();
        }
        let t = &mut draft.times;
        for (name, v) in [(tr("Yellow", "Жёлтый"), &mut t.yellow), (tr("All red", "Всем красный"), &mut t.all_red), (tr("Red and yellow", "Красный и жёлтый"), &mut t.red_yellow)] {
            ui.label(RichText::new(name).small());
            ui.add(egui::DragValue::new(v).speed(0.1).range(0.0..=20.0).suffix(" s"));
            ui.end_row();
        }
    });
    let Some(plan) = sp::build(&draft, &l) else { return };
    let streams = sc::plan_streams(&plan, &l.outs);
    let conflicts = sc::conflicts(&streams);
    let found = sc::check(&plan.program(), &streams, &conflicts);
    matrix(ui, &streams, &conflicts, &found);
    findings(ui, &streams, &found);
    ui.horizontal_wrapped(|ui| {
        let changed = new.plan.as_ref() != Some(&draft) || !new.lights;
        if ui.add_enabled(changed, egui::Button::new(icons::labelled(Icon::Check, tr("Apply", "Применить")))).clicked() {
            new.plan = Some(draft.clone());
            new.lights = true;
            *apply = true;
        }
        if new.plan.is_some() && ui.small_button(tr("Remove the plan", "Убрать план")).clicked() {
            new.plan = None;
            draft = proposed.clone();
            *apply = true;
        }
        // (a crossing piece taken out: made again with no crossing, the road is joined across)
        if new.mid_crossing && ui.small_button(tr("Take the crossing out", "Убрать переход")).on_hover_text(tr("The piece goes and the road is joined across the gap again", "Кусок убирается, и дорога снова соединяется через разрыв")).clicked() {
            *new = Options { signs: new.signs.clone(), ..Options::default() };
            *apply = true;
        }
    });
    ui.data_mut(|d| d.insert_temp(key, draft));
}

/// How two movements meet, in words.
fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Crossing => tr("They cross", "Пересекаются"),
        Kind::Merging => tr("They merge", "Сливаются"),
        Kind::Opposing => tr("The turn gives way", "Поворот уступает"),
        Kind::Pedestrian => tr("Pedestrians", "Пешеходы"),
    }
}

/// The conflict matrix: a square for each pair of movements, red where they must not go
/// together, amber where one gives way, filled where the program lets them go at once.
fn matrix(ui: &mut egui::Ui, streams: &[Stream], conflicts: &[sc::Conflict], found: &[Finding]) {
    let n = streams.len();
    if n == 0 {
        return;
    }
    let together = |a: usize, b: usize| {
        let (la, lb) = (streams[a].light, streams[b].light);
        found.iter().any(|f| matches!(f, Finding::Together { a: x, b: y, .. } if { let (fx, fy) = (streams[*x].light, streams[*y].light); (fx, fy) == (la, lb) || (fx, fy) == (lb, la) }))
    };
    let cell = 11.0f32;
    let gutter = 22.0f32;
    let size = Vec2::new(gutter + cell * n as f32, gutter + cell * n as f32);
    let (resp, p) = ui.allocate_painter(size, Sense::hover());
    let o = resp.rect.min + Vec2::new(gutter, gutter);
    p.rect_filled(resp.rect, 2.0, pal().view);
    for i in 0..n {
        let t = (i + 1).to_string();
        p.text(Pos2::new(o.x - 3.0, o.y + cell * (i as f32 + 0.5)), egui::Align2::RIGHT_CENTER, &t, egui::FontId::monospace(8.0), pal().view_text_dim);
        p.text(Pos2::new(o.x + cell * (i as f32 + 0.5), o.y - 3.0), egui::Align2::CENTER_BOTTOM, &t, egui::FontId::monospace(8.0), pal().view_text_dim);
    }
    let mut hover = None;
    for c in conflicts {
        for (r, col) in [(c.a, c.b), (c.b, c.a)] {
            let rect = egui::Rect::from_min_size(o + Vec2::new(cell * col as f32, cell * r as f32), Vec2::splat(cell - 1.0));
            let color = if c.permitted { GIVES_WAY } else { CLASH };
            if !c.permitted && together(c.a, c.b) {
                p.rect_filled(rect, 1.0, color);
            } else {
                p.rect_stroke(rect, 1.0, Stroke::new(1.2, color), egui::StrokeKind::Inside);
            }
            if resp.hover_pos().is_some_and(|h| rect.contains(h)) {
                hover = Some(format!("{} / {}: {}", streams[c.a].title, streams[c.b].title, kind_name(c.kind)));
            }
        }
    }
    if let Some(h) = hover {
        resp.on_hover_text(h);
    }
    ui.label(RichText::new(streams.iter().enumerate().map(|(i, s)| format!("{} {}", i + 1, s.title)).collect::<Vec<_>>().join(" · ")).small().color(pal().text_dim));
}

/// What the check finds, a line each (or that it finds nothing).
fn findings(ui: &mut egui::Ui, streams: &[Stream], found: &[Finding]) {
    if found.is_empty() {
        ui.label(RichText::new(tr("No conflicts: no two crossing streams are green at once", "Конфликтов нет: никакие два пересекающихся потока не получают зелёный одновременно")).small().color(pal().text_dim));
        return;
    }
    for f in found {
        ui.horizontal_wrapped(|ui| {
            ui.label(Icon::Warning.text(12.0).color(CLASH));
            ui.label(RichText::new(sc::describe(f, streams)).small().color(CLASH));
        });
    }
}

/// The check of a crossing's program as last worked out: it is worked out again only when the
/// crossing changes (a crossing of hundreds of paths is not followed every frame).
struct Checked {
    crossing: Crossing,
    streams: Vec<Stream>,
    found: Vec<Finding>,
}

fn checked(ui: &egui::Ui, c: &Crossing) -> Arc<Checked> {
    let key = egui::Id::new("light program check");
    if let Some(have) = ui.data(|d| d.get_temp::<Arc<Checked>>(key)).filter(|h| h.crossing == *c) {
        return have;
    }
    let streams = sc::object_streams(c);
    let found = sc::check(c, &streams, &sc::conflicts(&streams));
    let have = Arc::new(Checked { crossing: c.clone(), streams, found });
    ui.data_mut(|d| d.insert_temp(key, have.clone()));
    have
}

/// Red marks on the light program's timeline where the check finds something: on the rows of
/// the lights it is about, over the seconds it is about. `x` is where a second of the cycle is
/// drawn, `top` where the first row starts, `row_h` a row's height.
pub fn timeline_marks(ui: &egui::Ui, p: &egui::Painter, c: &Crossing, x: &dyn Fn(f32) -> f32, top: f32, row_h: f32) {
    let have = checked(ui, c);
    let cycle = c.cycle_len();
    for f in &have.found {
        for (light, from, to) in sc::marks(f, &have.streams, cycle) {
            let y = top + light as f32 * row_h;
            let r = egui::Rect::from_min_max(Pos2::new(x(from), y + row_h - 4.0), Pos2::new(x(to).max(x(from) + 2.0), y + row_h - 1.0));
            p.rect_filled(r, 0.0, CLASH);
            p.rect_stroke(egui::Rect::from_min_max(Pos2::new(x(from), y + 1.0), Pos2::new(x(to).max(x(from) + 2.0), y + row_h - 1.0)), 0.0, Stroke::new(1.0, CLASH), egui::StrokeKind::Inside);
        }
    }
}

/// The check's findings under the timeline.
pub fn findings_list(ui: &mut egui::Ui, c: &Crossing) {
    let have = checked(ui, c);
    if have.streams.is_empty() {
        return;
    }
    egui::CollapsingHeader::new(RichText::new(format!("{} ({})", tr("Conflicts", "Конфликты"), have.found.len())).small()).id_salt("light program conflicts").default_open(!have.found.is_empty()).show(ui, |ui| {
        findings(ui, &have.streams, &have.found);
    });
}
