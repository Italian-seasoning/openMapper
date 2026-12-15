//! The spline editor's lanes of a kind (see [`crate::road_kinds`]): a bike lane, a parking lane
//! or a tram track put into the cross-section, where it goes and how it looks, in one step of
//! the editor's history.

use egui::RichText;

use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::install::Roots;
use crate::road_kinds::{self, Colour, Kind, Line, Spec};
use crate::sli::edit::Item;
use crate::theme::pal;
use crate::ui::{check, section as heading};
use crate::ui_spline::{Mode, SplineEditor};

/// What the section is set to, between frames.
#[derive(Clone)]
struct Form {
    spec: Spec,
    error: Option<String>,
}

impl Default for Form {
    fn default() -> Self {
        Form { spec: Spec { at: 3.5, ..Spec::new(Kind::Bike) }, error: None }
    }
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Bike => tr("Bike lane", "Велополоса"),
        Kind::Parking => tr("Parking lane", "Парковочная полоса"),
        Kind::Tram => tr("Tram track", "Трамвайный путь"),
    }
}

fn colour_name(c: Colour) -> &'static str {
    match c {
        Colour::Red => tr("Red", "Красная"),
        Colour::Green => tr("Green", "Зелёная"),
        Colour::Grey => tr("Asphalt grey", "Серый асфальт"),
    }
}

fn line_name(l: Line) -> &'static str {
    match l {
        Line::None => tr("No line", "Без линии"),
        Line::Solid => tr("Solid line", "Сплошная линия"),
        Line::Dashed => tr("Dashed line", "Прерывистая линия"),
    }
}

