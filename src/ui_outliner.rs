//! The Objects panel beside the Select tool: everything on the map as a tree of the folders
//! its files lie in (Sceneryobjects › Buildings_MC › …), each kind with how many there are
//! and each one of them a click away, as a scene's hierarchy in Unity. Each row has an eye
//! that hides or shows it in the view (Hammer's visgroups), and the selection can be kept as a
//! set to come back to.

use std::collections::{BTreeMap, HashSet};
use std::hash::{Hash, Hasher};

use egui::{RichText, Vec2};
use glam::DVec2;

use crate::doc::{tile_origin, Document, Sel, TileKey};
use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::library::Library;
use crate::ui::Action;
use crate::theme::pal;

/// How many of one kind are listed one by one (the rest are counted).
const LIST: usize = 200;

/// One thing on the map.
#[derive(Clone)]
struct Item {
    sel: Sel,
    at: DVec2,
    /// A stop's or a start point's name, else empty.
    name: String,
}

/// A folder: its subfolders and the kinds of thing (by file) in it.
#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    /// File (as the map names it) → the things of it.
    files: BTreeMap<String, Vec<Item>>,
    count: usize,
}

impl Folder {
    fn add(&mut self, file: &str, item: Item) {
        self.count += 1;
        let parts: Vec<&str> = file.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
        let mut f = self;
        for p in &parts[..parts.len().saturating_sub(1)] {
            // (folders of one name in either case are one)
            let key = f.folders.keys().find(|k| k.eq_ignore_ascii_case(p)).cloned().unwrap_or_else(|| p.to_string());
            f = f.folders.entry(key).or_default();
            f.count += 1;
        }
        let key = f.files.keys().find(|k| k.eq_ignore_ascii_case(file)).cloned().unwrap_or_else(|| file.to_string());
        f.files.entry(key).or_default().push(item);
    }
}

/// What the list shows: everything, objects only or roads and splines only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Show {
    #[default]
    All,
    Objects,
    Splines,
}

impl Show {
    fn keeps(self, s: Sel) -> bool {
        match self {
            Show::All => true,
            Show::Objects => !matches!(s, Sel::Spline(..)),
            Show::Splines => matches!(s, Sel::Spline(..)),
        }
    }
}

#[derive(Default)]
pub struct Outliner {
    /// The Select panel shows the objects (else the tools).
    pub open: bool,
    search: String,
    /// All, objects or splines (the chips beside the search).
    show: Show,
    key: u64,
    root: Folder,
    /// What the search keeps of `root`, and for which map state and search.
    view: Folder,
    view_for: Option<(u64, String, Show)>,
}

impl Outliner {
    /// Open with `search` typed (checks without a person at the screen).
    pub fn show_with(&mut self, search: &str) {
        self.open = true;
        self.search = search.to_string();
    }

    /// The tree made again when the map's content changed.
    fn refresh(&mut self, doc: &Document) {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        doc.dir.hash(&mut h);
        for (k, t) in &doc.tiles {
            k.hash(&mut h);
            t.content_rev.hash(&mut h);
        }
        doc.global.entry_points.len().hash(&mut h);
        let key = h.finish();
        if key == self.key {
            return;
        }
        self.key = key;
        let mut root = Folder::default();
        let mut keys: Vec<TileKey> = doc.tiles.keys().copied().collect();
        keys.sort();
        for k in keys {
            let t = &doc.tiles[&k];
            let org = tile_origin(k);
            for o in t.tile.objects.iter().chain(&t.tile.attach_objects) {
                let name = if o.flag == 7 {
                    o.extra.first().map(|n| n.replace('@', " ")).unwrap_or_default()
                } else {
                    doc.global.entry_points.iter().find(|e| e.object_id == o.id).map(|e| e.name.clone()).unwrap_or_default()
                };
                root.add(&o.file, Item { sel: Sel::Object(k, o.id), at: org + DVec2::new(o.pos[0], o.pos[1]), name });
            }
            for s in t.tile.splines.iter().filter(|s| !s.deleted) {
                root.add(&s.file, Item { sel: Sel::Spline(k, s.id), at: org + DVec2::new(s.pos[0], s.pos[1]), name: String::new() });
            }
            // (each [splineAttachement] record is a thing of its own)
            for a in &t.tile.spline_attachments {
                let at = crate::selection::attachment_first(doc, k, a.id).map(|f| f.pose.pos.truncate()).unwrap_or(org);
                root.add(&a.file, Item { sel: Sel::Attached(k, a.id), at, name: a.strings.first().cloned().unwrap_or_default() });
            }
        }
        self.root = root;
    }

