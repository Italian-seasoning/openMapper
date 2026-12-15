//! Precise placement of a plain map, under the map of the world: a point of the map put at a
//! latitude and longitude pasted from a web map, the map moved by metres, its scale, and the
//! turn and the scale fitted from two points; the imagery made for an earlier placement is
//! made again for this one.

use egui::RichText;
use glam::DVec2;

use super::{ts, GeoUi};
use crate::doc::TileKey;
use crate::editor::Editor;
use crate::geo::{self as g, place::parse_lat_lon, Anchor};
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::install::Prefs;
use crate::theme::pal;

/// What the precise placement is working on.
pub(super) struct Precise {
    /// The map's point (world metres).
    point: [f64; 2],
    /// Where it lies, as pasted.
    coords: String,
    /// How far one press moves the map (m).
    step: f64,
    /// Two points of the map with their places on the Earth (point, lat, lon).
    pins: [Option<(DVec2, f64, f64)>; 2],
    note: Option<String>,
}

impl Default for Precise {
    fn default() -> Self {
        Precise { point: [0.0; 2], coords: String::new(), step: 1.0, pins: [None; 2], note: None }
    }
}

impl GeoUi {
    /// The placement with the orange tile's middle at (lat, lon), turned and scaled as before.
    pub(super) fn anchor_at(&self, tile: TileKey, lat: f64, lon: f64) -> Anchor {
        match self.file.anchor {
            Some(a) => Anchor { tile: [tile.0, tile.1], lat, lon, ..a },
            None => Anchor::new([tile.0, tile.1], lat, lon),
        }
    }

    fn place(&mut self, a: Anchor) {
        self.file.anchor = Some(a);
        self.probe = None;
        self.touch();
    }

    /// The tiles whose imagery was made for another placement (not OMSI's photos of a tile,
    /// nor the user's own pictures, which hold wherever the map lies).
    fn stale(&self, keys: &[TileKey]) -> Vec<TileKey> {
        let Some(geo) = self.georef() else { return Vec::new() };
        keys.iter().copied().filter(|k| {
            let t = self.file.tile(*k);
            t.own.is_none() && t.imagery.as_ref().map(|m| m.source != g::aerial::SOURCE && m.stamp != geo.stamp()).unwrap_or(false)
        }).collect()
    }

