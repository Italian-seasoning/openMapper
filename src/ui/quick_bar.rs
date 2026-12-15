//! The top bar's buttons, as the Quick Actions layout chosen has them (`crate::quick`):
//! each a command of the command search with its icon, a toggle drawn pressed while on,
//! its name and key in the tooltip. What does not fit goes in a "»" menu.

use super::*;
use crate::quick::{Item, TEST_DRIVE};
use crate::ui_palette::{self as palette, Command};

/// What the bar needs from the app this frame.
#[derive(Clone, Copy)]
pub(super) struct BarFacts {
    pub can_undo: bool,
    pub can_redo: bool,
    pub game_found: bool,
}

/// Whether a command is on (a tool chosen, a window open, something shown or hidden); None
/// for one that is not a toggle.
pub(crate) fn is_on(id: &str, st: &UiState, ed: &Editor) -> Option<bool> {
    use crate::editor::Xform;
    let tool = |t: Tool| Some(ed.tool == t);
    let xform = |x: Xform| Some(ed.tool == Tool::Select && ed.xform == x);
    match id {
        "Select" => xform(Xform::Select),
        "Move handles" => xform(Xform::Move),
        "Rotate handles" => xform(Xform::Rotate),
        "Scale handles" => xform(Xform::Scale),
        "Roads" => tool(Tool::Roads),
        "Objects" => tool(Tool::Objects),
        "Game logic" => tool(Tool::Logic),
        "Terrain" => tool(Tool::Terrain),
        "Paint" => tool(Tool::Paint),
        "Tiles" => tool(Tool::Tiles),
        "Snap vertex to vertex" => Some(ed.vertex_snap.is_some()),
        "Snap edge to edge" => Some(ed.edge_snap.is_some()),
        "Knife: cut roads" => Some(ed.cutting),
        "Ruler" => Some(ed.ruler.is_some()),
        "Traffic rules" => tool(Tool::Traffic),
        "Tile grid" => Some(ed.show_grid),
        "Hide trees" => Some(ed.hide[0]),
        "Hide objects" => Some(ed.hide[1]),
        "Hide roads and splines" => Some(ed.hide[2]),
        "What the game does not show" => Some(ed.show_technical),
        "AI lanes" => Some(ed.show_lanes),
        "Names of stops and start points" => Some(ed.show_names),
        "Contour lines" => Some(ed.contours.on),
        "Satellite overlay" => Some(st.geo.overlay),
        "Assets" => Some(st.assets.open),
        "Overview map" => Some(st.minimap.open),
        "Saved views…" => Some(st.views.open),
        "Toolbox…" => Some(st.groups.open),
        "Find in map…" => Some(st.find.open),
        "Edit history…" => Some(st.history_open),
        "History and branches…" => Some(st.vcs.open),
        "Earlier versions…" => Some(st.versions_open),
        "Check map…" => Some(st.check.open),
        "Objects on the map by folder" => Some(st.outliner.open),
        "key:view_2d" => Some(st.view_2d),
        _ => None,
    }
}

/// Whether a command can be run now (as its menu entry is greyed out).
pub(super) fn can_run(id: &str, ed: &Editor, f: BarFacts) -> bool {
    let any = ed.selected.is_some();
    match id {
        "Undo" | "key:undo" => f.can_undo,
        "Redo" | "key:redo" => f.can_redo,
        TEST_DRIVE | "key:test_drive" | "Test drive from the start point nearest the view" | "See this view in openOMSI" | "Check in openOMSI…" => f.game_found || (id == TEST_DRIVE && crate::drive::running()),
        "Cut" | "Copy" | "Duplicate" | "Delete" | "Deselect" | "Go to selection" | "Save as preset…" => any,
        "Paste" => ed.clip.is_some(),
        _ => true,
    }
}

/// " (key)" after a name: the key as the user has it.
fn key_of(c: &Command) -> String {
    if c.key.is_empty() { String::new() } else { format!(" ({})", palette::shown_key(&c.key)) }
}

