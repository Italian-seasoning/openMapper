//! Choosing a spline from all the content: the catalogue's splines by their folders, searched
//! and filtered by kind, the starred and lately used ones first, each row with the
//! catalogue's rendered picture of it, and the one picked shown large (`look`). The road
//! types window has the list on its left; the spline editor's Open… shows it in a window of
//! its own.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use egui::{Align2, CornerRadius, FontId, RichText, Sense, Vec2};

use super::look::Look;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::install::Roots;
use crate::library::{Asset, Category, Kind, Library};
use crate::render::Thumb;
use crate::theme::pal;
use crate::ui::Action;

/// What the list is drawn from: the catalogue, its pictures and the user's starred and lately
/// used assets.
pub struct Shelf<'a> {
    pub lib: &'a Library,
    pub thumbs: &'a HashMap<String, Option<Thumb>>,
    /// The pictures asked for this frame (rendered a few a frame).
    pub wanted: &'a mut Vec<(String, bool)>,
    pub favourites: &'a [String],
    pub recent: &'a [String],
    pub roots: Option<&'a Roots>,
}

/// What a row was asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Clicked: shown in the preview.
    Picked(String),
    /// Double-clicked, or the right-click menu's "Edit in spline editor…".
    Chosen(String),
}

pub struct Picker {
    /// The window of its own (the spline editor's Open…).
    pub open: bool,
    search: String,
    /// The kind shown (None: every spline).
    cat: Option<Category>,
    /// Only the content folder's own (mods, imports and splines made here).
    own: bool,
    pub picked: Option<String>,
    /// The picked spline was set from outside: its folder is opened and it is scrolled to,
    /// for this many frames more (a folder opening slides open over a few).
    reveal: u8,
    pub look: Look,
}

impl Default for Picker {
    fn default() -> Self {
        Picker { open: false, search: String::new(), cat: Some(Category::Roads), own: false, picked: None, reveal: 0, look: Look::default() }
    }
}

/// A row's second line: its width, lanes and folder.
fn sub_line(a: &Asset, folder: bool) -> String {
    let mut s = format!("{:.1} m", a.half_width * 2.0);
    let (cars, foot, rail) = a.lanes;
    if cars > 0 {
        s.push_str(&format!(" · {} {cars}", tr("lanes", "полосы")));
    }
    if foot > 0 {
        s.push_str(&format!(" · {} {foot}", tr("footways", "тротуары")));
    }
    if rail > 0 {
        s.push_str(&format!(" · {} {rail}", tr("tracks", "пути")));
    }
    if folder && !a.dir.is_empty() {
        s.push_str(&format!(" · {}", a.dir));
    }
    if a.from_content {
        s.push_str(&format!(" · {}", tr("mod", "мод")));
    }
    s
}

/// The splines to list: of the kind shown, matching the search, only the own ones if asked.
pub(crate) fn listed<'a>(lib: &'a Library, cat: Option<Category>, search: &str, own: bool) -> Vec<&'a Asset> {
    lib.filter(Kind::Spline, cat, search).filter(|a| !own || a.from_content).collect()
}

