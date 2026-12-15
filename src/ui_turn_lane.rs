//! Turning lanes in a junction's properties: per arm, a left-turn lane (a right-turn lane where
//! traffic keeps left) with its taper and storage, or a raised median ending as an island. The
//! plate is made again with each change, its road cut back or carried on again (one undo step).

use egui::{RichText, Vec2};

use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::junction::{ArmTurning, Options, TurnLane, DEFAULT_STORAGE, DEFAULT_TAPER, STORAGES, TAPERS};
use crate::roads;
use crate::theme::pal;
use crate::ui::{check, prop_row};

/// The turning lanes, inside the junction's section: those asked for go into `new`, and `apply`
/// is set when they change. `arms`: the junction's arms by their heading out.
pub fn section(ui: &mut egui::Ui, ed: &Editor, id: i64, arms: &[f64], new: &mut Options, apply: &mut bool) {
    // (what each arm's road allows, as the lane connector read it at the last tick)
    let Some(view) = ed.lane_links.view.as_ref().filter(|v| v.0 == id).map(|v| &v.1) else { return };
    let turning = |out: f64| view.arms.iter().filter(|a| apart(a.out, out) < 25.0).min_by(|a, b| apart(a.out, out).total_cmp(&apart(b.out, out))).map(|a| a.turning);
    if !arms.iter().any(|o| turning(*o).is_some_and(|t| t.lane.is_ok() || t.median)) {
        return;
    }
    let left_hand = ed.doc.as_ref().is_some_and(|d| d.global.left_hand_traffic);
    ui.add_space(4.0);
    ui.label(RichText::new(if left_hand { tr("Right-turn lanes", "Полосы для правого поворота") } else { tr("Left-turn lanes", "Полосы для левого поворота") }).strong());
    for (i, out) in arms.iter().enumerate() {
        let Some(ArmTurning { lane, median }) = turning(*out) else { continue };
        let at = new.turns.iter().position(|t| apart(t.out, *out) < 20.0);
        let asked = at.map(|n| new.turns[n]);
        let name = format!("{} {} ({:.0}°)", tr("Road", "Дорога"), i + 1, out);
        let mut on = asked.is_some_and(|t| t.has_lane());
        // (a road that cannot have one: why, on the box greyed out; one asked for before can be
        // given up)
        let resp = ui.add_enabled_ui(lane.is_ok() || on, |ui| check(ui, &mut on, name.as_str())).inner;
        if resp.changed() {
            new.turns.retain(|t| apart(t.out, *out) >= 20.0);
            if on {
                new.turns.push(TurnLane::lane(*out));
            }
            *apply = true;
        }
        if let Err(why) = lane {
            if !why.is_empty() {
                resp.on_disabled_hover_text(why);
            }
        }
        if let Some(t) = asked.filter(|t| t.has_lane()) {
            // (the lengths are applied with the button: the plate is not made again while dragging)
            let tid = egui::Id::new(("turning lane", id, (t.out * 10.0).round() as i64));
            let mut l: (f64, f64) = ui.data_mut(|d| *d.get_temp_mut_or_insert_with(tid, || (t.taper, t.storage)));
            ui.indent(("turning lane", i), |ui| {
                egui::Grid::new(("turning lane lengths", id, i)).num_columns(2).spacing(Vec2::new(6.0, 4.0)).show(ui, |ui| {
                    prop_row(ui, tr("Taper", "Отгон"), |ui| {
                        ui.add(egui::DragValue::new(&mut l.0).speed(0.5).range(TAPERS).suffix(" m"))
                            .on_hover_text(tr("How long the road takes to widen for the lane", "На каком протяжении дорога расширяется под полосу"));
                    });
                    prop_row(ui, tr("Storage", "Накопитель"), |ui| {
                        ui.add(egui::DragValue::new(&mut l.1).speed(0.5).range(STORAGES).suffix(" m"))
                            .on_hover_text(tr("How long the lane runs at its full width, for the cars waiting to turn", "Сколько полоса идёт в полную ширину, для машин, ждущих поворота"));
                    });
                });
                if (l.0 - t.taper).abs() > 1e-6 || (l.1 - t.storage).abs() > 1e-6 {
                    ui.horizontal(|ui| {
                        if ui.button(icons::labelled(Icon::Check, tr("Apply", "Применить"))).clicked() {
                            if let Some(n) = at {
                                new.turns[n] = TurnLane { taper: l.0, storage: l.1, ..t };
                                *apply = true;
                            }
                        }
                        if (l.0 - DEFAULT_TAPER).abs() > 1e-6 || (l.1 - DEFAULT_STORAGE).abs() > 1e-6 {
                            if ui.small_button(tr("Usual lengths", "Обычные длины")).clicked() {
                                l = (DEFAULT_TAPER, DEFAULT_STORAGE);
                            }
                        }
                    });
                }
            });
            ui.data_mut(|d| d.insert_temp(tid, l));
        } else if median {
            // (without a lane, a raised median can still end before the junction as a kerbed island)
            let mut island = asked.is_some();
            ui.indent(("median island", i), |ui| {
                if check(ui, &mut island, tr("Median ends as an island", "Разделительная полоса кончается островком")).on_hover_text(tr("The median stops short of the junction with a rounded, kerbed nose", "Разделительная полоса обрывается перед перекрёстком скруглённым носом с бордюром")).changed() {
                    new.turns.retain(|t| apart(t.out, *out) >= 20.0);
                    if island {
                        new.turns.push(TurnLane::island(*out));
                    }
                    *apply = true;
                }
            });
        }
    }
    ui.label(RichText::new(tr("The road is cut back by the taper and storage, and the junction takes its place: wider, the lane marked, its arrows set by the lanes through the junction", "Дорога укорачивается на отгон и накопитель, их место занимает перекрёсток: шире, с разметкой полосы и стрелками по полосам через перекрёсток")).small().color(pal().text_dim));
}

fn apart(a: f64, b: f64) -> f64 {
    (roads::norm_deg(a - b + 180.0) - 180.0).abs()
}