/// The section, under the lanes of the spline editor's panel.
pub(crate) fn section(ed: &mut SplineEditor, ui: &mut egui::Ui, roots: Option<&Roots>) {
    let id = egui::Id::new("spline lanes of a kind");
    let mut f: Form = ui.data_mut(|d| d.get_temp(id)).unwrap_or_default();
    heading(ui, Icon::Road, tr("Lanes of a kind", "Полосы особого вида"));
    ui.horizontal_wrapped(|ui| {
        for k in [Kind::Bike, Kind::Parking, Kind::Tram] {
            if ui.selectable_label(f.spec.kind == k, kind_name(k)).clicked() && f.spec.kind != k {
                f.spec = Spec { at: f.spec.at, right: f.spec.right, dir: f.spec.dir, ..Spec::new(k) };
            }
        }
    });
    let s = &mut f.spec;
    ui.label(
        RichText::new(match s.kind {
            Kind::Bike => tr("Its own colour, a bike painted on it every 25 m and a broad line on its side towards the roadway. No path: cars keep off it (OMSI has no bikes).", "Свой цвет, нарисованный велосипед каждые 25 м и широкая линия со стороны проезжей части. Без пути: машины на неё не заезжают (велосипедов в OMSI нет)."),
            Kind::Parking => tr("The roadway's asphalt and a thin line, no path. Its parked cars are a row of car parks the road type lays along it when its roads are built: save the spline into the content folder, the Road types window keeps the row.", "Асфальт проезжей части и тонкая линия, без пути. Припаркованные машины - ряд парковок, который тип дороги кладёт вдоль неё, когда строятся его дороги: сохраните сплайн в папку контента, окно «Типы дорог» хранит этот ряд."),
            Kind::Tram => tr("Grooved rails set into the asphalt and a rail path. On a car lane the two share it, each with a path of its own; on a lane of its own, cars may drive on it too.", "Желобчатые рельсы в асфальте и рельсовый путь. На полосе для машин они делят её, у каждого свой путь; на своей полосе по ней могут ездить и машины."),
        })
        .small()
        .color(pal().text_dim),
    );
    let (lo, hi) = s.widths();
    let car_lanes: Vec<(usize, f64, i32)> = ed.doc.paths.iter().enumerate().filter(|(_, p)| p.kind == 0).map(|(i, p)| (i, p.x, p.dir)).collect();
    if s.over.is_some_and(|k| !car_lanes.iter().any(|c| c.0 == k)) {
        s.over = None;
    }
    egui::Grid::new("lane of a kind").num_columns(2).spacing([6.0, 4.0]).show(ui, |ui| {
        if s.kind == Kind::Tram {
            ui.label(tr("On", "Где"));
            let shown = match s.over {
                Some(k) => format!("{} #{k}", tr("Car lane", "Полоса для машин")),
                None => tr("A lane of its own", "Своя полоса").to_string(),
            };
            egui::ComboBox::from_id_salt("tram over").width(170.0).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.over, None, tr("A lane of its own", "Своя полоса"));
                for (k, x, dir) in &car_lanes {
                    ui.selectable_value(&mut s.over, Some(*k), format!("{} #{k} · x {x:.2} {}", tr("Car lane", "Полоса для машин"), if *dir == 1 { "↓" } else { "↑" }));
                }
            })
            .response
            .on_hover_text(tr("Lay the track on a car lane (cars and trams share it) or put in a lane of its own", "Положить путь на полосу для машин (машины и трамваи делят её) или вставить отдельную полосу"));
            ui.end_row();
        }
        if s.over.is_none() || s.kind != Kind::Tram {
            ui.label(tr("Width", "Ширина"));
            ui.add(egui::DragValue::new(&mut s.width).range(lo..=hi).speed(0.01).max_decimals(2).suffix(" m"));
            ui.end_row();
            ui.label(tr("Goes in at", "Вставить у"));
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut s.at).speed(0.01).max_decimals(3).prefix("x ").suffix(" m")).on_hover_text(tr("Where across it goes in, metres right of the spline's line: what lies beyond moves out by its width", "Где поперёк она вставляется, метров вправо от линии сплайна: всё, что дальше, отодвигается на её ширину"));
                for (right, text) in [(false, "◀"), (true, "▶")] {
                    if ui.selectable_label(s.right == right, text).on_hover_text(if right { tr("The lane lies right of that place", "Полоса ложится правее этого места") } else { tr("The lane lies left of that place", "Полоса ложится левее этого места") }).clicked() {
                        s.right = right;
                    }
                }
            });
            ui.end_row();
            ui.label("");
            ui.horizontal(|ui| {
                if ui.small_button(tr("Roadway's edge", "Край проезжей части")).on_hover_text(tr("The edge of the roadway on that side, where its kerb starts", "Край проезжей части с этой стороны, где начинается бордюр")).clicked() {
                    s.at = road_kinds::roadway_edge(&ed.doc, s.right);
                    s.dir = if s.right { 0 } else { 1 };
                }
                let corner = ed.sel.iter().find_map(|i| if let Item::Vert(p, k) = *i { ed.doc.profiles.get(p).and_then(|p| p.pts.get(k)).map(|q| q.x) } else { None });
                if ui.add_enabled(corner.is_some(), egui::Button::new(tr("Selected corner", "Выбранная вершина")).small()).on_hover_text(tr("Where the selected corner stands across", "Там, где поперёк стоит выбранная вершина")).clicked() {
                    s.at = corner.unwrap_or(s.at);
                }
            });
            ui.end_row();
        }
        if s.kind != Kind::Parking && (s.kind == Kind::Bike || s.over.is_none()) {
            ui.label(tr("Way", "Направление"));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut s.dir, 0, tr("↑ along the spline", "↑ по сплайну"));
                ui.selectable_value(&mut s.dir, 1, tr("↓ against it", "↓ против"));
            });
            ui.end_row();
        }
        if s.kind == Kind::Bike {
            ui.label(tr("Colour", "Цвет"));
            egui::ComboBox::from_id_salt("bike colour").selected_text(colour_name(s.colour)).show_ui(ui, |ui| {
                for c in Colour::EVERY {
                    ui.selectable_value(&mut s.colour, c, colour_name(c));
                }
            });
            ui.end_row();
        }
        if s.kind != Kind::Tram {
            ui.label(tr("Line", "Линия"));
            egui::ComboBox::from_id_salt("lane line").selected_text(line_name(s.line)).show_ui(ui, |ui| {
                for l in [Line::Solid, Line::Dashed, Line::None] {
                    ui.selectable_value(&mut s.line, l, line_name(l));
                }
            });
            ui.end_row();
        }
    });
    if s.kind == Kind::Bike {
        check(ui, &mut s.symbol, tr("A bike painted on it", "Нарисованный велосипед"));
    }
    if s.kind == Kind::Tram && s.over.is_none() {
        check(ui, &mut s.cars, tr("Cars drive on it too", "По нему ездят и машины")).on_hover_text(tr("A car path along the track as well, the way the trams run", "Ещё и путь для машин вдоль пути, в ту же сторону, что и трамваи"));
    }
    if ui.button(icons::labelled(Icon::Add, tr("Put it in", "Вставить"))).on_hover_text(tr("Put the lane into the cross-section (Ctrl+Z takes it back)", "Вставить полосу в сечение (Ctrl+Z отменяет)")).clicked() {
        let spec = s.clone();
        let dir = std::env::temp_dir().join("openmapper-lane-pictures");
        let sli = ed.path.clone();
        let mut error = None;
        let files = &mut ed.files;
        let mut adopt = |p: &road_kinds::Picture| match p.save(&dir).and_then(|file| files.adopt(&file, sli.as_deref(), roots)) {
            Ok(name) => name,
            Err(e) => {
                error = Some(format!("{}: {e}", p.name));
                p.name.clone()
            }
        };
        let sel = road_kinds::add(&mut ed.doc, &spec, &mut adopt);
        f.error = error;
        ed.sel = sel;
        ed.mode = Mode::Faces;
    }
    if let Some(e) = &f.error {
        ui.colored_label(pal().error, e);
    }
    ui.data_mut(|d| d.insert_temp(id, f));
}
