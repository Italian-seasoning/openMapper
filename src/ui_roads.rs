//! The Road types window: every spline of the content with a picture of it, the one picked
//! shown large (in 3D with its textures, across, its width, lanes and textures), opened in
//! the spline editor to be changed or a new one started there, and how its junctions are
//! made (per road type: the piece offered first, corners, lights, zebra crossings; kept in
//! `openMapper\road_styles.json` of the content folder), and the traffic rules and rows of
//! objects its roads are built with.
//!
//! Road types made with the road maker of earlier versions are ordinary `.sli` files in
//! `Splines\openMapper`: they are listed, built with and edited as any other spline.

use egui::{RichText, Vec2};

use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::theme::pal;
use crate::ui::Action;
use crate::ui_spline::look::Look;
use crate::ui_spline::pick::{self, Event, Picker, Shelf};

#[derive(Default)]
pub struct RoadTypes {
    pub open: bool,
    pub picker: Picker,
    error: Option<String>,
}

/// The buttons that open a road type in the spline editor or start a new one there.
fn editor_buttons(ui: &mut egui::Ui, rel: Option<&str>, actions: &mut Vec<Action>) {
    let r = ui.button(icons::labelled(Icon::NewFile, tr("New spline", "Новый сплайн")));
    if r.on_hover_text(tr("Open the spline editor on a new spline: draw its cross-section, give it textures and lanes, save it, and build with it", "Открыть редактор сплайнов на новом сплайне: нарисовать сечение, дать текстуры и полосы, сохранить и строить им")).clicked() {
        actions.push(Action::SplineNew);
    }
    let r = ui.add_enabled(rel.is_some(), egui::Button::new(icons::labelled(Icon::Edit, tr("Edit…", "Править…"))));
    if r.on_hover_text(tr("Open this road type in the spline editor: its faces, textures, lanes and heights (a spline of the OMSI 2 installation is saved into the content folder)", "Открыть этот тип дороги в редакторе сплайнов: грани, текстуры, полосы и высоты (сплайн из установки OMSI 2 сохраняется в папку контента)")).clicked() {
        if let Some(rel) = rel {
            actions.push(Action::SplineEditor(Some(rel.to_string())));
            actions.push(Action::UsedAsset(rel.to_string()));
        }
    }
}

impl RoadTypes {
    /// The window open with `rel` picked (a check hook, and the panel's way in).
    pub fn show_type(&mut self, rel: &str) {
        self.open = true;
        self.picker.pick(rel);
    }