    pub fn panel(&mut self, ui: &mut egui::Ui, ed: &mut Editor, lib: &Library, actions: &mut Vec<Action>) {
        let Some(doc) = ed.doc.as_ref() else { return };
        self.refresh(doc);
        ui.horizontal(|ui| {
            ui.label(Icon::Search.text(16.0).color(pal().text_dim));
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(tr("Name, file or IDCode", "Имя, файл или IDCode")).desired_width(f32::INFINITY));
        });
        ui.horizontal(|ui| {
            for (v, name, hint) in [
                (Show::All, tr("All", "Всё"), tr("Everything on the map", "Всё на карте")),
                (Show::Objects, tr("Objects", "Объекты"), tr("Objects only", "Только объекты")),
                (Show::Splines, tr("Splines", "Сплайны"), tr("Roads and splines only", "Только дороги и сплайны")),
            ] {
                if ui.selectable_label(self.show == v, name).on_hover_text(hint).clicked() {
                    self.show = v;
                }
            }
        });
        let hidden_n = ed.view_marks.hidden.len();
        let mut show_all = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} {}", self.root.count, tr("things on the map", "объектов на карте"))).small().color(pal().text_dim));
            if hidden_n > 0 {
                ui.label(RichText::new(format!("·  {hidden_n} {}", tr("hidden", "скрыто"))).small().color(pal().accent));
                show_all = ui.small_button(icons::labelled(Icon::Visible, tr("Show all", "Показать всё"))).on_hover_text(format!("{}{}", tr("Everything hidden is drawn again", "Всё скрытое снова видно"), crate::controls::key_hint(crate::controls::Cmd::UnhideAll))).clicked();
            }
        });
        let q = self.search.trim().to_lowercase();
        let view_key = (self.key, q.clone(), self.show);
        if self.view_for.as_ref() != Some(&view_key) {
            let mut view = Folder::default();
            if !q.is_empty() || self.show != Show::All {
                self.root.keep_shown(&q, self.show, lib, &mut view);
            }
            self.view = view;
            self.view_for = Some(view_key);
        }
        let shown = if q.is_empty() && self.show == Show::All { &self.root } else { &self.view };
        let selected = ed.selection();
        let hidden = &ed.view_marks.hidden;
        // the map's groups first
        let mut pick_group: Option<usize> = None;
        if !ed.groups().is_empty() {
            let current = ed.selected_group();
            egui::CollapsingHeader::new(RichText::new(format!("{}  ({})", tr("Groups", "Группы"), ed.groups().len())).color(pal().text_strong)).id_salt("outliner groups").icon(folder_icon).default_open(true).show(ui, |ui| {
                for (i, g) in ed.groups().iter().enumerate().filter(|(_, g)| q.is_empty() || g.name.to_lowercase().contains(&q)) {
                    if ui.selectable_label(current == Some(i), format!("{}  ·  {}", g.name, g.ids.len())).on_hover_text(tr("Select the group and go there", "Выделить группу и перейти")).clicked() {
                        pick_group = Some(i);
                    }
                }
            });
        }
        // selection sets: what was selected, kept to be selected again (Hammer's)
        let mut recall: Option<(usize, bool)> = None;
        let mut forget: Option<usize> = None;
        let mut save_set = false;
        egui::CollapsingHeader::new(RichText::new(format!("{}  ({})", tr("Selection sets", "Наборы выделения"), ed.hammer.sets.len())).color(pal().text_strong)).id_salt("outliner sets").icon(folder_icon).default_open(!ed.hammer.sets.is_empty()).show(ui, |ui| {
            save_set = ui.add_enabled(!selected.is_empty(), egui::Button::new(icons::labelled(Icon::Bookmark, tr("Save the selection as a set", "Сохранить выделенное как набор")))).on_hover_text(tr("Kept until the map is closed: a click selects it again (Shift: adds it). Unlike a group, its things are picked one by one as before", "Хранится до закрытия карты: клик снова выделяет (Shift: добавляет). В отличие от группы, его вещи выбираются по одной, как раньше")).on_disabled_hover_text(tr("Select something first", "Сначала выделите что-нибудь")).clicked();
            for (i, (name, v)) in ed.hammer.sets.iter().enumerate() {
                ui.horizontal(|ui| {
                    let r = ui.selectable_label(false, format!("{name}  ·  {}", v.len())).on_hover_text(tr("Select it again (Shift: add it to the selection)", "Выделить снова (Shift: добавить к выделению)"));
                    if r.clicked() {
                        recall = Some((i, ui.input(|inp| inp.modifiers.shift)));
                    }
                    if ui.small_button(Icon::Close.text(13.0)).on_hover_text(tr("Forget this set", "Забыть этот набор")).clicked() {
                        forget = Some(i);
                    }
                });
            }
        });
        let mut go: Option<(Sel, DVec2)> = None;
        let mut alike: Option<Sel> = None;
        let mut all: Option<Vec<Sel>> = None;
        let mut eye: Option<Vec<Sel>> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            show_folder(ui, shown, "", &q, lib, &selected, hidden, &mut Picks { go: &mut go, alike: &mut alike, all: &mut all, eye: &mut eye });
        });
        if show_all {
            ed.view_marks.hidden.clear();
        }
        if let Some(v) = eye {
            ed.toggle_hidden(&v);
        }
        if save_set {
            if let Some(i) = ed.save_selection_set() {
                let name = ed.hammer.sets[i].0.clone();
                ed.toast(format!("{} «{name}»", tr("Saved as", "Сохранено как")));
            }
        }
        if let Some((i, add)) = recall {
            let n = ed.recall_selection_set(i, add);
            ed.toast(format!("{} {n}", tr("Selected:", "Выбрано:")));
        }
        if let Some(i) = forget {
            if i < ed.hammer.sets.len() {
                ed.hammer.sets.remove(i);
            }
        }
        if let Some(g) = pick_group {
            ed.select_group(g);
            if let Some(at) = ed.doc.as_ref().and_then(|d| crate::selection::centre(d, &ed.selection())) {
                actions.push(Action::LookAt(at));
            }
        }
        if let Some(v) = all {
            ed.toast(format!("{} {}", tr("Selected:", "Выбрано:"), v.len()));
            ed.set_selection(v);
        }
        if let Some((s, at)) = go {
            ed.select(Some(s));
            actions.push(Action::LookAt(at));
        }
        if let Some(s) = alike {
            let n = ed.select_alike(s);
            ed.toast(format!("{} {n}", tr("Selected:", "Выбрано:")));
        }
    }
}

