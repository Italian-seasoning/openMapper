//! Customize the top bar: every command by menu and by search on the left, to add; the
//! bar's buttons on the right, to drag into order, put in groups, separate or take away;
//! the named layouts above them. Changes show in the bar at once and are kept in the
//! settings (`crate::quick`).

use super::quick_bar::{is_on, layout_name, short_name};
use super::*;
use crate::quick::{shift, Item};
use egui::UiBuilder;
use crate::ui_palette::{self as palette, Cat, Command};

/// The window's own state (the layouts themselves are `UiState::quick`).
#[derive(Default)]
pub struct Customize {
    pub open: bool,
    search: String,
    /// The menu whose commands are listed (None: all of them).
    cat: Option<Cat>,
    /// The group commands are added to (its place in the bar), else the bar itself.
    target: Option<usize>,
    /// A row taken by its handle: in a group's list (its place) or the bar's, and from where.
    drag: Option<(Option<usize>, usize)>,
}

/// Where a dragged row was let go this frame, to move it there after the lists are drawn.
struct Drop {
    group: Option<usize>,
    from: usize,
    to: usize,
}

pub(super) fn window(ctx: &egui::Context, st: &mut UiState, ed: &Editor) {
    if !st.quick_edit.open {
        return;
    }
    let mut open = true;
    // (under the bar it changes, so the bar is seen changing; the lists as tall as the window
    // has room for, their buttons kept in view)
    let screen = ctx.content_rect();
    let list_h = (screen.height() - 330.0).clamp(160.0, 520.0);
    egui::Window::new(icons::heading(Icon::Tune, tr("Customize the top bar", "Настройка верхней панели")))
        .id(Id::new("quick customize"))
        .open(&mut open)
        .pivot(egui::Align2::CENTER_TOP)
        .default_pos(egui::pos2(screen.center().x, screen.top() + 84.0))
        .default_width(780.0)
        .min_width(620.0)
        .collapsible(false)
        .show(ctx, |ui| {
            let cmds = palette::catalogue();
            ui.columns(2, |cols| {
                commands_column(&mut cols[0], st, ed, &cmds, list_h);
                bar_column(&mut cols[1], st, &cmds, list_h);
            });
        });
    st.quick_edit.open &= open;
}

/// Every command, to add: a search, the menus as tabs, a row each with its "+".
fn commands_column(ui: &mut egui::Ui, st: &mut UiState, ed: &Editor, cmds: &[Command], list_h: f32) {
    section(ui, Icon::Command, tr("Commands", "Команды"));
    ui.add_space(4.0);
    let cz = &mut st.quick_edit;
    ui.add(egui::TextEdit::singleline(&mut cz.search).hint_text(tr("Search commands", "Поиск команд")).desired_width(f32::INFINITY));
    let shown = |c: Option<Cat>| c.map(Cat::label).unwrap_or(tr("All", "Все"));
    egui::ComboBox::from_id_salt("quick cat").selected_text(shown(cz.cat)).width(ui.available_width()).show_ui(ui, |ui| {
        for c in std::iter::once(None).chain(Cat::ALL.map(Some)) {
            ui.selectable_value(&mut cz.cat, c, shown(c));
        }
    });
    // (the target is checked here: the bar may have changed since it was chosen)
    let items = st.quick.items();
    let group = st.quick_edit.target.and_then(|i| match items.get(i) {
        Some(Item::Group { name, .. }) => Some((i, name.clone())),
        _ => None,
    });
    if group.is_none() {
        st.quick_edit.target = None;
    }
    let into = match &group {
        Some((_, n)) => format!("{} «{n}»", tr("Adding to the group", "Добавляется в группу")),
        None => tr("Adding to the bar, before its right end", "Добавляется на панель, перед её правым краем").to_string(),
    };
    ui.label(RichText::new(into).small().color(pal().text_dim));
    let q: Vec<String> = st.quick_edit.search.to_lowercase().split_whitespace().map(str::to_string).collect();
    let mut add = None;
    // (as tall as the bar's column beside it: its header and buttons take about 90 more)
    egui::ScrollArea::vertical().id_salt("quick commands").auto_shrink([false, false]).min_scrolled_height(list_h + 50.0).max_height(list_h + 50.0).show(ui, |ui| {
        let mut last = None;
        for c in cmds.iter().filter(|c| st.quick_edit.cat.is_none_or(|k| k == c.cat)) {
            let name = c.name.to_lowercase();
            if !q.iter().all(|w| name.contains(w.as_str()) || c.id.to_lowercase().contains(w.as_str())) {
                continue;
            }
            // (all of them: under their menu's name)
            if st.quick_edit.cat.is_none() && last != Some(c.cat) {
                ui.add_space(4.0);
                ui.label(RichText::new(c.cat.label()).small().strong().color(pal().text_dim));
                last = Some(c.cat);
            }
            let there = match &group {
                Some((g, _)) => matches!(items.get(*g), Some(Item::Group { items, .. }) if items.iter().any(|i| i == c.id)),
                None => st.quick.contains(c.id),
            };
            if command_row(ui, c, there, is_on(c.id, st, ed).is_some()) {
                add = Some(c.id);
            }
        }
    });
    if let Some(id) = add {
        st.quick.add(id, group.map(|g| g.0));
    }
}