impl Picker {
    /// Show `rel` picked (and its folder found when the list is drawn).
    pub fn pick(&mut self, rel: &str) {
        if !self.picked.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(rel)) {
            self.picked = Some(rel.to_string());
            self.reveal = 4;
        }
    }

    /// The filters and the list, `height` pixels high.
    pub fn list(&mut self, ui: &mut egui::Ui, shelf: &mut Shelf, actions: &mut Vec<Action>, height: f32) -> Option<Event> {
        if self.look.roots.is_none() {
            self.look.roots = shelf.roots.cloned();
        }
        let mut event = None;
        ui.horizontal(|ui| {
            ui.label(Icon::Search.text(15.0));
            let w = (ui.available_width() - 28.0).max(60.0);
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(tr("Search by name or folder", "Поиск по имени или папке")).desired_width(w)).on_hover_text(tr("Letters of the spline's name or of its folder", "Буквы имени сплайна или его папки"));
            if !self.search.is_empty() && icons::small(ui, Icon::Close, tr("Clear the search", "Очистить поиск")).clicked() {
                self.search.clear();
            }
        });
        ui.horizontal(|ui| {
            let shown = self.cat.map(|c| c.label()).unwrap_or(tr("Every spline", "Все сплайны"));
            egui::ComboBox::from_id_salt("spline pick kind")
                .width(180.0)
                .selected_text(icons::labelled(self.cat.map(|c| c.icon()).unwrap_or(Icon::Layers), shown))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.cat, None, icons::labelled(Icon::Layers, tr("Every spline", "Все сплайны")));
                    for c in Category::SPLINES {
                        let n = shelf.lib.count(Kind::Spline, c);
                        if n > 0 {
                            ui.selectable_value(&mut self.cat, Some(c), icons::labelled(c.icon(), &format!("{}  ({n})", c.label())));
                        }
                    }
                })
                .response
                .on_hover_text(tr("Which splines to list: roads, tracks, footpaths, fences or every one", "Какие сплайны показывать: дороги, рельсы, тротуары, заборы или все"));
            ui.toggle_value(&mut self.own, icons::labelled(Icon::Folder, tr("Mine", "Мои"))).on_hover_text(tr("Only the content folder's own splines: mods, imports and those made in the spline editor", "Только сплайны папки контента: моды, импорт и сделанные в редакторе сплайнов"));
        });
        let mut items = listed(shelf.lib, self.cat, &self.search, self.own);
        // (a spline picked from outside is shown whatever the filters were)
        if let (true, Some(p)) = (self.reveal > 0, self.picked.as_deref()) {
            if shelf.lib.find(p).is_some() && !items.iter().any(|a| a.rel.eq_ignore_ascii_case(p)) {
                (self.cat, self.own) = (None, false);
                self.search.clear();
                items = listed(shelf.lib, self.cat, &self.search, self.own);
            }
        }
        let searching = !self.search.trim().is_empty();
        let count = format!("{} {}", items.len(), tr("splines", "сплайнов"));
        ui.label(RichText::new(if shelf.lib.scanning { format!("{count} · {}", tr("more as OMSI 2 is read…", "ещё будут, пока читается OMSI 2…")) } else { count }).small().color(pal().text_dim));
        let picked = self.picked.clone();
        let (shelf_favourites, shelf_recent) = (shelf.favourites.to_vec(), shelf.recent.to_vec());
        let (shelf_lib, scanning) = (shelf.lib, shelf.lib.scanning);
        let reveal = self.reveal > 0;
        // (counted down once the catalogue has it: the scan may not have reached it yet)
        if self.picked.as_deref().is_none_or(|p| shelf.lib.find(p).is_some()) {
            self.reveal = self.reveal.saturating_sub(1);
        }
        let mut row = |ui: &mut egui::Ui, a: &Asset, i: usize, folder: bool| {
            if let Some(e) = row(ui, a, i, folder, picked.as_deref(), reveal, shelf, actions) {
                event = Some(e);
            }
        };
        egui::ScrollArea::vertical().id_salt("spline pick list").max_height(height.max(120.0)).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if items.is_empty() {
                ui.label(RichText::new(if scanning { tr("Reading the content of OMSI 2…", "Читается контент OMSI 2…") } else { tr("Nothing found: try fewer letters, or every spline", "Ничего не найдено: попробуйте меньше букв или «Все сплайны»") }).color(pal().text_dim));
                return;
            }
            if searching {
                // (a search lists what it finds, wherever it lies)
                for (i, a) in items.iter().take(400).enumerate() {
                    row(ui, a, i, true);
                }
                return;
            }
            // starred and lately used ones first, among what the filters show
            for (title, icon, list) in [(tr("Favourites", "Избранное"), Icon::Star, shelf_favourites.as_slice()), (tr("Recently used", "Недавние"), Icon::History, shelf_recent.as_slice())] {
                let these: Vec<&Asset> = list.iter().filter_map(|r| items.iter().find(|a| a.rel.eq_ignore_ascii_case(r)).copied()).take(12).collect();
                if these.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new(icons::labelled(icon, &format!("{title}   ({})", these.len()))).id_salt(("spline pick pinned", title)).default_open(true).show(ui, |ui| {
                    for (i, a) in these.iter().enumerate() {
                        row(ui, a, i, true);
                    }
                });
            }
            // the folders as they are on disk: the first level, then what lies below it
            let mut tree: BTreeMap<String, BTreeMap<String, Vec<&Asset>>> = BTreeMap::new();
            for a in &items {
                let (top, rest) = match a.dir.split_once('\\') {
                    Some((t, r)) => (t.to_string(), r.to_string()),
                    None => (if a.dir.is_empty() { tr("(not in a folder)", "(вне папок)").to_string() } else { a.dir.clone() }, String::new()),
                };
                tree.entry(top).or_default().entry(rest).or_default().push(a);
            }
            // (the picked spline's folder opens by itself when it is picked from outside)
            let picked_dir = picked.as_deref().and_then(|p| shelf_lib.find(p)).map(|a| a.dir.to_lowercase());
            let open_all = tree.len() <= 2;
            for (top, subs) in &tree {
                let n: usize = subs.values().map(|v| v.len()).sum();
                let here = |sub: &str| picked_dir.as_deref().is_some_and(|d| d == if sub.is_empty() { top.to_lowercase() } else { format!("{}\\{}", top, sub).to_lowercase() });
                let mut head = egui::CollapsingHeader::new(RichText::new(format!("{top}   ({n})")).strong()).id_salt(("spline pick dir", top)).default_open(open_all);
                if reveal && subs.keys().any(|s| here(s)) {
                    head = head.open(Some(true));
                }
                head.show(ui, |ui| {
                    for (sub, list) in subs {
                        let mut draw = |ui: &mut egui::Ui| {
                            for (i, a) in list.iter().enumerate() {
                                row(ui, a, i, false);
                            }
                        };
                        if sub.is_empty() {
                            draw(ui);
                        } else {
                            let mut h = egui::CollapsingHeader::new(format!("{sub}   ({})", list.len())).id_salt(("spline pick sub", top, sub));
                            if reveal && here(sub) {
                                h = h.open(Some(true));
                            }
                            h.show(ui, |ui| draw(ui));
                        }
                    }
                });
            }
        });
        event
    }
}

