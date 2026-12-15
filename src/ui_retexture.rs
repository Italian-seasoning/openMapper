//! The Textures window: an object's looks (the original and its texture variants,
//! `crate::retexture`) side by side, one click to put a look on the selected objects or on
//! every one of their kind; and its pictures, each changed in place: another picture put in
//! (picked or dropped onto the window), its colours turned, lightened or tinted, mirrored.
//! A change is saved as a new look or into the look shown; nothing of the original is touched.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use egui::{Color32, RichText, Vec2};
use serde::{Deserialize, Serialize};

use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::retexture::{self, Picture, TexEdit};
use crate::theme::pal;
use crate::ui::Action;

/// The size of the pictures worked on live (the saved one is made at full size).
const LIVE: u32 = 384;
const THUMB: f32 = 64.0;

/// What the window was opened on, worked out by the app (it has the models).
pub struct Opening {
    /// The look shown: the original or one of its variants (as the map names it).
    pub rel: String,
    /// The original (as the map names it) and its `.sco` on disk.
    pub base_rel: String,
    pub base_sco: PathBuf,
    /// The textures of the look shown and of the original, as found for each.
    pub textures: Vec<PathBuf>,
    pub base_textures: Vec<PathBuf>,
}

/// One picture of the object.
struct Row {
    /// Its file name as the model asks for it.
    name: String,
    /// The original's picture (edits start from it).
    original: PathBuf,
    edit: TexEdit,
    /// Read at preview size: the original and the picture put in its place.
    small: Option<Picture>,
    other_small: Option<Picture>,
    /// The result shown, and for which edit.
    shown: Option<egui::TextureHandle>,
    shown_for: Option<TexEdit>,
    /// The original, shown beside the result.
    before: Option<egui::TextureHandle>,
    /// Changed since the look was opened.
    dirty: bool,
}

/// The edits of a look kept beside it, so a look opens again with its sliders where they were.
#[derive(Serialize, Deserialize, Default)]
struct LookFile {
    /// Texture file name (lower case) → its edit.
    edits: HashMap<String, SavedEdit>,
}

#[derive(Serialize, Deserialize, Clone)]
struct SavedEdit {
    replace: Option<String>,
    hue: f32,
    saturation: f32,
    brightness: f32,
    contrast: f32,
    tint: [u8; 3],
    tint_amount: f32,
    flip_x: bool,
    flip_y: bool,
}

impl SavedEdit {
    fn of(e: &TexEdit, dir: &Path) -> SavedEdit {
        // (the picture put in is kept in the look's own folder, by name)
        let replace = e.replace.as_ref().map(|p| p.strip_prefix(dir).map(|r| r.to_string_lossy().to_string()).unwrap_or_else(|_| p.to_string_lossy().to_string()));
        SavedEdit { replace, hue: e.hue, saturation: e.saturation, brightness: e.brightness, contrast: e.contrast, tint: e.tint, tint_amount: e.tint_amount, flip_x: e.flip_x, flip_y: e.flip_y }
    }

    fn edit(&self, dir: &Path) -> TexEdit {
        TexEdit { replace: self.replace.as_ref().map(|r| dir.join(r)), hue: self.hue, saturation: self.saturation, brightness: self.brightness, contrast: self.contrast, tint: self.tint, tint_amount: self.tint_amount, flip_x: self.flip_x, flip_y: self.flip_y }
    }
}

const LOOK_FILE: &str = "look.json";

#[derive(Default)]
pub struct RetextureWindow {
    pub open: bool,
    rel: String,
    base_rel: String,
    base_sco: PathBuf,
    /// The variants of the original: (name, `.sco`).
    looks: Vec<(String, PathBuf)>,
    rows: Vec<Row>,
    chosen: usize,
    /// A click on a look puts it on every object of the selected ones' kind (else on the
    /// selected ones only).
    all_of_kind: bool,
    new_name: String,
    /// A look's picture in the strip, by file (with the time it was written).
    thumbs: HashMap<PathBuf, (Option<std::time::SystemTime>, Option<egui::TextureHandle>)>,
    error: Option<String>,
    confirm_delete: bool,
    /// Pictures dropped onto the program while the window is open.
    dropped: Vec<PathBuf>,
}

