//! The Hammer tools as the interface shows them: the Paste special and Randomize windows, the
//! hiding and cordon entries of the Edit and View menus, and the status bar's "hidden" and
//! "cordon" switches. What they do is the editor's (`editor::hammer`).

use egui::{RichText, Vec2};

use crate::controls::{key_text, Cmd};
use crate::editor::hammer::{ArraySpec, RandomSpec, ARRAY_MAX};
use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::library::Library;
use crate::theme::pal;
use crate::ui::Action;

/// A window of the Hammer tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// Paste special: copies with an offset.
    Array,
    Randomize,
}

pub struct HammerUi {
    pub array_open: bool,
    pub array: ArraySpec,
    /// The copies go along a road, this far apart (kept while the switch is off).
    along: bool,
    spacing: f64,
    pub random_open: bool,
    pub random: RandomSpec,
}

impl Default for HammerUi {
    fn default() -> Self {
        HammerUi { array_open: false, array: ArraySpec::default(), along: false, spacing: 10.0, random_open: false, random: RandomSpec::default() }
    }
}

impl HammerUi {
    pub fn open(&mut self, w: Window) {
        match w {
            Window::Array => self.array_open = true,
            Window::Randomize => self.random_open = true,
        }
    }

    /// The windows, while open. Paste special's copies are drawn as ghosts meanwhile.
    pub fn windows(&mut self, ctx: &egui::Context, ed: &mut Editor, lib: &Library, actions: &mut Vec<Action>) {
        let _ = actions;
        self.array_window(ctx, ed, lib);
        self.random_window(ctx, ed);
    }

    fn spec(&self) -> ArraySpec {
        ArraySpec { along_road: self.along.then_some(self.spacing), ..self.array }
    }