/// A command in the list: its icon, name and key, "+" to add it (a tick if it is there);
/// a double click adds it too. Whether it is to be added.
fn command_row(ui: &mut egui::Ui, c: &Command, there: bool, toggle: bool) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 3.0, pal().hover);
    }
    let p = ui.painter();
    icons::paint(p, c.icon, rect.left_center() + Vec2::new(12.0, 0.0), 16.0, pal().text);
    p.text(rect.left_center() + Vec2::new(28.0, 0.0), egui::Align2::LEFT_CENTER, c.name, egui::FontId::proportional(13.0), pal().text);
    if !c.key.is_empty() {
        p.text(rect.right_center() - Vec2::new(30.0, 0.0), egui::Align2::RIGHT_CENTER, palette::shown_key(&c.key), egui::FontId::proportional(11.0), pal().text_dim);
    }
    let plus = egui::Rect::from_center_size(rect.right_center() - Vec2::new(12.0, 0.0), Vec2::splat(20.0));
    let pr = ui.interact(plus, resp.id.with("add"), if there { Sense::hover() } else { Sense::click() });
    if pr.hovered() && !there {
        ui.painter().rect_filled(plus, 3.0, pal().pressed);
    }
    icons::paint(ui.painter(), if there { Icon::Check } else { Icon::Add }, plus.center(), 16.0, if there { pal().ok } else { pal().text });
    let mut hint = c.name.to_string();
    hint.push('\n');
    if toggle {
        hint.push_str(tr("Switches on and off: shown pressed while on", "Включается и выключается: нажата, пока включена"));
        hint.push('\n');
    }
    hint.push_str(if there { tr("Already in the bar", "Уже на панели") } else { tr("Click + or double-click to add it", "Щёлкните + или дважды по строке, чтобы добавить") });
    let twice = resp.double_clicked();
    resp.on_hover_text(&hint);
    let pr = pr.on_hover_text(&hint);
    !there && (pr.clicked() || twice)
}

/// The bar's buttons: the layouts, names by the icons, the list to order, and what more can
/// be added.
fn bar_column(ui: &mut egui::Ui, st: &mut UiState, cmds: &[Command], list_h: f32) {
    section(ui, Icon::Tune, tr("The bar", "Панель"));
    ui.add_space(4.0);
    layouts_row(ui, st);
    let mut text = st.quick.current().text;
    if check(ui, &mut text, tr("Names by the icons (icon and text)", "Названия у значков (значок и текст)")).changed() {
        st.quick.layout_mut().text = text;
    }
    ui.label(RichText::new(tr("Drag the handles to change the order; right-click a command to put it in a group", "Тяните за ручки, чтобы поменять порядок; правый клик по команде: положить её в группу")).small().color(pal().text_dim));
    let mut drop = None;
    egui::ScrollArea::vertical().id_salt("quick bar list").auto_shrink([false, false]).min_scrolled_height(list_h).max_height(list_h).show(ui, |ui| {
        drop = bar_list(ui, st, cmds);
    });
    if let Some(d) = drop {
        match d.group {
            None => shift(st.quick.edit(), d.from, d.to),
            Some(g) => {
                if let Some(Item::Group { items, .. }) = st.quick.edit().get_mut(g) {
                    shift(items, d.from, d.to);
                }
            }
        }
    }
    ui.horizontal_wrapped(|ui| {
        if ui.button(icons::labelled(Icon::Flatten, tr("Separator", "Разделитель"))).on_hover_text(tr("A line between buttons", "Линия между кнопками")).clicked() {
            st.quick.add_item(Item::Separator);
        }
        if ui.button(icons::labelled(Icon::Inventory, tr("Group", "Группа"))).on_hover_text(tr("A button that opens a menu of commands: choose it, then add commands to it", "Кнопка с меню команд: выберите её и добавляйте в неё команды")).clicked() {
            let at = st.quick.add_item(Item::Group { name: tr("Group", "Группа").to_string(), items: Vec::new() });
            st.quick_edit.target = Some(at);
        }
        let has_space = st.quick.items().contains(&Item::Spacer);
        if ui.add_enabled(!has_space, egui::Button::new(icons::labelled(Icon::Right, tr("Right end", "Правый край")))).on_hover_text(tr("What comes after it stands at the bar's right end", "То, что после него, стоит у правого края панели")).clicked() {
            st.quick.add_item(Item::Spacer);
        }
        if ui.add_enabled(!st.quick.is_default(), egui::Button::new(icons::labelled(Icon::Restart, tr("Reset to default", "По умолчанию")))).on_hover_text(tr("The bar's buttons as openMapper first had them", "Кнопки панели такими, какими они были изначально")).clicked() {
            st.quick.reset();
            st.quick_edit.target = None;
        }
    });
}