/// What of a file the search finds: all of it when its name or file matches, else the ones
/// whose own name or IDCode does.
fn matching<'a>(file: &str, items: &'a [Item], name: &str, q: &str) -> Vec<&'a Item> {
    if q.is_empty() || file.to_lowercase().contains(q) || name.to_lowercase().contains(q) {
        return items.iter().collect();
    }
    items.iter().filter(|i| i.name.to_lowercase().contains(q) || id_of(i.sel).to_string() == q).collect()
}

fn id_of(s: Sel) -> i64 {
    match s {
        Sel::Object(_, id) | Sel::Spline(_, id) | Sel::Attached(_, id) => id,
    }
}

/// How many things of a folder the search keeps.
fn found(f: &Folder) -> usize {
    f.count
}

fn name_of(lib: &Library, file: &str) -> String {
    lib.find(file).map(|a| a.name.clone()).unwrap_or_else(|| file.rsplit('\\').next().unwrap_or(file).to_string())
}

/// What a click in the tree asks for.
struct Picks<'a> {
    /// Select one and go there.
    go: &'a mut Option<(Sel, DVec2)>,
    /// Select every one of its kind.
    alike: &'a mut Option<Sel>,
    /// Select these (a folder's).
    all: &'a mut Option<Vec<Sel>>,
    /// Hide these, or show them if all are hidden (an eye).
    eye: &'a mut Option<Vec<Sel>>,
}

impl Folder {
    /// What the search keeps, put into `out` in its folders.
    #[cfg(test)]
    fn keep(&self, q: &str, lib: &Library, out: &mut Folder) {
        self.keep_shown(q, Show::All, lib, out);
    }

    /// What the search and the chips (all, objects, splines) keep, put into `out`.
    fn keep_shown(&self, q: &str, show: Show, lib: &Library, out: &mut Folder) {
        for f in self.folders.values() {
            f.keep_shown(q, show, lib, out);
        }
        for (file, items) in &self.files {
            for i in matching(file, items, &name_of(lib, file), q).into_iter().filter(|i| show.keeps(i.sel)) {
                out.add(file, i.clone());
            }
        }
    }