    fn array_window(&mut self, ctx: &egui::Context, ed: &mut Editor, lib: &Library) {
        if !self.array_open {
            ed.hammer.array_preview = None;
            return;
        }
        let mut open = true;
        let mut go = false;
        let n_sel = ed.selection().len();
        egui::Window::new(icons::heading(Icon::Duplicate, tr("Paste special", "Особая вставка"))).id(egui::Id::new("hammer paste special")).open(&mut open).resizable(false).collapsible(false).default_width(300.0).show(ctx, |ui| {
            ui.label(RichText::new(tr("The selection copied again and again, each copy a step on from the one before: the green ghosts show where they go", "Выделенное копируется снова и снова, каждая копия на шаг дальше предыдущей: зелёные призраки показывают, куда они встанут")).small().color(pal().text_dim));
            ui.add_space(4.0);
            egui::Grid::new("hammer array").num_columns(2).spacing(Vec2::new(8.0, 5.0)).show(ui, |ui| {
                ui.label(tr("Copies", "Копий"));
                let mut c = self.array.copies as f64;
                ui.add(egui::DragValue::new(&mut c).speed(0.2).range(1.0..=ARRAY_MAX as f64).max_decimals(0));
                self.array.copies = c as usize;
                ui.end_row();
                ui.label(tr("Offset", "Сдвиг")).on_hover_text(tr("From one copy to the next: east, north and up", "От одной копии до следующей: восток, север и вверх"));
                ui.horizontal(|ui| {
                    ui.add_enabled(!self.along, egui::DragValue::new(&mut self.array.offset.x).speed(0.1).prefix("X ").suffix(" m"));
                    ui.add_enabled(!self.along, egui::DragValue::new(&mut self.array.offset.y).speed(0.1).prefix("Y ").suffix(" m"));
                    ui.add(egui::DragValue::new(&mut self.array.offset.z).speed(0.05).prefix("Z ").suffix(" m"));
                });
                ui.end_row();
                ui.label(tr("Turn each", "Поворот каждой"));
                ui.add(egui::DragValue::new(&mut self.array.turn).speed(0.5).range(-360.0..=360.0).suffix("°")).on_hover_text(tr("Each copy turned this much more than the one before, round its own middle", "Каждая копия повёрнута на столько больше предыдущей, вокруг своей середины"));
                ui.end_row();
                ui.label(tr("Grow each", "Рост каждой"));
                let mut pc = self.array.scale_step * 100.0;
                ui.add(egui::DragValue::new(&mut pc).speed(0.5).range(-90.0..=200.0).suffix(" %")).on_hover_text(tr("Each object copy this much bigger than the one before (scaled copies of its type are made, as the scale handles make them)", "Каждая копия объекта на столько больше предыдущей (делаются масштабированные копии его типа, как ручками масштаба)"));
                self.array.scale_step = pc / 100.0;
                ui.end_row();
                ui.label(tr("Along the road", "Вдоль дороги"));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.along, "").on_hover_text(tr("The copies follow a road and turn as it does: the selected road (it is not copied), else the nearest one", "Копии идут вдоль дороги и поворачивают вместе с ней: выделенная дорога (она не копируется), иначе ближайшая"));
                    ui.add_enabled(self.along, egui::DragValue::new(&mut self.spacing).speed(0.1).range(0.5..=1000.0).prefix(tr("every ", "каждые ")).suffix(" m"));
                });
                ui.end_row();
            });
            ui.add_space(4.0);
            let total = self.array.copies.min(ARRAY_MAX);
            ui.label(RichText::new(format!("{n_sel} {} × {total} {}", tr("selected", "выделено"), tr("copies, one undo step", "копий, одним шагом отмены"))).small().color(pal().text_dim));
            ui.horizontal(|ui| {
                go = ui.add_enabled(n_sel > 0, egui::Button::new(icons::labelled(Icon::Duplicate, tr("Make the copies", "Сделать копии")))).on_disabled_hover_text(tr("Select what is to be copied", "Выделите то, что копировать")).clicked();
            });
        });
        let spec = self.spec();
        ed.hammer.array_preview = (open && n_sel > 0).then_some(spec);
        if go {
            let n = ed.array_copies(lib, &spec);
            if n > 0 {
                ed.toast(format!("{} {n}", tr("Made:", "Сделано:")));
            }
            open = false;
        }
        self.array_open = open;
        if !open {
            ed.hammer.array_preview = None;
        }
    }

    fn random_window(&mut self, ctx: &egui::Context, ed: &mut Editor) {
        if !self.random_open {
            return;
        }
        let mut open = true;
        let mut go = false;
        let objects = ed.selection().iter().filter(|s| matches!(s, crate::doc::Sel::Object(..))).count();
        egui::Window::new(icons::heading(Icon::Shuffle, tr("Randomize", "Случайный разброс"))).id(egui::Id::new("hammer randomize")).open(&mut open).resizable(false).collapsible(false).default_width(280.0).show(ctx, |ui| {
            ui.label(RichText::new(tr("Each selected object turned, tilted, grown and moved by its own random amount, up to these (a wood, rocks, a car park that looks lived in)", "Каждый выбранный объект поворачивается, наклоняется, растёт и сдвигается на своё случайное значение, до этих пределов (лес, камни, обжитая стоянка)")).small().color(pal().text_dim));
            ui.add_space(4.0);
            let r = &mut self.random;
            egui::Grid::new("hammer random").num_columns(2).spacing(Vec2::new(8.0, 5.0)).show(ui, |ui| {
                ui.label(tr("Turn", "Поворот"));
                ui.add(egui::DragValue::new(&mut r.yaw).speed(1.0).range(0.0..=180.0).prefix("± ").suffix("°"));
                ui.end_row();
                ui.label(tr("Tilt", "Наклон"));
                ui.add(egui::DragValue::new(&mut r.tilt).speed(0.1).range(0.0..=45.0).prefix("± ").suffix("°"));
                ui.end_row();
                ui.label(tr("Move", "Сдвиг"));
                ui.add(egui::DragValue::new(&mut r.jitter).speed(0.05).range(0.0..=100.0).prefix("± ").suffix(" m"));
                ui.end_row();
                ui.label(tr("Size", "Размер")).on_hover_text(tr("From the smaller to the larger, 1 being as it is (scaled copies of its type are made)", "От меньшего к большему, 1 - как есть (делаются масштабированные копии его типа)"));
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut r.scale.0).speed(0.01).range(0.1..=5.0).prefix("× "));
                    ui.label("…");
                    ui.add(egui::DragValue::new(&mut r.scale.1).speed(0.01).range(0.1..=5.0).prefix("× "));
                });
                ui.end_row();
            });
            ui.add_space(4.0);
            go = ui.add_enabled(objects > 0, egui::Button::new(icons::labelled(Icon::Shuffle, &format!("{} {objects}", tr("Randomize", "Разбросать"))))).on_hover_text(tr("One undo step; again for another throw", "Один шаг отмены; ещё раз - другой бросок")).on_disabled_hover_text(tr("Select some objects", "Выделите объекты")).clicked();
        });
        if go {
            let n = ed.randomize(&self.random);
            ed.toast(format!("{} {n}", tr("Randomized:", "Разбросано:")));
            // (the next press is another throw)
            self.random.seed = self.random.seed.wrapping_add(1);
        }
        self.random_open = open;
    }
}