/// What the picker's own window gave.
#[derive(Debug, Clone, PartialEq)]
pub enum Opened {
    /// A spline of the catalogue, by the path a map gives it.
    Rel(String),
    /// A `.sli` chosen with the file dialog (one outside the content, say).
    File(PathBuf),
}

impl Picker {
    /// The picker in a window of its own: the list on the left, the picked spline large on
    /// the right, and Open.
    pub fn window(&mut self, ctx: &egui::Context, shelf: &mut Shelf, actions: &mut Vec<Action>) -> Option<Opened> {
        if !self.open {
            return None;
        }
        let mut open = true;
        let mut done = None;
        let screen = ctx.content_rect();
        let size = Vec2::new((screen.width() * 0.8).min(980.0), (screen.height() - 120.0).clamp(300.0, 660.0));
        egui::Window::new(icons::labelled(Icon::Open, tr("Open a spline", "Открыть сплайн")))
            .id(egui::Id::new("spline_picker"))
            .open(&mut open)
            .collapsible(false)
            .default_size(size)
            .default_pos(egui::pos2(screen.center().x - size.x * 0.5, screen.top() + 60.0))
            .show(ctx, |ui| {
                // (the list asks a little less than the room there is: asking more, the window
                // would grow every frame)
                let h = ui.available_height().max(300.0);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(380.0);
                        match self.list(ui, shelf, actions, h - 100.0) {
                            Some(Event::Picked(rel)) => self.picked = Some(rel),
                            Some(Event::Chosen(rel)) => done = Some(Opened::Rel(rel)),
                            None => {}
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        match self.picked.clone() {
                            Some(rel) => {
                                heading(ui, shelf.lib, &rel);
                                self.look.show(ui, &rel, (h - 200.0).clamp(200.0, 420.0));
                            }
                            None => {
                                ui.label(RichText::new(tr("Pick a spline on the left to see it here.", "Выберите сплайн слева, чтобы увидеть его здесь.")).color(pal().text_dim));
                            }
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let r = ui.add_enabled(self.picked.is_some(), egui::Button::new(icons::labelled(Icon::Open, tr("Open", "Открыть"))));
                            if r.on_hover_text(tr("Open the picked spline in the spline editor (a double click on it does the same)", "Открыть выбранный сплайн в редакторе сплайнов (двойной щелчок делает то же)")).clicked() {
                                done = self.picked.clone().map(Opened::Rel);
                            }
                            if ui.button(icons::labelled(Icon::Folder, tr("From a file…", "Из файла…"))).on_hover_text(tr("Choose a .sli file anywhere on the disk", "Выбрать файл .sli в любом месте на диске")).clicked() {
                                let mut d = rfd::FileDialog::new().add_filter("OMSI spline", &["sli"]);
                                if let Some(r) = shelf.roots {
                                    d = d.set_directory(r.content.join("Splines"));
                                }
                                if let Some(p) = d.pick_file() {
                                    done = Some(Opened::File(p));
                                }
                            }
                            if ui.button(icons::labelled(Icon::Close, tr("Cancel", "Отмена"))).on_hover_text(tr("Close without opening anything", "Закрыть, ничего не открывая")).clicked() {
                                self.open = false;
                            }
                        });
                    });
                });
            });
        if !open || done.is_some() {
            self.open = false;
        }
        if let Some(Opened::Rel(rel)) = &done {
            actions.push(Action::UsedAsset(rel.clone()));
        }
        done
    }
}