    /// Everything in it, one after another.
    fn iter(&self) -> Box<dyn Iterator<Item = Sel> + '_> {
        Box::new(self.folders.values().flat_map(|f| f.iter()).chain(self.files.values().flat_map(|v| v.iter().map(|i| i.sel))))
    }

    /// Everything in it.
    fn every(&self, out: &mut Vec<Sel>) {
        for f in self.folders.values() {
            f.every(out);
        }
        for items in self.files.values() {
            out.extend(items.iter().map(|i| i.sel));
        }
    }
}

/// How much of `sels` is hidden: none, some or all.
fn hidden_state(hidden: &HashSet<Sel>, sels: impl Iterator<Item = Sel>) -> (usize, usize) {
    if hidden.is_empty() {
        return (0, sels.count());
    }
    let mut n = 0;
    let mut h = 0;
    for s in sels {
        n += 1;
        if hidden.contains(&s) {
            h += 1;
        }
    }
    (h, n)
}

/// The eye at the front of a row: open while some of it is in sight. True: clicked.
fn eye(ui: &mut egui::Ui, (h, n): (usize, usize)) -> bool {
    let all_hidden = n > 0 && h == n;
    let (icon, color) = if all_hidden { (Icon::Hidden, pal().text_dim) } else if h > 0 { (Icon::Visible, pal().text_dim) } else { (Icon::Visible, pal().text) };
    let tip = if all_hidden { tr("Hidden: click to show it", "Скрыто: клик, чтобы показать") } else if h > 0 { tr("Partly hidden: click to hide all of it", "Скрыто частично: клик, чтобы скрыть всё") } else { tr("Click to hide it in the view (the map files are not changed)", "Клик, чтобы скрыть в виде (файлы карты не меняются)") };
    ui.add(egui::Button::new(icon.text(14.0).color(color)).frame(false).min_size(Vec2::new(18.0, 16.0))).on_hover_text(tip).clicked()
}