/// The help of a button: its name and key, and where the bar had more to say before it
/// could be changed, that.
pub(super) fn tip(c: &Command, ed: &Editor, f: BarFacts) -> String {
    use crate::controls::{key_hint, Cmd};
    // (a tool's name and key, then what the mouse does with it)
    let tool = |t: Tool| format!("{}{}\n{}", t.label(), key_hint(tool_cmd(t)), t.hint());
    let xform = |x: crate::editor::Xform| format!("{}{}", x.label(), x.cmd().map(key_hint).unwrap_or_default());
    match c.id {
        "New map…" => tr("New map", "Новая карта").to_string(),
        "Open map…" => tr("Open a map", "Открыть карту").to_string(),
        "Save" => {
            let dirty = ed.doc.as_ref().is_some_and(|d| d.is_dirty());
            format!("{}{}{}", tr("Save", "Сохранить"), key_hint(Cmd::Save), if dirty { tr(": there are unsaved changes", ": есть несохранённые изменения") } else { "" })
        }
        "Import assets…" => tr("Import assets: a mod folder or .zip, a .obj / .x / .o3d model (or drop files on the window)", "Импорт ассетов: папка мода или .zip, модель .obj / .x / .o3d (или перетащите файлы в окно)").to_string(),
        "Undo" => format!("{}{}{}", tr("Undo", "Отменить"), key_hint(Cmd::Undo), ed.history.undo_label().map(|l| format!(": {l}")).unwrap_or_default()),
        "Select" => tool(Tool::Select),
        "Roads" => tool(Tool::Roads),
        "Objects" => tool(Tool::Objects),
        "Game logic" => tool(Tool::Logic),
        "Terrain" => tool(Tool::Terrain),
        "Paint" => tool(Tool::Paint),
        "Tiles" => tool(Tool::Tiles),
        "Traffic rules" => tool(Tool::Traffic),
        "Knife: cut roads" => crate::ui_edit::knife_help().to_string(),
        "Ruler" => crate::ui_edit::ruler_help().to_string(),
        "Move handles" => xform(crate::editor::Xform::Move),
        "Rotate handles" => xform(crate::editor::Xform::Rotate),
        "Scale handles" => xform(crate::editor::Xform::Scale),
        "Hide trees" if ed.hide[0] => tr("Trees hidden: click to show trees in the view again", "Деревья скрыты: щёлкните, чтобы снова показать их на виде").to_string(),
        "Hide trees" => tr("Hide trees: hide 2D and 3D trees in the view so roads and crossings underneath are easy to see", "Скрыть деревья: спрятать 2D- и 3D-деревья на виде, чтобы было видно дороги и перекрёстки под ними").to_string(),
        "Assets" => format!("{}{}", tr("Assets: every object and road type, with pictures", "Ассеты: все объекты и типы дорог с картинками"), key_hint(Cmd::Assets)),
        TEST_DRIVE if crate::drive::running() => format!("{}{}", tr("Close the openOMSI session started from here", "Закрыть сессию openOMSI, запущенную отсюда"), key_hint(Cmd::TestDrive)),
        TEST_DRIVE if f.game_found => format!("{}{}", tr("Choose where to start, the vehicle, the time and the weather, then drive the map in openOMSI", "Выбрать место старта, транспорт, время и погоду и проехать карту в openOMSI"), key_hint(Cmd::TestDrive)),
        TEST_DRIVE => tr("openOMSI was not found: install it to test maps", "openOMSI не найден: установите его, чтобы проверять карты").to_string(),
        _ => format!("{}{}", c.name, key_of(c)),
    }
}

/// A button's icon (Test drive's turns into a stop while a session runs).
fn icon_of(c: &Command) -> Icon {
    if c.id == TEST_DRIVE && crate::drive::running() { Icon::Stop } else { c.icon }
}

/// The name shown by the icon: shorter than the menu's (no "…"; Test drive as it was).
pub(crate) fn short_name(c: &Command) -> String {
    if c.id == TEST_DRIVE {
        return if crate::drive::running() { tr("Close test drive", "Закрыть тест-драйв") } else { tr("Test drive", "Тест-драйв") }.to_string();
    }
    c.name.trim_end_matches('…').to_string()
}