/// The named layouts: which is shown, a new one, its name, deleting it.
fn layouts_row(ui: &mut egui::Ui, st: &mut UiState) {
    let q = &mut st.quick;
    ui.horizontal(|ui| {
        ui.label(tr("Layout", "Набор"));
        let names: Vec<String> = q.layouts.iter().map(|l| layout_name(&l.name)).collect();
        let now = q.active.min(names.len().saturating_sub(1));
        egui::ComboBox::from_id_salt("quick layout").selected_text(names.get(now).cloned().unwrap_or_default()).width(130.0).show_ui(ui, |ui| {
            for (i, n) in names.iter().enumerate() {
                if ui.selectable_label(i == now, n).clicked() {
                    q.active = i;
                }
            }
        });
        let n = q.layouts.len() + 1;
        if crate::icons::small(ui, Icon::Add, tr("A new layout, starting from this one: switch between them by right-clicking the bar", "Новый набор, начиная с этого: переключаются правым кликом по панели")).clicked() {
            q.add_layout(format!("{} {n}", tr("Layout", "Набор")));
            st.quick_edit.target = None;
        }
        let one = q.layouts.len() == 1;
        if ui.add_enabled(!one, egui::Button::new(Icon::Delete.text(15.0)).small()).on_hover_text(tr("Delete this layout", "Удалить этот набор")).clicked() {
            q.remove_layout();
            st.quick_edit.target = None;
        }
    });
    // (the first one's name may stay empty: it is then called Standard in every language)
    let l = st.quick.layout_mut();
    ui.horizontal(|ui| {
        ui.label(tr("Name", "Название"));
        ui.add(egui::TextEdit::singleline(&mut l.name).hint_text(tr("Standard", "Стандартная")).desired_width(f32::INFINITY));
    });
}

/// The rows of the bar and of its groups; where a dragged row was let go.
fn bar_list(ui: &mut egui::Ui, st: &mut UiState, cmds: &[Command]) -> Option<Drop> {
    let items = st.quick.items();
    let mut rows = Vec::new();
    let mut inner: Vec<(usize, Vec<egui::Rect>)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let rect = match item {
            Item::Command { id, text } => command_item(ui, st, i, id, *text, cmds, &items),
            Item::Separator => plain_row(ui, st, i, Icon::Flatten, tr("Separator", "Разделитель"), tr("A line between buttons", "Линия между кнопками")),
            Item::Spacer => plain_row(ui, st, i, Icon::Right, tr("Right end", "Правый край"), tr("Right end: what follows stands at the bar's right end", "Правый край: следующее стоит у правого края панели")),
            Item::Group { name, items: members } => {
                let (rect, member_rects) = group_item(ui, st, i, name, members, cmds);
                inner.push((i, member_rects));
                rect
            }
        };
        rows.push(rect);
    }
    if items.is_empty() {
        ui.label(RichText::new(tr("The bar is empty: add commands from the list on the left", "Панель пуста: добавьте команды из списка слева")).italics().color(pal().text_dim));
    }
    // the row taken: a line where it would go; let go, it goes there
    let (group, from) = st.quick_edit.drag?;
    let let_go = ui.ctx().input(|i| !i.pointer.any_down());
    if let_go {
        st.quick_edit.drag = None;
    }
    let list = match group {
        None => rows,
        Some(g) => inner.into_iter().find(|(i, _)| *i == g).map(|(_, r)| r)?,
    };
    let y = ui.ctx().pointer_latest_pos()?.y;
    let to = list.iter().filter(|r| r.center().y < y).count();
    let line_y = if to == 0 { list.first()?.top() } else { list[to - 1].bottom() };
    let x = list.first()?.x_range();
    ui.painter().hline(x, line_y, Stroke::new(2.0, pal().accent));
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let_go.then_some(Drop { group, from, to })
}