    pub fn window(&mut self, ctx: &egui::Context, ed: &mut Editor, shelf: &mut Shelf, actions: &mut Vec<Action>) {
        if !self.open {
            return;
        }
        let Some(roots) = shelf.roots else { return };
        if self.picker.picked.is_none() {
            if let Some(r) = ed.road_type.clone() {
                self.picker.pick(&r);
            }
        }
        let mut open = self.open;
        egui::Window::new(icons::labelled(Icon::Road, tr("Road types", "Типы дорог"))).open(&mut open).default_size(Vec2::new(920.0, 680.0)).show(ctx, |ui| {
            let picked = self.picker.picked.clone();
            ui.horizontal(|ui| {
                editor_buttons(ui, picked.as_deref(), actions);
                let r = ui.add_enabled(picked.is_some(), egui::Button::new(icons::labelled(Icon::Road, tr("Build with it", "Строить им"))));
                if r.on_hover_text(tr("Draw roads of this type with the Roads tool", "Рисовать дороги этого типа инструментом «Дороги»")).clicked() {
                    if let Some(rel) = &picked {
                        ed.road_type = Some(rel.clone());
                        ed.set_tool(crate::editor::Tool::Roads);
                        actions.push(Action::UsedAsset(rel.clone()));
                    }
                }
            });
            ui.separator();
            let h = ui.available_height().max(300.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(340.0);
                    match self.picker.list(ui, shelf, actions, h - 100.0) {
                        Some(Event::Picked(rel)) => self.picker.picked = Some(rel),
                        Some(Event::Chosen(rel)) => {
                            self.picker.picked = Some(rel.clone());
                            actions.push(Action::SplineEditor(Some(rel.clone())));
                            actions.push(Action::UsedAsset(rel));
                        }
                        None => {}
                    }
                });
                ui.separator();
                // (top to bottom: a scroll area takes the layout of the row it is in)
                ui.vertical(|ui| egui::ScrollArea::vertical().id_salt("road type facts").max_height(h - 10.0).auto_shrink([false, false]).show(ui, |ui| {
                    let Some(rel) = picked else {
                        ui.label(RichText::new(tr("Pick a road type on the left, or start a new spline.", "Выберите тип дороги слева или начните новый сплайн.")).color(pal().text_dim));
                        return;
                    };
                    pick::heading(ui, shelf.lib, &rel);
                    self.picker.look.show(ui, &rel, 320.0);
                    ui.add_space(8.0);
                    self.junctions(ui, ed, shelf.lib, roots, &rel, actions);
                    if let Some(e) = crate::ui_road_rules::section(ui, ed, shelf.lib, &roots.content, &rel) {
                        self.error = Some(e);
                    }
                    if let Some(e) = crate::ui_road_type_rows::section(ui, ed, shelf.lib, roots, &rel) {
                        self.error = Some(e);
                    }
                    if let Some(e) = &self.error {
                        ui.colored_label(pal().error, e);
                    }
                }));
            });
        });
        self.open = open;
    }

    /// How junctions are made where this road type meets others.
    fn junctions(&mut self, ui: &mut egui::Ui, ed: &mut Editor, lib: &crate::library::Library, roots: &crate::install::Roots, rel: &str, actions: &mut Vec<Action>) {
        ui.label(RichText::new(tr("Junction pieces for it", "Перекрёстки для неё")).strong());
        let (pieces, fits) = lib.junction_pieces(rel);
        let preferred = ed.road_styles.piece(rel).map(str::to_string);
        let mut pick = preferred.clone();
        ui.horizontal(|ui| {
            let shown = preferred.as_deref().and_then(|p| lib.find(p)).map(|a| a.name.clone()).unwrap_or_else(|| tr("made by openMapper", "делает openMapper").to_string());
            egui::ComboBox::from_id_salt("preferred piece").width(260.0).height(300.0).selected_text(shown).show_ui(ui, |ui| {
                if ui.selectable_label(preferred.is_none(), tr("made by openMapper", "делает openMapper")).clicked() {
                    pick = None;
                }
                for a in pieces.iter().take(300) {
                    if ui.selectable_label(preferred.as_deref().map(|p| p.eq_ignore_ascii_case(&a.rel)).unwrap_or(false), format!("{}  ·  {}", a.name, a.dir)).clicked() {
                        pick = Some(a.rel.clone());
                    }
                }
            })
            .response
            .on_hover_text(tr("The junction piece offered first for this road type: one of the installation's, or one openMapper makes to measure", "Перекрёсток, предлагаемый первым для этого типа дороги: из установки или сделанный openMapper по мерке"));
            if let Some(p) = preferred.as_deref() {
                if ui.button(icons::labelled(Icon::Junction, tr("Place it", "Поставить"))).on_hover_text(tr("Choose it in the catalogue to place on the map", "Выбрать в каталоге для установки на карту")).clicked() {
                    actions.push(Action::PlaceAsset(p.to_string()));
                }
            }
        });
        ui.label(RichText::new(if pieces.is_empty() {
            tr("The installation has no junction pieces with places for roads.", "В установке нет перекрёстков с местами для дорог.")
        } else if fits {
            tr("Pieces with a place made for this road type. The one picked is offered first when a junction is put on this road's end (select the road: Junction on an end).", "Перекрёстки с местом под этот тип дороги. Выбранный предлагается первым, когда перекрёсток ставят на конец такой дороги (выделите дорогу: «Перекрёсток на конце дороги»).")
        } else {
            tr("No piece is made for this road type; the list holds every piece with places for roads.", "Под этот тип дороги перекрёстков нет; в списке все перекрёстки с местами для дорог.")
        }).small().color(pal().text_dim));
        if pick != preferred {
            ed.road_styles.set_piece(rel, pick);
            if let Err(e) = ed.road_styles.save(&roots.content) {
                self.error = Some(e.to_string());
            }
        }
        ui.add_space(8.0);
        ui.label(RichText::new(tr("Its junctions", "Его перекрёстки")).strong());
        let mut st = ed.road_styles.get(rel);
        let before = st;
        crate::ui::check(ui, &mut st.junctions, tr("Make a junction where it meets another road (else they only cross)", "Делать перекрёсток, где она встречает другую дорогу (иначе просто пересекаются)")).on_hover_text(tr("Off: roads of this type pass over others with no junction (a bridge, a motorway)", "Выкл.: дороги этого типа проходят над другими без перекрёстка (мост, автомагистраль)"));
        ui.horizontal(|ui| {
            ui.label(Icon::Arc.text(15.0));
            ui.label(tr("Corners", "Углы"));
            ui.add(egui::Slider::new(&mut st.corner, 0.5..=3.0).text(tr("× rounder", "× круглее"))).on_hover_text(tr("How large the kerb's curve is at this road type's junction corners", "Насколько велик изгиб бордюра на углах перекрёстков этого типа дороги"));
        });
        crate::ui::check(ui, &mut st.lights, tr("Traffic lights by themselves", "Светофоры сами")).on_hover_text(tr("Its junctions get traffic lights and their program when they are made", "Его перекрёстки получают светофоры с программой, когда их делают"));
        crate::ui::check(ui, &mut st.crossings, tr("Zebra crossings on every arm", "Пешеходные переходы на всех въездах")).on_hover_text(tr("Its junctions get a zebra crossing with its paths on each road coming in", "Его перекрёстки получают зебру с путями на каждой входящей дороге"));
        ui.label(RichText::new(tr("Used for the junctions made from now on (where several road types meet, the one asking more wins). A junction already made keeps its own settings: select it to change them.", "Применяется к новым перекрёсткам (где встречаются разные дороги, берётся большее). Готовый перекрёсток хранит свои настройки: выделите его, чтобы изменить.")).small().color(pal().text_dim));
        if st != before {
            ed.road_styles.set(rel, st);
            if let Err(e) = ed.road_styles.save(&roots.content) {
                self.error = Some(e.to_string());
            }
        }
    }
}

/// The Roads tool's panel under "Building with": the road type seen in 3D, its width and
/// lanes, and the buttons to change it in the spline editor (small: the catalogue's list
/// below needs the room; the Road types window shows it large).
pub fn panel_card(ui: &mut egui::Ui, look: &mut Look, rel: Option<&str>, actions: &mut Vec<Action>) {
    let head = icons::heading(Icon::Visible, tr("Preview of the road type", "Просмотр типа дороги"));
    egui::CollapsingHeader::new(head).id_salt("road type card").default_open(true).show(ui, |ui| {
        if let Some(rel) = rel {
            look.show_small(ui, rel, 96.0);
        } else {
            ui.label(RichText::new(tr("Pick a road type in the list below to see it here.", "Выберите тип дороги в списке ниже, чтобы увидеть его здесь.")).small().color(pal().text_dim));
        }
        ui.horizontal_wrapped(|ui| editor_buttons(ui, rel, actions));
    });
}