/// The width a place takes in the bar (to know what fits).
fn width_of(ui: &egui::Ui, item: &Item, cmds: &[Command], all_text: bool) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    match item {
        Item::Separator => ui.spacing().item_spacing.x * 2.0 + 6.0,
        Item::Spacer => 0.0,
        Item::Group { name, .. } => 42.0 + gap + if all_text { text_w(ui, name) + 6.0 } else { 0.0 },
        Item::Command { id, text } => match cmds.iter().find(|c| c.id == id) {
            None => 0.0,
            Some(c) if *text || all_text => 2.0 * ui.spacing().button_padding.x + 21.0 + text_w(ui, &short_name(c)) + gap,
            Some(_) => 30.0 + gap,
        },
    }
}

fn text_w(ui: &egui::Ui, t: &str) -> f32 {
    ui.painter().layout_no_wrap(t.to_string(), egui::FontId::proportional(13.0), Color32::WHITE).size().x
}

/// The bar's buttons, in the toolbar's row: the left part, "+", and from the space on the
/// right end before which the map's name and the command search stand.
pub(super) fn quick_bar(ui: &mut egui::Ui, st: &mut UiState, ed: &mut Editor, f: BarFacts, actions: &mut Vec<Action>) {
    use crate::controls::{key_text, Cmd};
    let cmds = palette::catalogue();
    let layout = st.quick.current();
    let all_text = layout.text;
    let items = layout.items.unwrap_or_else(crate::quick::default_items);
    // (right-clicking the bar between the buttons: what can be changed in it; the bar's own
    // height, as the panel's room goes down the window before it shrinks to fit)
    let bg = ui.interact(egui::Rect::from_min_size(ui.max_rect().min, Vec2::new(ui.max_rect().width(), 28.0)), Id::new("quick bar"), Sense::click());
    bg.context_menu(|ui| bar_menu(ui, st, None));
    let split = items.iter().position(|i| *i == Item::Spacer).unwrap_or(items.len());
    let (left, right) = (&items[..split], items.get(split + 1..).unwrap_or(&[]));
    // what the right end takes: its buttons, the map's name, the search
    let name = ed.doc.as_ref().map(|d| d.display_name().to_string());
    let right_w: f32 = right.iter().map(|i| width_of(ui, i, &cmds, all_text)).sum::<f32>() + name.as_deref().map(|n| text_w(ui, n) + 16.0).unwrap_or(0.0) + 8.0 + 190.0 + 12.0;
    let room = ui.available_width() - right_w - 30.0;
    let mut used = 0.0;
    let mut cut = left.len();
    for (i, item) in left.iter().enumerate() {
        used += width_of(ui, item, &cmds, all_text);
        if used > room - 32.0 && i + 1 < left.len() || used > room {
            cut = i;
            break;
        }
    }
    for (i, item) in left[..cut].iter().enumerate() {
        place(ui, st, ed, item, Some(i), &cmds, all_text, f, actions);
    }
    if cut < left.len() {
        let r = tool_button(ui, Icon::ChevronRight, false, true);
        let hint = tr("More of the bar's buttons: the window is too narrow for them", "Остальные кнопки панели: окно для них слишком узкое");
        help(st, &r, hint);
        let r = r.on_hover_text(hint);
        egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            for item in &left[cut..] {
                match item {
                    Item::Command { id, .. } => {
                        if let Some(c) = cmds.iter().find(|c| c.id == id) {
                            menu_entry(ui, st, ed, c, f, actions);
                        }
                    }
                    Item::Group { name, items } => {
                        ui.menu_button(icons::labelled(group_icon_of(items, &cmds), name), |ui| {
                            for c in items.iter().filter_map(|id| cmds.iter().find(|c| c.id == id)) {
                                menu_entry(ui, st, ed, c, f, actions);
                            }
                        });
                    }
                    Item::Separator => {
                        ui.separator();
                    }
                    Item::Spacer => {}
                }
            }
        });
    }
    // the way to add more, at the end of the left part: shown while the mouse is over the
    // bar (a lone "+" at rest read as a button that belonged to nothing)
    let bar_hovered = ui.rect_contains_pointer(ui.max_rect());
    let (rect, r) = ui.allocate_exact_size(Vec2::new(22.0, 28.0), Sense::click());
    if r.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(3), pal().hover);
    }
    if bar_hovered {
        icons::paint(ui.painter(), Icon::Add, rect.center(), 18.0, if r.hovered() { pal().text } else { pal().text_off });
    }
    let hint = tr("Customize the bar: add, remove and order its buttons (or right-click the bar)", "Настроить панель: добавить, убрать и расставить кнопки (или правый клик по панели)");
    help(st, &r, hint);
    let r = r.on_hover_text(hint);
    if r.clicked() {
        st.quick_edit.open = true;
    }
    r.context_menu(|ui| bar_menu(ui, st, None));
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        for (i, item) in right.iter().enumerate().rev() {
            place(ui, st, ed, item, Some(split + 1 + i), &cmds, all_text, f, actions);
        }
        if let Some(n) = name {
            // (unsaved changes: a dot by the map's name too, as the bar may have no Save button)
            let dirty = ed.doc.as_ref().is_some_and(|d| d.is_dirty());
            let r = ui.label(RichText::new(n).color(if dirty { pal().text } else { pal().text_dim }));
            if dirty {
                ui.painter().circle_filled(r.rect.left_center() - Vec2::new(7.0, 0.0), 3.0, pal().accent);
                ui.add_space(8.0);
            }
        }
        ui.add_space(8.0);
        if search_box(ui, &key_text(Cmd::Commands)).clicked() {
            st.palette.show();
        }
    });
}