/// The handle a row is dragged by: six dots.
fn handle(ui: &mut egui::Ui, st: &mut UiState, group: Option<usize>, at: usize) {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(14.0, 22.0), Sense::drag());
    let c = if r.hovered() || r.dragged() { pal().text } else { pal().text_off };
    for dx in [-2.5, 2.5] {
        for dy in [-5.0, 0.0, 5.0] {
            ui.painter().circle_filled(rect.center() + Vec2::new(dx, dy), 1.4, c);
        }
    }
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if r.drag_started() {
        st.quick_edit.drag = Some((group, at));
    }
    r.on_hover_text(tr("Drag to move it", "Тяните, чтобы переместить"));
}

/// A row's frame: drawn highlighted while it is the one dragged.
fn row(ui: &mut egui::Ui, dragged: bool, add: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    let fill = if dragged { pal().selection } else { Color32::TRANSPARENT };
    Frame::new().fill(fill).corner_radius(3.0).inner_margin(Margin::symmetric(2, 0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(add);
    })
    .response
    .rect
}

fn remove_button(ui: &mut egui::Ui) -> bool {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| crate::icons::small(ui, Icon::Close, tr("Remove from the bar", "Убрать с панели")).clicked()).inner
}

fn plain_row(ui: &mut egui::Ui, st: &mut UiState, at: usize, icon: Icon, text: &str, hint: &str) -> egui::Rect {
    let dragged = st.quick_edit.drag == Some((None, at));
    let mut gone = false;
    let rect = row(ui, dragged, |ui| {
        handle(ui, st, None, at);
        ui.label(icon.text(16.0).color(pal().text_dim));
        ui.label(RichText::new(text).color(pal().text_dim)).on_hover_text(hint);
        gone = remove_button(ui);
    });
    if gone {
        st.quick.remove(at);
    }
    rect
}

#[allow(clippy::too_many_arguments)]
fn command_item(ui: &mut egui::Ui, st: &mut UiState, at: usize, id: &str, text: bool, cmds: &[Command], items: &[Item]) -> egui::Rect {
    let c = cmds.iter().find(|c| c.id == id);
    let dragged = st.quick_edit.drag == Some((None, at));
    let (mut gone, mut name_flip) = (false, false);
    // (the row's own click, for its right-click menu, set up before what is in it: set up
    // after, it lay over the remove and name buttons and took their clicks)
    let scope = ui.scope_builder(UiBuilder::new().id_salt(("quick row", at)).sense(Sense::click()), |ui| row(ui, dragged, |ui| {
        handle(ui, st, None, at);
        match c {
            Some(c) => {
                ui.label(c.icon.text(16.0));
                ui.label(c.name);
            }
            // (from a later version's settings, or a mended file)
            None => {
                ui.label(Icon::Warning.text(16.0).color(pal().text_dim));
                ui.label(RichText::new(format!("{id} ({})", tr("no such command", "нет такой команды"))).color(pal().text_dim));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            gone = crate::icons::small(ui, Icon::Close, tr("Remove from the bar", "Убрать с панели")).clicked();
            if c.is_some() {
                let col = if text { pal().accent } else { pal().text_off };
                let hint = if text { tr("Its name is shown by its icon: click for the icon only", "Название показано у значка: щёлкните, чтобы оставить только значок") } else { tr("Show its name by its icon", "Показывать название у значка") };
                name_flip = ui.add(egui::Button::new(Icon::Label.text(15.0).color(col)).small().frame(false)).on_hover_text(hint).clicked();
                if text && let Some(c) = c {
                    ui.label(RichText::new(short_name(c)).small().color(pal().text_dim));
                }
            }
        });
    }));
    let (rect, r) = (scope.inner, scope.response);
    // (right-click: into a group)
    let groups: Vec<(usize, String)> = items.iter().enumerate().filter_map(|(i, it)| if let Item::Group { name, .. } = it { Some((i, name.clone())) } else { None }).collect();
    let mut into = None;
    r.context_menu(|ui| {
        if groups.is_empty() {
            ui.label(RichText::new(tr("No groups yet: add one below", "Групп пока нет: добавьте внизу")).color(pal().text_dim));
        }
        for (g, n) in &groups {
            if menu_item(ui, Icon::Inventory, &format!("{} «{n}»", tr("Into the group", "В группу")), "", true) {
                into = Some(*g);
                ui.close();
            }
        }
    });
    if let Some(g) = into {
        st.quick.put_in_group(at, g);
    } else if gone {
        st.quick.remove(at);
    } else if name_flip && let Some(Item::Command { text, .. }) = st.quick.edit().get_mut(at) {
        *text = !*text;
    }
    rect
}

