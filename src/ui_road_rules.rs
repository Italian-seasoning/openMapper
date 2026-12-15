//! The Road types window's traffic rules of a road type (see [`crate::road_rules`]): a speed
//! limit, the traffic density and who may drive, for every lane and for each lane by itself,
//! and the button that puts them on every road of the type on the map.

use std::ops::RangeInclusive;

use egui::RichText;

use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::library::Library;
use crate::road_rules::{LaneRules, Vehicles};
use crate::theme::pal;

fn way_name(way: i32) -> &'static str {
    match way {
        0 => tr("Along the road", "По направлению дороги"),
        1 => tr("Against the road", "Против направления дороги"),
        _ => tr("Both ways", "В обе стороны"),
    }
}

/// A number set or not: a box to tick, the number once it is.
fn value(ui: &mut egui::Ui, v: &mut Option<f64>, start: f64, range: RangeInclusive<f64>, speed: f64, unset: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        if ui.checkbox(&mut on, "").changed() {
            *v = on.then_some(start);
            changed = true;
        }
        match v {
            Some(x) => changed |= ui.add(egui::DragValue::new(x).range(range).speed(speed).max_decimals(2)).changed(),
            None => {
                ui.label(RichText::new(unset).small().color(pal().text_dim));
            }
        }
    });
    changed
}

/// One row of the table: a lane's (or every lane's) speed, density and vehicles.
fn row(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, r: &mut LaneRules, unset: &str) -> bool {
    let mut changed = value(ui, &mut r.speed, 50.0, 5.0..=200.0, 1.0, unset);
    changed |= value(ui, &mut r.density, 1.0, 0.0..=10.0, 0.05, unset);
    let before = r.vehicles;
    egui::ComboBox::from_id_salt(id).width(130.0).selected_text(r.vehicles.map(Vehicles::name).unwrap_or(unset)).show_ui(ui, |ui| {
        ui.selectable_value(&mut r.vehicles, None, unset);
        for x in Vehicles::EVERY {
            ui.selectable_value(&mut r.vehicles, Some(x), x.name());
        }
    });
    changed || r.vehicles != before
}

/// The section for road type `rel`; an error to show when its settings could not be saved.
pub fn section(ui: &mut egui::Ui, ed: &mut Editor, lib: &Library, content: &std::path::Path, rel: &str) -> Option<String> {
    ui.add_space(8.0);
    ui.label(RichText::new(tr("Traffic rules for it", "Правила движения для неё")).strong());
    let a = lib.find(rel)?;
    if !a.from_content {
        ui.label(RichText::new(tr("Traffic rules are given to road types of the content folder (made here, or saved there by the spline editor). Roads of the installation's types keep the rules set on each road.", "Правила движения задаются типам дорог из папки контента (сделанным здесь или сохранённым туда редактором сплайнов). Дороги типов из установки сохраняют правила, заданные на каждой дороге.")).small().color(pal().text_dim));
        return None;
    }
    let mut r = ed.road_styles.rules(rel).cloned().unwrap_or_default();
    let before = r.clone();
    // (the lanes for cars, by their path number)
    let lanes: Vec<(i32, i32)> = a.spline_paths.iter().enumerate().filter(|(_, (kind, _))| *kind == 0).map(|(i, (_, way))| (i as i32, *way)).collect();
    egui::Grid::new("road type rules").num_columns(4).spacing([10.0, 4.0]).show(ui, |ui| {
        ui.label("");
        for h in [tr("Speed limit, km/h", "Ограничение скорости, км/ч"), tr("Traffic density ×", "Плотность трафика ×"), tr("Vehicles", "Транспорт")] {
            ui.label(RichText::new(h).small().color(pal().text_dim));
        }
        ui.end_row();
        ui.label(RichText::new(tr("Every lane", "Все полосы")).strong());
        row(ui, "rules every lane", &mut r.all, tr("Not set", "Не задано"));
        ui.end_row();
        for (i, way) in &lanes {
            ui.label(format!("#{i} · {}", way_name(*way)));
            let mut l = r.lanes.get(i).copied().unwrap_or_default();
            if row(ui, ("rules lane", *i), &mut l, tr("As every lane", "Как у всех полос")) {
                if l.is_empty() {
                    r.lanes.remove(i);
                } else {
                    r.lanes.insert(*i, l);
                }
            }
            ui.end_row();
        }
    });
    ui.label(RichText::new(tr("Put on the roads of this type built from now on (drawn, copied, cut, imported), on each lane by its path number: a mirrored road has them on the same lanes. Rules a road has already, set by hand or kept from the road it was cut from, stay.", "Ставятся на дороги этого типа, построенные с этого момента (нарисованные, скопированные, разрезанные, импортированные), на каждую полосу по номеру её пути: у зеркальной дороги — на те же полосы. Правила, которые у дороги уже есть, заданные вручную или от дороги, из которой её вырезали, остаются.")).small().color(pal().text_dim));
    let mut error = None;
    if r != before {
        ed.road_styles.set_rules(rel, r);
        ed.history.watch_built = ed.road_styles.wants_built();
        if let Err(e) = ed.road_styles.save(content) {
            error = Some(e.to_string());
        }
    }
    let can = ed.doc.is_some() && ed.road_styles.rules(rel).is_some();
    let b = ui.add_enabled(can, egui::Button::new(icons::labelled(Icon::Traffic, tr("Apply to all roads of this type", "Применить ко всем дорогам этого типа"))));
    if b.on_hover_text(tr("Put these rules on every road of this type on the map, in one step: in place of their rules of the same kinds", "Поставить эти правила на все дороги этого типа на карте одним шагом: вместо их правил тех же видов")).clicked() {
        let n = ed.type_rules_to_all(rel, &a.spline_paths);
        ed.toast(format!("{} {n}", tr("Traffic rules set on road pieces:", "Правила движения поставлены на куски дорог:")));
    }
    error
}