#[allow(clippy::too_many_arguments)]
fn show_folder(ui: &mut egui::Ui, f: &Folder, path: &str, q: &str, lib: &Library, selected: &[Sel], hidden: &HashSet<Sel>, p: &mut Picks) {
    for (name, sub) in &f.folders {
        let n = found(sub);
        if n == 0 {
            continue;
        }
        let here = format!("{path}\\{name}");
        let state = hidden_state(hidden, sub.iter());
        let id = ui.make_persistent_id(("outliner folder", &here));
        let mut cs = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, path.is_empty());
        // (a search opens every folder it finds something in; the top ones are open)
        if !q.is_empty() {
            cs.set_open(true);
        }
        let mut toggle = false;
        let mut eye_click = false;
        let mut hr = cs.show_header(ui, |ui| {
            eye_click = eye(ui, state);
            let dim = state.1 > 0 && state.0 == state.1;
            let r = ui.add(egui::Label::new(RichText::new(format!("{}  ({n})", crate::ui::fit(ui, name, 80.0))).color(if dim { pal().text_dim } else { pal().text_strong })).sense(egui::Sense::click()));
            toggle = r.clicked();
            r
        });
        if toggle {
            hr.toggle();
        }
        let (_, header, _) = hr.body(|ui| show_folder(ui, sub, &here, q, lib, selected, hidden, p));
        if eye_click {
            let mut v = Vec::new();
            sub.every(&mut v);
            *p.eye = Some(v);
        }
        header.inner.context_menu(|ui| {
            if ui.button(icons::labelled(Icon::SelectAll, tr("Select everything in it", "Выбрать всё в ней"))).clicked() {
                let mut v = Vec::new();
                sub.every(&mut v);
                *p.all = Some(v);
                ui.close();
            }
            if ui.button(icons::labelled(Icon::Hidden, tr("Hide or show it", "Скрыть или показать"))).clicked() {
                let mut v = Vec::new();
                sub.every(&mut v);
                *p.eye = Some(v);
                ui.close();
            }
        });
    }
    for (file, items) in &f.files {
        let name = name_of(lib, file);
        // (the tree shown is the search's already)
        let shown: Vec<&Item> = items.iter().collect();
        if shown.is_empty() {
            continue;
        }
        let state = hidden_state(hidden, items.iter().map(|i| i.sel));
        let dim = state.0 == state.1;
        let has_sel = items.iter().any(|i| selected.contains(&i.sel));
        let spline = file.to_lowercase().ends_with(".sli");
        let id = ui.make_persistent_id(("outliner file", file));
        let mut cs = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
        if !q.is_empty() && shown.len() <= 20 {
            cs.set_open(true);
        }
        let mut toggle = false;
        let mut eye_click = false;
        let mut hr = cs.show_header(ui, |ui| {
            eye_click = eye(ui, state);
            let c = if dim { pal().text_dim } else if has_sel { pal().accent } else { pal().text };
            ui.label((if spline { Icon::Road } else { Icon::Objects }).text(15.0).color(c));
            // (cut short: a long name would push the panel wider)
            let r = ui.add(egui::Label::new(RichText::new(format!("{}  ({})", crate::ui::fit(ui, &name, 80.0), shown.len())).color(c)).sense(egui::Sense::click()));
            toggle = r.clicked();
            r
        });
        if toggle {
            hr.toggle();
        }
        let (_, header, _) = hr.body(|ui| {
            for it in shown.iter().take(LIST) {
                let tile = match it.sel {
                    Sel::Object(k, _) | Sel::Spline(k, _) | Sel::Attached(k, _) => k,
                };
                let label = if it.name.trim().is_empty() { format!("#{}  ·  {} {},{}", id_of(it.sel), tr("tile", "тайл"), tile.0, tile.1) } else { format!("{}  ·  #{}", it.name, id_of(it.sel)) };
                let on = selected.contains(&it.sel);
                let off = hidden.contains(&it.sel);
                ui.horizontal(|ui| {
                    if eye(ui, (off as usize, 1)) {
                        *p.eye = Some(vec![it.sel]);
                    }
                    let text = if off { RichText::new(label).color(pal().text_dim) } else { RichText::new(label) };
                    if ui.selectable_label(on, text).on_hover_text(tr("Select it and go there", "Выбрать и перейти")).clicked() {
                        *p.go = Some((it.sel, it.at));
                    }
                });
            }
            if shown.len() > LIST {
                ui.label(RichText::new(format!("… {} {}", shown.len() - LIST, tr("more: narrow the search", "ещё: уточните поиск"))).small().color(pal().text_dim));
            }
        });
        if eye_click {
            *p.eye = Some(items.iter().map(|i| i.sel).collect());
        }
        header.inner.on_hover_text(file.as_str()).context_menu(|ui| {
            if ui.button(icons::labelled(Icon::SelectAll, tr("Select all of them", "Выбрать все такие"))).clicked() {
                *p.alike = items.first().map(|i| i.sel);
                ui.close();
            }
            if ui.button(icons::labelled(Icon::Focus, tr("Go to the first", "Перейти к первому"))).clicked() {
                *p.go = items.first().map(|i| (i.sel, i.at));
                ui.close();
            }
            if ui.button(icons::labelled(Icon::Hidden, tr("Hide or show all of them", "Скрыть или показать все"))).clicked() {
                *p.eye = Some(items.iter().map(|i| i.sel).collect());
                ui.close();
            }
        });
    }
}

/// A folder's arrow in the tree, turned as it opens.
fn folder_icon(ui: &mut egui::Ui, openness: f32, response: &egui::Response) {
    icons::paint(ui.painter(), if openness > 0.5 { Icon::ExpandMore } else { Icon::ChevronRight }, response.rect.center(), 16.0, pal().text_dim);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn things_go_into_their_folders_and_the_search_keeps_its_own() {
        let item = |id: i64, name: &str| Item { sel: Sel::Object((0, 0), id), at: DVec2::ZERO, name: name.into() };
        let mut root = Folder::default();
        root.add("Sceneryobjects\\Trees_MC\\Tree_1.sco", item(1, ""));
        root.add("sceneryobjects\\trees_mc\\Tree_1.sco", item(2, ""));
        root.add("Sceneryobjects\\Generic\\bus_stop.sco", item(3, "Market"));
        root.add("Splines\\road.sli", item(4, ""));
        assert_eq!(root.count, 4);
        let so = &root.folders["Sceneryobjects"];
        assert_eq!((so.count, so.folders.len(), so.folders["Trees_MC"].files.len()), (3, 2, 1));
        let lib = Library::default();
        let mut v = Folder::default();
        root.keep("market", &lib, &mut v);
        let mut sels = Vec::new();
        v.every(&mut sels);
        assert_eq!(sels, [Sel::Object((0, 0), 3)]);
        let mut v = Folder::default();
        root.keep("tree_1", &lib, &mut v);
        assert_eq!(v.count, 2);
    }
}