/// H: the selection hidden.
pub fn hide_selected(ed: &mut Editor) {
    let n = ed.hide_selected();
    ed.toast(format!("{} {n}  ·  {}", tr("Hidden:", "Скрыто:"), unhide_hint()));
}

/// Shift+H: everything but the selection hidden.
pub fn isolate(ed: &mut Editor) {
    if ed.selection().is_empty() {
        ed.toast(tr("Select what is to stay in sight first", "Сначала выделите то, что должно остаться видно"));
        return;
    }
    let n = ed.hide_unselected();
    ed.toast(format!("{} {n}  ·  {}", tr("Hidden:", "Скрыто:"), unhide_hint()));
}

/// Ctrl+H: everything hidden shown again.
pub fn unhide_all(ed: &mut Editor) {
    let n = ed.show_hidden();
    ed.toast(format!("{} {n}", tr("Shown again:", "Снова видно:")));
}

fn unhide_hint() -> String {
    format!("{} {}", key_text(Cmd::UnhideAll), tr("shows it all again", "показывает всё снова"))
}

/// The selected objects made the object chosen in the catalogue, where they stand.
pub fn replace_with_chosen(ed: &mut Editor) {
    let Some(rel) = ed.object_type.clone() else {
        ed.toast(tr("Choose an object in the catalogue first", "Сначала выберите объект в каталоге"));
        return;
    };
    let n = ed.replace_with_asset(&rel);
    ed.toast(format!("{} {n}", tr("Replaced:", "Заменено:")));
}

fn item(ui: &mut egui::Ui, icon: Icon, text: &str, key: &str, enabled: bool, hint: &str) -> bool {
    ui.add_enabled(enabled, egui::Button::new(icons::labelled(icon, text)).shortcut_text(key)).on_hover_text(hint).clicked()
}

/// The Edit menu's Hammer entries: Paste special, Randomize, Replace, hiding, selection sets.
pub fn edit_menu(ui: &mut egui::Ui, h: &mut HammerUi, ed: &mut Editor) {
    let any = ed.selected.is_some();
    if item(ui, Icon::Duplicate, tr("Paste special…", "Особая вставка…"), &key_text(Cmd::PasteSpecial), any, tr("Copies of the selection with an offset, a turn and a size step, or along a road", "Копии выделенного со сдвигом, поворотом и шагом размера или вдоль дороги")) {
        h.open(Window::Array);
        ui.close();
    }
    if item(ui, Icon::Shuffle, tr("Randomize…", "Случайный разброс…"), "", any, tr("Random turns, tilts, sizes and places for the selected objects", "Случайные повороты, наклоны, размеры и места выделенных объектов")) {
        h.open(Window::Randomize);
        ui.close();
    }
    let chosen = ed.object_type.clone();
    let label = match &chosen {
        Some(rel) => format!("{} «{}»", tr("Replace with", "Заменить на"), crate::ui::short(rel.rsplit(['\\', '/']).next().unwrap_or(rel), 32)),
        None => tr("Replace with the chosen asset", "Заменить выбранным ассетом").to_string(),
    };
    if item(ui, Icon::Swap, &label, "", any && chosen.is_some(), tr("The selected objects become the object chosen in the catalogue, where they stand and turned as they were", "Выделенные объекты становятся объектом, выбранным в каталоге, там же и так же повёрнутые")) {
        replace_with_chosen(ed);
        ui.close();
    }
    ui.menu_button(icons::labelled(Icon::Visible, tr("Visibility", "Видимость")), |ui| visibility_entries(ui, ed));
}