/// One place of the bar: a button, a separator, a group's button.
#[allow(clippy::too_many_arguments)]
fn place(ui: &mut egui::Ui, st: &mut UiState, ed: &mut Editor, item: &Item, at: Option<usize>, cmds: &[Command], all_text: bool, f: BarFacts, actions: &mut Vec<Action>) {
    match item {
        Item::Separator => {
            ui.separator();
        }
        Item::Spacer => {}
        Item::Command { id, text } => {
            // (a command no longer there, from a later version's settings, is left out)
            let Some(c) = cmds.iter().find(|c| c.id == id) else { return };
            command_button(ui, st, ed, c, *text || all_text, at, f, actions);
        }
        Item::Group { name, items } => {
            let icon = group_icon_of(items, cmds);
            let (w, label) = if all_text { (42.0 + text_w(ui, name) + 6.0, Some(name.as_str())) } else { (42.0, None) };
            let (rect, r) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::click());
            // (an id of its own: the right-click menu's, the default one, closes it on a click)
            let menu_id = r.id.with("group menu");
            let open = egui::Popup::is_id_open(ui.ctx(), menu_id);
            let fill = if open || r.is_pointer_button_down_on() { pal().pressed } else if r.hovered() { pal().hover } else { Color32::TRANSPARENT };
            ui.painter().rect_filled(rect, CornerRadius::same(3), fill);
            // (on when one of its commands is: a tool chosen from the group still shows)
            if items.iter().any(|id| is_on(id, st, ed) == Some(true)) {
                ui.painter().line_segment([rect.left_bottom() + Vec2::new(4.0, -1.5), rect.right_bottom() + Vec2::new(-4.0, -1.5)], Stroke::new(2.0, pal().accent));
            }
            icons::paint(ui.painter(), icon, rect.left_center() + Vec2::new(15.0, 0.0), 20.0, pal().text);
            if let Some(l) = label {
                ui.painter().text(rect.left_center() + Vec2::new(29.0, 0.0), egui::Align2::LEFT_CENTER, l, egui::FontId::proportional(13.0), pal().text);
            }
            icons::paint(ui.painter(), Icon::ExpandMore, rect.right_center() - Vec2::new(8.0, 0.0), 14.0, pal().text_dim);
            let names: Vec<&str> = items.iter().filter_map(|id| cmds.iter().find(|c| c.id == id)).map(|c| c.name).collect();
            let hint = format!("{name}: {}", names.join(", "));
            help(st, &r, hint.clone());
            let r = r.on_hover_text(hint);
            egui::Popup::menu(&r).id(menu_id).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                for c in items.iter().filter_map(|id| cmds.iter().find(|c| c.id == id)) {
                    menu_entry(ui, st, ed, c, f, actions);
                }
                if items.is_empty() {
                    ui.label(RichText::new(tr("(empty: add commands to it in Customize)", "(пусто: добавьте команды в «Настроить»)")).color(pal().text_dim));
                }
            });
            r.context_menu(|ui| bar_menu(ui, st, at));
        }
    }
}