/// The picked spline's name and its path, over its preview.
pub(crate) fn heading(ui: &mut egui::Ui, lib: &Library, rel: &str) {
    let name = lib.find(rel).map(|a| a.name.clone()).unwrap_or_else(|| rel.rsplit('\\').next().unwrap_or(rel).to_string());
    ui.label(RichText::new(name).strong().size(15.0).color(pal().text_strong));
    crate::ui::long_label(ui, rel, egui::TextStyle::Small, pal().text_dim);
}

/// One row: the catalogue's picture, the name, the width and lanes; a click picks it, a double
/// click chooses it, the right button stars it or opens it in the spline editor.
#[allow(clippy::too_many_arguments)]
fn row(ui: &mut egui::Ui, a: &Asset, i: usize, folder: bool, picked: Option<&str>, reveal: bool, shelf: &mut Shelf, actions: &mut Vec<Action>) -> Option<Event> {
    let h = 46.0;
    let on = picked.is_some_and(|p| p.eq_ignore_ascii_case(&a.rel));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    if on && reveal {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
    if !ui.is_rect_visible(rect) {
        return None;
    }
    ui.painter().rect_filled(rect, CornerRadius::ZERO, pal().row_fill(on, resp.hovered(), i % 2 == 1));
    let img = egui::Rect::from_min_size(rect.min + Vec2::new(3.0, 2.0), Vec2::splat(h - 4.0));
    match shelf.thumbs.get(&a.rel.to_lowercase()) {
        Some(Some(t)) => {
            egui::Image::new((t.id, img.size())).paint_at(ui, img);
        }
        Some(None) => icons::paint(ui.painter(), a.category.icon(), img.center(), 20.0, pal().text_off),
        None => {
            shelf.wanted.push((a.rel.clone(), true));
            ui.painter().rect_filled(img.shrink(11.0), CornerRadius::same(2), pal().thumb);
        }
    }
    let starred = shelf.favourites.iter().any(|f| f.eq_ignore_ascii_case(&a.rel));
    let text_w = rect.width() - h - 10.0 - if starred { 18.0 } else { 0.0 };
    let clip = egui::Rect::from_min_size(rect.min + Vec2::new(h + 4.0, 0.0), Vec2::new(text_w.max(10.0), h));
    let p = ui.painter_at(clip);
    p.text(rect.min + Vec2::new(h + 6.0, 13.0), Align2::LEFT_CENTER, &a.name, FontId::proportional(13.0), pal().row_text(on));
    p.text(rect.min + Vec2::new(h + 6.0, 31.0), Align2::LEFT_CENTER, sub_line(a, folder), FontId::proportional(11.0), pal().text_dim);
    if starred {
        icons::paint(ui.painter(), Icon::Star, rect.right_center() - Vec2::new(12.0, 0.0), 14.0, pal().accent);
    }
    let mut event = None;
    let resp = resp.on_hover_text(format!("{}\n{}", a.rel, tr("Click: show it · double-click: open it · right-click: more", "Щелчок: показать · двойной щелчок: открыть · правый щелчок: ещё")));
    resp.context_menu(|ui| {
        if ui.button(icons::labelled(Icon::Profile, tr("Edit in spline editor…", "Править в редакторе сплайнов…"))).on_hover_text(tr("Open this spline's .sli in the spline editor", "Открыть .sli этого сплайна в редакторе сплайнов")).clicked() {
            event = Some(Event::Chosen(a.rel.clone()));
            ui.close();
        }
        let text = if starred { tr("Remove from favourites", "Убрать из избранного") } else { tr("Add to favourites", "Добавить в избранное") };
        if ui.button(icons::labelled(Icon::Star, text)).on_hover_text(tr("Starred splines are listed first", "Избранные сплайны показываются первыми")).clicked() {
            actions.push(Action::ToggleFavourite(a.rel.clone()));
            ui.close();
        }
    });
    if resp.double_clicked() {
        event = Some(Event::Chosen(a.rel.clone()));
    } else if resp.clicked() {
        event = Some(Event::Picked(a.rel.clone()));
    }
    event
}


#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> Library {
        let mut lib = crate::library::roads_for_tests(&[("Splines\\Strassen\\a.sli", 4.0), ("Splines\\Strassen\\b.sli", 6.0), ("Splines\\mine\\c.sli", 3.0), ("Splines\\Rails\\t.sli", 1.5)]);
        for a in &mut lib.assets {
            a.haystack = a.rel.to_lowercase();
            a.dir = a.rel.split('\\').nth(1).unwrap_or_default().to_string();
            a.from_content = a.rel.contains("mine");
            if a.rel.contains("Rails") {
                a.category = Category::Tracks;
            }
        }
        lib
    }

    #[test]
    fn the_list_filters_by_kind_search_and_own() {
        let lib = lib();
        let rels = |v: Vec<&Asset>| v.iter().map(|a| a.rel.clone()).collect::<Vec<_>>();
        assert_eq!(listed(&lib, Some(Category::Roads), "", false).len(), 3);
        assert_eq!(listed(&lib, None, "", false).len(), 4);
        assert_eq!(rels(listed(&lib, None, "strassen b", false)), vec!["Splines\\Strassen\\b.sli"]);
        assert_eq!(rels(listed(&lib, None, "", true)), vec!["Splines\\mine\\c.sli"]);
        assert_eq!(rels(listed(&lib, Some(Category::Tracks), "", false)), vec!["Splines\\Rails\\t.sli"]);
        let a = &lib.assets[1];
        assert!(sub_line(a, true).starts_with("12.0 m") && sub_line(a, true).contains("Strassen"));
    }

    /// A spline picked from outside (the road type built with, the file open in the editor)
    /// is shown even when the filters would hide it, and its row asks for its picture.
    #[test]
    fn a_spline_picked_from_outside_is_shown_whatever_the_filters() {
        let lib = lib();
        let mut p = Picker { search: "strassen".into(), ..Default::default() };
        p.pick("Splines\\Rails\\t.sli");
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::icons::fonts());
        let thumbs = HashMap::new();
        let mut wanted = Vec::new();
        let mut actions = Vec::new();
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 900.0))), ..Default::default() };
        let _ = ctx.run_ui(input, |ui| {
            let mut shelf = Shelf { lib: &lib, thumbs: &thumbs, wanted: &mut wanted, favourites: &[], recent: &[], roots: None };
            p.list(ui, &mut shelf, &mut actions, 600.0);
        });
        assert_eq!((p.cat, p.own, p.search.as_str()), (None, false, ""));
        assert!(p.reveal < 4);
        assert!(wanted.iter().any(|(r, spline)| r == "Splines\\Rails\\t.sli" && *spline), "{wanted:?}");
        // the same one picked again is not revealed again (the user's filters stay)
        (p.cat, p.reveal) = (Some(Category::Roads), 0);
        p.pick("splines\\rails\\t.sli");
        assert_eq!(p.reveal, 0);
    }
}