/// Hide, hide the rest, show all, cordon: the Edit menu's Visibility and the View menu's.
fn visibility_entries(ui: &mut egui::Ui, ed: &mut Editor) {
    let any = ed.selected.is_some();
    let hidden = ed.view_marks.hidden.len();
    if item(ui, Icon::Hidden, tr("Hide the selection", "Скрыть выделенное"), &key_text(Cmd::HideSelected), any, tr("Not drawn and not picked until shown again; the map files are not changed", "Не рисуется и не выбирается, пока не показано снова; файлы карты не меняются")) {
        hide_selected(ed);
        ui.close();
    }
    if item(ui, Icon::Hidden, tr("Hide everything else", "Скрыть всё остальное"), &key_text(Cmd::HideUnselected), any, tr("Only the selection stays in sight (isolate it)", "Видно остаётся только выделенное")) {
        isolate(ed);
        ui.close();
    }
    if item(ui, Icon::Visible, &format!("{} ({hidden})", tr("Show everything hidden", "Показать всё скрытое")), &key_text(Cmd::UnhideAll), hidden > 0, tr("Everything hidden is drawn again", "Всё скрытое снова видно")) {
        unhide_all(ed);
        ui.close();
    }
}

/// The View menu's Hammer entries: what is hidden and the cordon.
pub fn view_menu(ui: &mut egui::Ui, ed: &mut Editor) {
    ui.menu_button(icons::labelled(Icon::Visible, tr("Hidden things", "Скрытое")), |ui| visibility_entries(ui, ed));
    ui.menu_button(icons::labelled(Icon::Fit, tr("Cordon", "Кордон")), |ui| cordon_entries(ui, ed));
}

fn cordon_entries(ui: &mut egui::Ui, ed: &mut Editor) {
    ui.label(RichText::new(tr("A box on the map: outside it nothing is drawn or picked. Only the view; the map is saved whole", "Рамка на карте: вне её ничего не рисуется и не выбирается. Только вид; карта сохраняется целиком")).small().color(pal().text_dim));
    let c = &mut ed.hammer.cordon;
    let has = c.has_box();
    let mut on = c.on;
    if ui.add_enabled(has, egui::Checkbox::new(&mut on, tr("Cordon on", "Кордон включён"))).on_disabled_hover_text(tr("Draw a cordon box first", "Сначала нарисуйте рамку кордона")).changed() {
        c.on = on;
    }
    if item(ui, Icon::Fit, tr("Draw a cordon box", "Нарисовать рамку кордона"), "", ed.doc.is_some(), tr("Click two corners on the map, or drag from one to the other", "Кликните два угла на карте или протяните от одного к другому")) {
        ed.draw_cordon();
        ui.close();
    }
    if item(ui, Icon::Focus, tr("Cordon to the selection", "Кордон по выделенному"), "", ed.selected.is_some(), tr("The box round what is selected, 10 m more each way", "Рамка вокруг выделенного, на 10 м больше с каждой стороны")) {
        ed.cordon_to_selection();
        ui.close();
    }
    if item(ui, Icon::Close, tr("Clear the cordon", "Убрать кордон"), "", has, tr("The whole map in sight again", "Снова видна вся карта")) {
        ed.hammer.cordon = Default::default();
        ui.close();
    }
}

/// The status bar's switches: how many things are hidden (a click shows them) and the cordon
/// (a click turns it off or on; right-click: its menu).
pub fn status(ui: &mut egui::Ui, ed: &mut Editor) {
    if ed.doc.is_none() {
        return;
    }
    let hidden = ed.view_marks.hidden.len();
    if hidden > 0 {
        let r = ui.add(egui::Button::new(RichText::new(format!("{} {hidden}", Icon::Hidden.ch())).small().color(pal().accent)).frame(false)).on_hover_text(format!("{} {hidden}. {}{}", tr("Hidden:", "Скрыто:"), tr("Click to show them all again", "Клик: показать всё снова"), crate::controls::key_hint(Cmd::UnhideAll)));
        if r.clicked() {
            unhide_all(ed);
        }
        ui.separator();
    }
    if ed.hammer.cordon.has_box() || ed.cordon_drawing() {
        let on = ed.hammer.cordon.on;
        let color = if on { pal().accent } else { pal().text_dim };
        let r = ui.add(egui::Button::new(RichText::new(format!("{} {}", Icon::Fit.ch(), tr("cordon", "кордон"))).small().color(color)).frame(false)).on_hover_text(if on { tr("The view is cut down to the cordon box. Click to see the whole map (right-click: more)", "Вид ограничен рамкой кордона. Клик: вся карта (правый клик: ещё)") } else { tr("The cordon is off. Click to cut the view down to its box again (right-click: more)", "Кордон выключен. Клик: снова ограничить вид его рамкой (правый клик: ещё)") });
        if r.clicked() && ed.hammer.cordon.has_box() {
            ed.hammer.cordon.on = !on;
        }
        r.context_menu(|ui| cordon_entries(ui, ed));
        ui.separator();
    }
}