/// A group's icon: its first command's.
fn group_icon_of(items: &[String], cmds: &[Command]) -> Icon {
    items.first().and_then(|id| cmds.iter().find(|c| c.id == id)).map(|c| c.icon).unwrap_or(Icon::Inventory)
}

/// A command in a group's menu or the "»" menu.
fn menu_entry(ui: &mut egui::Ui, st: &mut UiState, ed: &mut Editor, c: &Command, f: BarFacts, actions: &mut Vec<Action>) {
    let on = is_on(c.id, st, ed) == Some(true);
    let key = if c.key.is_empty() { String::new() } else { palette::shown_key(&c.key) };
    let r = ui.add_enabled(can_run(c.id, ed, f), egui::Button::new(icons::labelled(icon_of(c), c.name)).shortcut_text(key).selected(on));
    if r.clicked() {
        palette::run(c, st, ed, actions);
        ui.close();
    }
}

#[allow(clippy::too_many_arguments)]
fn command_button(ui: &mut egui::Ui, st: &mut UiState, ed: &mut Editor, c: &Command, text: bool, at: Option<usize>, f: BarFacts, actions: &mut Vec<Action>) {
    let on = is_on(c.id, st, ed);
    let enabled = can_run(c.id, ed, f);
    let r = if text {
        // (a name by the icon: a framed button, as Test drive always was)
        ui.add_enabled(enabled, egui::Button::new(icons::labelled(icon_of(c), &short_name(c))).selected(on == Some(true)))
    } else {
        tool_button(ui, icon_of(c), on == Some(true), enabled)
    };
    // (unsaved changes: a dot on Save)
    if c.id == "Save" && ed.doc.as_ref().is_some_and(|d| d.is_dirty()) {
        ui.painter().circle_filled(r.rect.right_top() + Vec2::new(-6.0, 6.0), 3.0, pal().accent);
    }
    let hint = tip(c, ed, f);
    help(st, &r, hint.clone());
    let r = r.on_hover_text(&hint).on_disabled_hover_text(&hint);
    if r.clicked() {
        palette::run(c, st, ed, actions);
    }
    r.context_menu(|ui| {
        // (Test drive's own: where to start from)
        if c.id == TEST_DRIVE {
            play_here_items(ui, f.game_found, actions);
            ui.separator();
        }
        bar_menu(ui, st, at);
    });
}

/// The bar's right-click menu; `at`: the button right-clicked, which can be taken away.
pub(super) fn bar_menu(ui: &mut egui::Ui, st: &mut UiState, at: Option<usize>) {
    if let Some(i) = at
        && menu_item(ui, Icon::Close, tr("Remove from the bar", "Убрать с панели"), "", true)
    {
        st.quick.remove(i);
        ui.close();
    }
    if menu_item(ui, Icon::Tune, tr("Customize the bar…", "Настроить панель…"), "", true) {
        st.quick_edit.open = true;
        ui.close();
    }
    let mut text = st.quick.current().text;
    if check(ui, &mut text, icons::labelled(Icon::Label, tr("Names by the icons", "Названия у значков"))).changed() {
        st.quick.layout_mut().text = text;
    }
    if st.quick.layouts.len() > 1 {
        ui.separator();
        for i in 0..st.quick.layouts.len() {
            if radio(ui, st.quick.active == i, layout_name(&st.quick.layouts[i].name)).clicked() {
                st.quick.active = i;
                ui.close();
            }
        }
    }
    ui.separator();
    if menu_item(ui, Icon::Restart, tr("Reset the bar to default", "Вернуть панель по умолчанию"), "", !st.quick.is_default()) {
        st.quick.reset();
        ui.close();
    }
}

/// A layout's name ("" is the first one's: Standard).
pub(super) fn layout_name(name: &str) -> String {
    if name.is_empty() { tr("Standard", "Стандартная").to_string() } else { name.to_string() }
}