    pub(super) fn precise_ui(&mut self, ui: &mut egui::Ui, ed: &mut Editor, prefs: &Prefs) {
        let Some(anchor) = self.file.anchor else { return };
        egui::CollapsingHeader::new(icons::labelled(Icon::Tune, tr("Precise placement", "Точное размещение"))).id_salt("geo precise").show(ui, |ui| {
            let p = &mut self.precise;
            // a point of the map and where it lies on the Earth
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Map point", "Точка карты"));
                ui.add(egui::DragValue::new(&mut p.point[0]).speed(0.5).prefix("X ").suffix(" m").max_decimals(2));
                ui.add(egui::DragValue::new(&mut p.point[1]).speed(0.5).prefix("Y ").suffix(" m").max_decimals(2));
                let sel = ed.doc.as_ref().and_then(|d| crate::selection::centre(d, &ed.selection()));
                if ui.add_enabled(sel.is_some(), egui::Button::new(icons::labelled(Icon::Focus, tr("The selection", "Выделение")))).on_hover_text(tr("The middle of what is selected in the view", "Середина выделенного в окне вида")).clicked() {
                    if let Some(s) = sel {
                        p.point = [s.x, s.y];
                    }
                }
            });
            let parsed = parse_lat_lon(&p.coords);
            ui.horizontal(|ui| {
                ui.label(tr("lies at", "лежит в"));
                let bad = !p.coords.trim().is_empty() && parsed.is_none();
                let mut edit = egui::TextEdit::singleline(&mut p.coords).hint_text(tr("latitude, longitude (paste from a web map)", "широта, долгота (вставьте с веб-карты)")).desired_width(ui.available_width() - 8.0);
                if bad {
                    edit = edit.text_color(pal().error);
                }
                ui.add(edit);
            });
            let point = DVec2::new(p.point[0], p.point[1]);
            let mut put = None;
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(parsed.is_some(), egui::Button::new(icons::labelled(Icon::Flag, tr("Put it there", "Поставить туда")))).on_hover_text(tr("The map moves so that this point lies at these coordinates; its turn and scale stay", "Карта сдвигается так, чтобы эта точка легла в эти координаты; поворот и масштаб не меняются")).clicked() {
                    if let Some((la, lo)) = parsed {
                        put = Some(anchor.pinned(ts(), point, la, lo));
                        p.note = None;
                    }
                }
                for (i, label) in [(0, tr("Keep as point 1", "Запомнить как точку 1")), (1, tr("Keep as point 2", "Запомнить как точку 2"))] {
                    if ui.add_enabled(parsed.is_some(), egui::Button::new(label)).clicked() {
                        p.pins[i] = parsed.map(|(la, lo)| (point, la, lo));
                    }
                }
            });
            // two points: the turn and the scale from them
            let mut clear = None;
            for (i, pin) in p.pins.iter().enumerate() {
                if let Some((q, la, lo)) = pin {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} {}: {:.1}, {:.1} m → {la:.6}°, {lo:.6}°", tr("Point", "Точка"), i + 1, q.x, q.y)).color(pal().text_dim));
                        if ui.small_button(Icon::Close.text(12.0)).on_hover_text(tr("Forget it", "Забыть")).clicked() {
                            clear = Some(i);
                        }
                    });
                }
            }
            if let Some(i) = clear {
                p.pins[i] = None;
            }
            if let [Some(a), Some(b)] = p.pins {
                if ui.button(icons::labelled(Icon::Build, tr("Fit turn and scale to the two points", "Подогнать поворот и масштаб по двум точкам"))).clicked() {
                    match anchor.fitted(ts(), a, b) {
                        Some(f) => {
                            p.note = Some(format!("{} {:.3}°, {} {:.5}", tr("North turned", "Поворот севера"), f.rotation, tr("scale", "масштаб"), f.scale));
                            put = Some(f);
                        }
                        None => p.note = Some(tr("The two points lie on one another", "Две точки совпадают").to_string()),
                    }
                }
            }
            if let Some(n) = &p.note {
                ui.label(RichText::new(n).color(pal().text_dim));
            }
            ui.separator();
            // moved by metres, and the scale
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Move the map by", "Сдвинуть карту на"));
                ui.add(egui::DragValue::new(&mut p.step).speed(0.1).range(0.01..=1000.0).suffix(" m"));
                for (label, n, e) in [(tr("North", "Север"), 1.0, 0.0), (tr("South", "Юг"), -1.0, 0.0), (tr("West", "Запад"), 0.0, -1.0), (tr("East", "Восток"), 0.0, 1.0)] {
                    if ui.small_button(label).clicked() {
                        put = Some(anchor.nudged(n * p.step, e * p.step));
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(tr("Scale", "Масштаб"));
                let mut s = anchor.scale;
                let r = ui.add(egui::DragValue::new(&mut s).speed(0.0001).range(0.5..=2.0).fixed_decimals(5));
                let r = r.on_hover_text(tr("Metres on the ground to a metre of the map (1: true size)", "Метров на земле в метре карты (1: истинный размер)"));
                if r.changed() {
                    put = Some(Anchor { scale: s, ..anchor });
                }
                if anchor.scale != 1.0 && ui.small_button(tr("True size", "Истинный размер")).clicked() {
                    put = Some(Anchor { scale: 1.0, ..anchor });
                }
            });
            if let Some(a) = put {
                self.place(a);
            }
        });
        // the imagery follows the placement
        let keys: Vec<TileKey> = ed.doc.as_ref().map(|d| d.tiles.keys().copied().collect()).unwrap_or_default();
        let stale = self.stale(&keys);
        if !stale.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(pal().warn, format!("{} {}", stale.len(), tr("tiles show imagery made for an earlier placement.", "тайлов показывают снимки для прежнего размещения.")));
                if ui.add_enabled(self.job.is_none(), egui::Button::new(icons::labelled(Icon::Refresh, tr("Make it again", "Сделать заново")))).clicked() {
                    self.load(ed, &prefs.geo, stale, true, false);
                }
            });
        }
    }
}