/// A group: its name to change, whether commands are added to it, its commands (dragged
/// among themselves, taken out of it, removed).
fn group_item(ui: &mut egui::Ui, st: &mut UiState, at: usize, name: &str, members: &[String], cmds: &[Command]) -> (egui::Rect, Vec<egui::Rect>) {
    let dragged = st.quick_edit.drag == Some((None, at));
    let targeted = st.quick_edit.target == Some(at);
    let mut new_name = name.to_string();
    let (mut gone, mut aim) = (false, false);
    let mut member_rects = Vec::new();
    let (mut out, mut drop_member) = (None, None);
    let rect = Frame::new()
        .fill(if dragged { pal().selection } else { Color32::TRANSPARENT })
        .stroke(Stroke::new(1.0, if targeted { pal().accent } else { pal().border }))
        .corner_radius(3.0)
        .inner_margin(Margin::symmetric(2, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                handle(ui, st, None, at);
                ui.label(Icon::Inventory.text(16.0));
                ui.add(egui::TextEdit::singleline(&mut new_name).desired_width(140.0)).on_hover_text(tr("The group's name, in its button's help", "Название группы, в подсказке её кнопки"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    gone = crate::icons::small(ui, Icon::Close, tr("Remove the group and its commands from the bar", "Убрать группу и её команды с панели")).clicked();
                    let hint = if targeted { tr("Commands chosen on the left go into this group: click to add to the bar instead", "Команды слева добавляются в эту группу: щёлкните, чтобы добавлять на панель") } else { tr("Add the commands chosen on the left to this group", "Добавлять выбранные слева команды в эту группу") };
                    aim = ui.add(egui::Button::new(icons::labelled(Icon::Add, tr("Add here", "Сюда"))).small().selected(targeted)).on_hover_text(hint).clicked();
                });
            });
            for (j, id) in members.iter().enumerate() {
                let c = cmds.iter().find(|c| c.id == id);
                let dragged = st.quick_edit.drag == Some((Some(at), j));
                let r = row(ui, dragged, |ui| {
                    ui.add_space(18.0);
                    handle(ui, st, Some(at), j);
                    ui.label(c.map(|c| c.icon).unwrap_or(Icon::Warning).text(16.0));
                    ui.label(c.map(|c| c.name).unwrap_or(id));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if crate::icons::small(ui, Icon::Close, tr("Remove from the group", "Убрать из группы")).clicked() {
                            drop_member = Some(j);
                        }
                        if crate::icons::small(ui, Icon::Up, tr("Take it out of the group, onto the bar", "Вынуть из группы на панель")).clicked() {
                            out = Some(j);
                        }
                    });
                });
                member_rects.push(r);
            }
            if members.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(34.0);
                    ui.label(RichText::new(tr("Empty: choose Add here, then commands on the left", "Пусто: нажмите «Сюда», затем команды слева")).small().color(pal().text_dim));
                });
            }
        })
        .response
        .rect;
    if gone {
        st.quick.remove(at);
        st.quick_edit.target = None;
    } else if let Some(j) = out {
        st.quick.out_of_group(at, j);
    } else if let Some(j) = drop_member {
        if let Some(Item::Group { items, .. }) = st.quick.edit().get_mut(at) {
            items.remove(j);
        }
    } else if new_name != name && let Some(Item::Group { name, .. }) = st.quick.edit().get_mut(at) {
        *name = new_name;
    }
    if aim {
        st.quick_edit.target = if targeted { None } else { Some(at) };
    }
    (rect, member_rects)
}