impl RetextureWindow {
    pub fn open_with(&mut self, o: Opening) {
        self.open = true;
        self.error = None;
        self.confirm_delete = false;
        self.looks = retexture::list_variants(&o.base_sco);
        self.new_name = retexture::free_name(&o.base_sco);
        let look_dir = self.look_dir_of(&o.rel, &o.base_sco);
        let saved: LookFile = look_dir.as_ref().and_then(|d| std::fs::read_to_string(d.join(LOOK_FILE)).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        // (the look's pictures matched with the original's by file name: a variant's own ones
        // are edits of the original's)
        let mut rows = Vec::new();
        for t in &o.textures {
            let name = t.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let stem = t.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            let original = o.base_textures.iter().find(|b| b.file_stem().map(|s| s.to_string_lossy().to_lowercase()) == Some(stem.clone())).cloned().unwrap_or_else(|| t.clone());
            let edit = look_dir.as_ref().and_then(|d| saved.edits.get(&stem).map(|s| s.edit(d))).unwrap_or_default();
            let shown_name = original.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(name);
            rows.push(Row { name: shown_name, original, edit, small: None, other_small: None, shown: None, shown_for: None, before: None, dirty: false });
        }
        self.rows = rows;
        if self.chosen >= self.rows.len() || o.base_rel != self.base_rel {
            self.chosen = 0;
        }
        self.rel = o.rel;
        self.base_rel = o.base_rel;
        self.base_sco = o.base_sco;
    }

    /// A picture dropped onto the program: it goes into the texture chosen.
    pub fn drop_file(&mut self, p: PathBuf) {
        self.dropped.push(p);
    }

    /// The folder of the look `rel`, if it is a variant.
    fn look_dir_of(&self, rel: &str, base_sco: &Path) -> Option<PathBuf> {
        retexture::base_rel(rel)?;
        let name = rel.split('\\').rev().nth(1)?;
        Some(base_sco.parent()?.join(retexture::VARIANTS).join(name))
    }

    fn is_variant(&self) -> bool {
        retexture::base_rel(&self.rel).is_some()
    }

    fn look_name(&self) -> String {
        if self.is_variant() { self.rel.split('\\').rev().nth(1).unwrap_or("").to_string() } else { tr("Original", "Оригинал").to_string() }
    }

    pub fn window(&mut self, ctx: &egui::Context, ed: &Editor, actions: &mut Vec<Action>) {
        if !self.open {
            return;
        }
        // (a picture dropped onto the window goes into the texture chosen)
        let dropped: Vec<PathBuf> = std::mem::take(&mut self.dropped);
        let mut open = self.open;
        let title = icons::labelled(Icon::Texture, tr("Textures", "Текстуры"));
        egui::Window::new(title).id(egui::Id::new("retexture window")).open(&mut open).resizable(true).default_width(620.0).show(ctx, |ui| {
            let sel_files = selected_files(ed);
            let n_sel = sel_files.len();
            let n_kind: usize = count_of_kinds(ed, &sel_files);
            let name = self.base_rel.rsplit('\\').next().unwrap_or("").to_string();
            ui.horizontal(|ui| {
                ui.label(RichText::new(&name).strong().color(pal().text_strong));
                ui.label(RichText::new(format!("·  {} {}", tr("look:", "образ:"), self.look_name())).color(pal().accent));
            });
            // the looks: a click puts one on
            ui.label(RichText::new(tr("Looks — click one to put it on", "Образы — щёлкните, чтобы надеть")).small().color(pal().text_dim));
            let mut put: Option<String> = None;
            egui::ScrollArea::horizontal().id_salt("looks").max_height(THUMB + 34.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let base_first = self.rows.first().map(|r| r.original.clone());
                    if self.look_tile(ui, ctx, tr("Original", "Оригинал"), base_first.as_deref(), !self.is_variant()).clicked() {
                        put = Some(self.base_rel.clone());
                    }
                    for (vname, sco) in self.looks.clone() {
                        let pic = first_own_texture(&sco).or_else(|| self.rows.first().map(|r| r.original.clone()));
                        let rel = retexture::variant_rel(&self.base_rel, &vname);
                        if self.look_tile(ui, ctx, &vname, pic.as_deref(), rel.eq_ignore_ascii_case(&self.rel)).clicked() {
                            put = Some(rel);
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("Put on:", "Надеть на:")).small());
                if ui.radio(!self.all_of_kind, format!("{} ({n_sel})", tr("the selected", "выделенные"))).clicked() {
                    self.all_of_kind = false;
                }
                if ui.radio(self.all_of_kind, format!("{} ({n_kind})", tr("all of this kind on the map", "все такие на карте"))).on_hover_text(tr("Every object on the map of the same file as the selected ones", "Все объекты на карте того же файла, что и выделенные")).clicked() {
                    self.all_of_kind = true;
                }
            });
            if let Some(rel) = put {
                if n_sel == 0 {
                    self.error = Some(tr("Select the objects to put the look on first", "Сначала выделите объекты, на которые надеть образ").into());
                } else {
                    actions.push(Action::PutLook { rel: rel.clone(), all: self.all_of_kind });
                    actions.push(Action::Retexture(Some(rel)));
                }
            }
            ui.separator();
            if self.rows.is_empty() {
                ui.label(tr("This object has no textures to change.", "У этого объекта нет текстур, которые можно поменять."));
                return;
            }
            // the pictures: chosen on the left, changed on the right
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(150.0);
                    egui::ScrollArea::vertical().id_salt("retex rows").max_height(330.0).show(ui, |ui| {
                        for i in 0..self.rows.len() {
                            self.ensure_preview(ctx, i);
                            let r = &self.rows[i];
                            let on = i == self.chosen;
                            let resp = ui.horizontal(|ui| {
                                if let Some(t) = &r.shown {
                                    ui.add(egui::Image::new((t.id(), Vec2::splat(36.0))));
                                }
                                let mut text = RichText::new(crate::ui::fit(ui, &r.name, 90.0));
                                if !r.edit.is_identity() {
                                    text = text.color(pal().accent);
                                }
                                ui.selectable_label(on, text)
                            });
                            if resp.inner.on_hover_text(r.original.display().to_string()).clicked() {
                                self.chosen = i;
                            }
                        }
                    });
                });
                ui.separator();
                ui.vertical(|ui| self.editor(ui, ctx, &dropped));
            });
            if let Some(e) = &self.error {
                ui.colored_label(pal().error, e);
            }
            ui.separator();
            self.saving(ui, n_sel, actions);
        });
        self.open = open;
    }

    /// A look in the strip: its picture and name.
    fn look_tile(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, name: &str, pic: Option<&Path>, on: bool) -> egui::Response {
        let tex = pic.and_then(|p| self.thumb(ctx, p));
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(THUMB + 8.0, THUMB + 26.0), egui::Sense::click());
        let p = ui.painter();
        let bg = if on { pal().accent.gamma_multiply(0.35) } else if resp.hovered() { pal().text_dim.gamma_multiply(0.2) } else { Color32::TRANSPARENT };
        p.rect_filled(rect, 6.0, bg);
        if on {
            p.rect_stroke(rect, 6.0, egui::Stroke::new(1.5, pal().accent), egui::StrokeKind::Inside);
        }
        let img = egui::Rect::from_min_size(rect.min + Vec2::new(4.0, 4.0), Vec2::splat(THUMB));
        if let Some(t) = tex {
            p.image(t, img, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        } else {
            icons::paint(p, Icon::Image, img.center(), 28.0, pal().text_dim);
        }
        let font = egui::FontId::proportional(11.0);
        let label: String = if name.chars().count() > 11 { format!("{}…", name.chars().take(10).collect::<String>()) } else { name.to_string() };
        p.text(egui::pos2(rect.center().x, rect.max.y - 11.0), egui::Align2::CENTER_CENTER, label, font, if on { pal().text_strong } else { pal().text });
        resp.on_hover_text(name)
    }

    fn thumb(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureId> {
        let when = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        let e = self.thumbs.get(path);
        if e.map(|(w, _)| *w != when).unwrap_or(true) {
            let h = Picture::read(path).ok().map(|p| {
                let s = p.shrunk(THUMB as u32 * 2);
                ctx.load_texture(format!("look {}", path.display()), egui::ColorImage::from_rgba_unmultiplied([s.width as usize, s.height as usize], &s.rgba), egui::TextureOptions::LINEAR)
            });
            self.thumbs.insert(path.to_path_buf(), (when, h));
        }
        self.thumbs.get(path).and_then(|(_, h)| h.as_ref().map(|h| h.id()))
    }

    /// Read the row's pictures at preview size and show the result as its edit says.
    fn ensure_preview(&mut self, ctx: &egui::Context, i: usize) {
        let Some(r) = self.rows.get_mut(i) else { return };
        if r.small.is_none() {
            match Picture::read(&r.original) {
                Ok(p) => {
                    let s = p.shrunk(LIVE);
                    r.before = Some(ctx.load_texture(format!("retex before {}", r.original.display()), egui::ColorImage::from_rgba_unmultiplied([s.width as usize, s.height as usize], &s.rgba), egui::TextureOptions::LINEAR));
                    r.small = Some(s);
                }
                Err(e) => {
                    self.error = Some(e.to_string());
                    return;
                }
            }
        }
        let want_other = r.edit.replace.clone();
        if want_other.is_some() && r.other_small.is_none() {
            r.other_small = want_other.as_deref().and_then(|p| Picture::read(p).ok()).map(|p| p.shrunk(LIVE));
        }
        if r.shown_for.as_ref() != Some(&r.edit) {
            if let Some(s) = &r.small {
                let out = retexture::apply(s, r.other_small.as_ref().filter(|_| r.edit.replace.is_some()), &r.edit);
                r.shown = Some(ctx.load_texture(format!("retex {}", r.original.display()), egui::ColorImage::from_rgba_unmultiplied([out.width as usize, out.height as usize], &out.rgba), egui::TextureOptions::LINEAR));
                r.shown_for = Some(r.edit.clone());
            }
        }
    }

    /// The chosen picture: before and after, and what changes it.
    fn editor(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, dropped: &[PathBuf]) {
        let i = self.chosen.min(self.rows.len() - 1);
        self.ensure_preview(ctx, i);
        if let Some(p) = dropped.iter().find(|p| is_picture(p)) {
            self.put_picture(i, p.clone());
        }
        let r = &mut self.rows[i];
        ui.horizontal(|ui| {
            for (t, label) in [(&r.before, tr("Before", "До")), (&r.shown, tr("After", "После"))] {
                ui.vertical(|ui| {
                    if let Some(t) = t {
                        let s = t.size_vec2();
                        let k = 190.0 / s.x.max(s.y).max(1.0);
                        ui.add(egui::Image::new((t.id(), s * k)));
                    }
                    ui.label(RichText::new(label).small().color(pal().text_dim));
                });
            }
        });
        let before = r.edit.clone();
        let mut pick = false;
        ui.horizontal(|ui| {
            if ui.button(icons::labelled(Icon::Open, tr("Another picture…", "Другая картинка…"))).on_hover_text(tr("Put a picture of your own in its place (or drop one onto this window): it is made the original's size", "Поставить свою картинку вместо этой (или перетащите файл на это окно): она подгоняется под размер оригинала")).clicked() {
                pick = true;
            }
            if r.edit.replace.is_some() && ui.small_button(icons::labelled(Icon::Close, tr("Own picture off", "Убрать свою"))).clicked() {
                r.edit.replace = None;
                r.other_small = None;
            }
        });
        egui::Grid::new("retex sliders").num_columns(2).spacing(Vec2::new(8.0, 4.0)).show(ui, |ui| {
            let e = &mut r.edit;
            ui.label(tr("Hue", "Оттенок"));
            ui.add(egui::Slider::new(&mut e.hue, -180.0..=180.0).suffix("°"));
            ui.end_row();
            ui.label(tr("Saturation", "Насыщенность"));
            ui.add(egui::Slider::new(&mut e.saturation, 0.0..=2.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
            ui.end_row();
            ui.label(tr("Brightness", "Яркость"));
            ui.add(egui::Slider::new(&mut e.brightness, -1.0..=1.0));
            ui.end_row();
            ui.label(tr("Contrast", "Контраст"));
            ui.add(egui::Slider::new(&mut e.contrast, 0.0..=2.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
            ui.end_row();
            ui.label(tr("Colour", "Цвет")).on_hover_text(tr("Laid over the picture, its light and dark kept: a white sign takes the colour, its black letters stay black", "Накладывается на картинку с сохранением светлого и тёмного: белая табличка окрашивается, чёрные буквы остаются чёрными"));
            ui.horizontal(|ui| {
                ui.color_edit_button_srgb(&mut e.tint);
                ui.add(egui::Slider::new(&mut e.tint_amount, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0)));
            });
            ui.end_row();
            ui.label(tr("Mirror", "Отразить"));
            ui.horizontal(|ui| {
                ui.toggle_value(&mut e.flip_x, icons::labelled(Icon::Flip, tr("left–right", "слева-направо")));
                ui.toggle_value(&mut e.flip_y, icons::labelled(Icon::SwapVert, tr("up–down", "сверху-вниз")));
            });
            ui.end_row();
        });
        if ui.small_button(icons::labelled(Icon::Restart, tr("As the original", "Как в оригинале"))).clicked() {
            r.edit = TexEdit::default();
            r.other_small = None;
        }
        if r.edit != before {
            r.dirty = true;
        }
        if pick {
            if let Some(f) = rfd::FileDialog::new().add_filter(tr("Pictures", "Картинки"), &["png", "jpg", "jpeg", "bmp", "tga", "dds", "tif", "tiff", "webp"]).pick_file() {
                self.put_picture(i, f);
            }
        }
    }

    fn put_picture(&mut self, i: usize, p: PathBuf) {
        if let Some(r) = self.rows.get_mut(i) {
            r.edit.replace = Some(p);
            r.other_small = None;
            r.dirty = true;
        }
    }

    /// Save as a new look, into the look shown, or delete it.
    fn saving(&mut self, ui: &mut egui::Ui, n_sel: usize, actions: &mut Vec<Action>) {
        let changed = self.rows.iter().any(|r| r.dirty);
        ui.horizontal(|ui| {
            ui.label(tr("New look:", "Новый образ:"));
            ui.add(egui::TextEdit::singleline(&mut self.new_name).desired_width(140.0));
            let tip = tr("The pictures as changed here saved as a look of their own (the original is not touched) and put on the objects chosen above", "Картинки с этими изменениями сохраняются отдельным образом (оригинал не трогается) и надеваются на выбранные выше объекты");
            if ui.add_enabled(self.rows.iter().any(|r| !r.edit.is_identity()), egui::Button::new(icons::labelled(Icon::AddBox, tr("Save as new look", "Сохранить как новый образ")))).on_hover_text(tip).clicked() {
                let name = retexture::clean_name(&self.new_name);
                if self.looks.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                    self.error = Some(tr("A look of that name is there already", "Образ с таким именем уже есть").into());
                } else {
                    match self.write(&name) {
                        Ok(files) => {
                            let rel = retexture::variant_rel(&self.base_rel, &name);
                            actions.push(Action::LookWritten { rel: rel.clone(), files, toast: format!("{} «{name}»", tr("Look saved:", "Образ сохранён:")) });
                            if n_sel > 0 {
                                actions.push(Action::PutLook { rel: rel.clone(), all: self.all_of_kind });
                            }
                            actions.push(Action::Retexture(Some(rel)));
                        }
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
            }
        });
        if self.is_variant() {
            let name = self.look_name();
            ui.horizontal(|ui| {
                let tip = tr("Every object wearing this look changes with it", "Меняются все объекты с этим образом");
                if ui.add_enabled(changed, egui::Button::new(icons::labelled(Icon::Save, &format!("{} «{name}»", tr("Save into", "Сохранить в"))))).on_hover_text(tip).clicked() {
                    match self.write(&name) {
                        Ok(files) => {
                            actions.push(Action::LookWritten { rel: self.rel.clone(), files, toast: format!("{} «{name}»", tr("Look saved:", "Образ сохранён:")) });
                            for r in &mut self.rows {
                                r.dirty = false;
                            }
                        }
                        Err(e) => self.error = Some(e.to_string()),
                    }
                }
                if !self.confirm_delete {
                    if ui.button(icons::labelled(Icon::Delete, tr("Delete look", "Удалить образ"))).on_hover_text(tr("The objects wearing it go back to the original", "Объекты с ним возвращаются к оригиналу")).clicked() {
                        self.confirm_delete = true;
                    }
                } else {
                    ui.label(RichText::new(tr("Delete its files?", "Удалить его файлы?")).color(pal().warn));
                    if ui.button(tr("Delete", "Удалить")).clicked() {
                        actions.push(Action::DeleteLook { rel: self.rel.clone(), base_rel: self.base_rel.clone() });
                        actions.push(Action::Retexture(Some(self.base_rel.clone())));
                        self.confirm_delete = false;
                    }
                    if ui.button(tr("Cancel", "Отмена")).clicked() {
                        self.confirm_delete = false;
                    }
                }
            });
        } else if changed {
            ui.label(RichText::new(tr("The original stays as it is: changes are saved as a look of its own.", "Оригинал остаётся как есть: изменения сохраняются отдельным образом.")).small().color(pal().text_dim));
        }
    }

    /// The look `name` written: its `.sco`, its changed pictures at full size, its edits.
    fn write(&mut self, name: &str) -> anyhow::Result<Vec<PathBuf>> {
        let sco = retexture::write_variant(&self.base_sco, name)?;
        let dir = sco.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut files = vec![sco.clone()];
        let mut look = LookFile::default();
        for r in &mut self.rows {
            let stem = r.original.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            if r.edit.is_identity() {
                retexture::reset_texture(&sco, &r.original)?;
                files.push(dir.join("texture").join(format!("{stem}.dds")));
                continue;
            }
            // (a picture put in is copied into the look: the look keeps working if it moves)
            if let Some(src) = r.edit.replace.clone() {
                if !src.starts_with(&dir) {
                    let keep = dir.join("source");
                    std::fs::create_dir_all(&keep)?;
                    let to = keep.join(src.file_name().unwrap_or_default());
                    std::fs::copy(&src, &to)?;
                    r.edit.replace = Some(to);
                }
            }
            let base = Picture::read(&r.original)?;
            let other = r.edit.replace.as_deref().map(Picture::read).transpose()?;
            let out = retexture::apply(&base, other.as_ref(), &r.edit);
            files.push(retexture::write_texture(&sco, &r.original, &out)?);
            look.edits.insert(stem, SavedEdit::of(&r.edit, &dir));
        }
        std::fs::write(dir.join(LOOK_FILE), serde_json::to_string_pretty(&look)?)?;
        self.looks = retexture::list_variants(&self.base_sco);
        self.new_name = retexture::free_name(&self.base_sco);
        self.error = None;
        Ok(files)
    }
}

fn is_picture(p: &Path) -> bool {
    p.extension().map(|e| ["png", "jpg", "jpeg", "bmp", "tga", "dds", "tif", "tiff", "webp"].iter().any(|x| e.eq_ignore_ascii_case(x))).unwrap_or(false)
}

/// A look's first picture of its own (its strip picture).
fn first_own_texture(sco: &Path) -> Option<PathBuf> {
    let dir = sco.parent()?.join("texture");
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| is_picture(p)).collect();
    v.sort();
    v.into_iter().next()
}

/// The files of the selected objects (one entry per object).
fn selected_files(ed: &Editor) -> Vec<String> {
    let Some(doc) = ed.doc.as_ref() else { return Vec::new() };
    ed.selection()
        .into_iter()
        .filter_map(|s| match s {
            crate::doc::Sel::Object(k, id) => crate::selection::any_object(doc, k, id).map(|o| o.file.clone()),
            _ => None,
        })
        .collect()
}

/// How many objects on the map are of the files given.
fn count_of_kinds(ed: &Editor, files: &[String]) -> usize {
    let Some(doc) = ed.doc.as_ref() else { return 0 };
    if files.is_empty() {
        return 0;
    }
    let mut kinds: Vec<String> = files.iter().map(|f| f.to_lowercase()).collect();
    kinds.sort();
    kinds.dedup();
    doc.tiles.values().map(|t| t.tile.objects.iter().chain(&t.tile.attach_objects).filter(|o| kinds.binary_search(&o.file.to_lowercase()).is_ok()).count()).sum()
}
