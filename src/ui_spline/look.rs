//! A spline shown before it is chosen: a stretch of it in 3D with its own textures (turned
//! with a drag), its cross-section with the lanes, and what it is: width, lanes, textures.
//! Read from the `.sli` itself and drawn by egui, so it needs no map and no GPU picture and
//! is as large as the room it is given (the catalogue's rendered pictures are 112 px).

use std::path::PathBuf;
use std::time::SystemTime;

use egui::{Align2, FontId, Pos2, RichText, Sense, Stroke, Vec2};

use super::files::Files;
use super::view3d::{self, Cam3, Eye};
use super::Season;
use crate::i18n::tr;
use crate::install::Roots;
use crate::sli::{edit, Sli};
use crate::theme::pal;
use crate::ui_tex::TexCache;

#[derive(Default)]
pub struct Look {
    /// Where splines and their textures are looked for.
    pub roots: Option<Roots>,
    /// The spline shown, as a map names it; its file, when it was written, and what it holds.
    rel: String,
    path: Option<PathBuf>,
    stamp: Option<SystemTime>,
    doc: Option<Sli>,
    files: Files,
    pics: TexCache,
    /// How far the 3D view is turned from where it starts.
    turn: f32,
}

/// What a spline's lanes are: cars along, against and both ways, footways, rails.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Lanes {
    pub along: usize,
    pub against: usize,
    pub both: usize,
    pub foot: usize,
    pub rail: usize,
}

pub(crate) fn lanes(doc: &Sli) -> Lanes {
    let mut l = Lanes::default();
    for p in &doc.paths {
        match (p.kind, p.dir) {
            (1, _) => l.foot += 1,
            (2, _) => l.rail += 1,
            (_, 0) => l.along += 1,
            (_, 1) => l.against += 1,
            _ => l.both += 1,
        }
    }
    l
}

/// The lanes said in a few words ("lanes 2 along, 1 against · footways 2"; arrows are not in
/// every font).
pub(crate) fn lanes_text(l: &Lanes) -> String {
    let mut parts = Vec::new();
    if l.along + l.against + l.both > 0 {
        let mut cars = Vec::new();
        if l.along > 0 {
            cars.push(format!("{} {}", l.along, tr("along", "по ходу")));
        }
        if l.against > 0 {
            cars.push(format!("{} {}", l.against, tr("against", "против")));
        }
        if l.both > 0 {
            cars.push(format!("{} {}", l.both, tr("both ways", "в обе стороны")));
        }
        parts.push(format!("{} {}", tr("lanes", "полосы"), cars.join(", ")));
    }
    if l.foot > 0 {
        parts.push(format!("{} {}", tr("footways", "тротуары"), l.foot));
    }
    if l.rail > 0 {
        parts.push(format!("{} {}", tr("tracks", "пути"), l.rail));
    }
    if parts.is_empty() {
        tr("no lanes", "без полос").to_string()
    } else {
        parts.join(" · ")
    }
}

/// How wide the drawn road is, from its leftmost corner to its rightmost (m).
pub(crate) fn width(doc: &Sli) -> Option<f64> {
    let xs: Vec<f64> = edit::all_points(doc).map(|(_, _, q)| q.x).collect();
    let lo = xs.iter().copied().fold(f64::MAX, f64::min);
    let hi = xs.iter().copied().fold(f64::MIN, f64::max);
    (hi > lo).then_some(hi - lo)
}

impl Look {
    /// Read `rel` when it is another spline than the one shown, or its file was written since.
    fn load(&mut self, rel: &str) {
        let stamp = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        // (found anew: a stock spline saved from the spline editor goes to the content folder,
        // and that copy is the one to show from then on)
        let path = self.roots.as_ref().map(|r| r.resolve(rel));
        if self.rel.eq_ignore_ascii_case(rel) && path == self.path && self.path.as_ref().map(stamp).unwrap_or(None) == self.stamp {
            return;
        }
        let same = self.rel.eq_ignore_ascii_case(rel);
        self.rel = rel.to_string();
        self.files.changed();
        self.path = path;
        self.stamp = self.path.as_ref().and_then(stamp);
        self.doc = self.path.as_ref().and_then(|p| std::fs::read(p).ok()).map(|b| Sli::from_bytes(&b));
        // (the same spline read again keeps the way it was turned)
        if !same {
            self.turn = 0.0;
        }
    }

    /// The spline `rel` shown in `width` × about `height` pixels: the road in 3D, its
    /// cross-section, then its facts.
    pub fn show(&mut self, ui: &mut egui::Ui, rel: &str, height: f32) {
        self.load(rel);
        let Some(doc) = self.doc.take() else {
            ui.label(RichText::new(tr("Could not read the spline's file", "Не удалось прочитать файл сплайна")).color(pal().text_dim));
            return;
        };
        let texs = self.pictures(ui.ctx(), &doc);
        let w = ui.available_width();
        self.road(ui, &doc, &texs, Vec2::new(w, (height * 0.7).max(80.0)));
        section(ui, &doc, Vec2::new(w, (height * 0.3).max(56.0)));
        facts(ui, &doc, &texs);
        self.doc = Some(doc);
    }

    /// Small, for a panel: the road in 3D `height` pixels high and one line of what it is.
    pub fn show_small(&mut self, ui: &mut egui::Ui, rel: &str, height: f32) {
        self.load(rel);
        let Some(doc) = self.doc.take() else {
            ui.label(RichText::new(tr("Could not read the spline's file", "Не удалось прочитать файл сплайна")).small().color(pal().text_dim));
            return;
        };
        let texs = self.pictures(ui.ctx(), &doc);
        self.road(ui, &doc, &texs, Vec2::new(ui.available_width(), height));
        let line = format!("{} · {}", width(&doc).map(|w| format!("{w:.2} m")).unwrap_or_else(|| "—".into()), lanes_text(&lanes(&doc)));
        ui.add(egui::Label::new(RichText::new(line).small().color(pal().text_dim)).wrap());
        self.doc = Some(doc);
    }

    /// The pictures of the spline's textures, found as OMSI finds them.
    fn pictures(&mut self, ctx: &egui::Context, doc: &Sli) -> Vec<Option<egui::TextureId>> {
        doc.textures.iter().map(|t| self.files.picture(&t.file, self.path.as_deref(), self.roots.as_ref(), Season::Summer).and_then(|p| self.pics.get(ctx, &p))).collect()
    }

    /// The road in 3D, a stretch of 14 m seen from the front right, turned by a drag.
    fn road(&mut self, ui: &mut egui::Ui, doc: &Sli, texs: &[Option<egui::TextureId>], size: Vec2) {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::drag());
        if resp.dragged() {
            self.turn += resp.drag_delta().x * 0.01;
        }
        let resp = resp.on_hover_text(tr("Drag to turn the road round", "Тяните, чтобы повернуть дорогу"));
        if resp.double_clicked() {
            self.turn = 0.0;
        }
        let (x0, x1, h0, h1) = edit::bounds(doc).unwrap_or((-3.0, 3.0, 0.0, 0.5));
        let mut cam = Cam3 { yaw: 0.6 + self.turn, len: 14.0, ..Default::default() };
        let w = ((x1 - x0) as f32).max(2.0);
        cam.target = view3d::world(&cam, (x0 + x1) * 0.5, (h0 + h1) * 0.5, cam.len * 0.5);
        // (as near as the road across fits the box's width and the stretch along its height,
        // whatever the box's shape)
        let (t, aspect) = ((0.85f32 * 0.5).tan(), (rect.width() / rect.height().max(1.0)).clamp(0.4, 5.0));
        cam.dist = (w * 0.62 / (t * aspect)).max(cam.len * 0.5 / t).max(4.0);
        let eye = Eye::new(&cam, rect);
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 4.0, pal().canvas);
        view3d::paint_faces(&p, doc, &eye, texs, &Default::default(), None);
        // the lanes: a line along with chevrons the way they go
        for l in &doc.paths {
            let col = super::view::path_colour(l.kind);
            let h = l.h + 0.03;
            p.add(egui::Shape::line(view3d::along(&eye, l.x, h), Stroke::new(1.5, col)));
            let ways: &[f32] = match l.dir {
                0 => &[1.0],
                1 => &[-1.0],
                _ => &[1.0, -1.0],
            };
            let mut s = 2.0;
            while s < cam.len - 1.0 {
                for d in ways {
                    let tip = eye.project(view3d::world(&cam, l.x, h, s + 0.35 * d));
                    let a = eye.project(view3d::world(&cam, l.x - 0.35, h, s - 0.25 * d));
                    let b = eye.project(view3d::world(&cam, l.x + 0.35, h, s - 0.25 * d));
                    if let (Some(t), Some(a), Some(b)) = (tip, a, b) {
                        p.line_segment([a.0, t.0], Stroke::new(1.5, col));
                        p.line_segment([b.0, t.0], Stroke::new(1.5, col));
                    }
                }
                s += 4.0;
            }
        }
        if doc.profiles.is_empty() {
            p.text(rect.center(), Align2::CENTER_CENTER, tr("Nothing drawn: a spline only the AI uses", "Ничего не видно: сплайн только для ИИ"), FontId::proportional(12.0), pal().text_dim);
        }
    }
}

/// The cross-section as one looks along the road: each texture's faces in its colour, the
/// lanes as arrows over it, the width under it.
fn section(ui: &mut egui::Ui, doc: &Sli, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    p.rect(rect, 3.0, pal().canvas, Stroke::new(1.0, pal().separator), egui::StrokeKind::Inside);
    let Some((x0, x1, h0, h1)) = edit::bounds(doc) else { return };
    let (w, h) = ((x1 - x0).max(1.0) as f32, (h1 - h0).max(0.2) as f32);
    // (heights drawn up to three times larger: a kerb of 15 cm must show on a road of 20 m)
    let k = (rect.width() - 20.0) / w;
    let kh = (k * 3.0).min((rect.height() - 34.0) / h);
    let base = rect.bottom() - 20.0;
    let at = |x: f64, hh: f64| Pos2::new(rect.left() + 10.0 + (x - x0) as f32 * k, base - (hh - h0) as f32 * kh);
    for pr in &doc.profiles {
        let col = super::view2d::tex_colour(pr.tex);
        for s in pr.pts.windows(2) {
            p.line_segment([at(s[0].x, s[0].h), at(s[1].x, s[1].h)], Stroke::new(2.5, col));
        }
    }
    for l in &doc.paths {
        let col = super::view::path_colour(l.kind);
        let c = at(l.x, l.h) - Vec2::new(0.0, 9.0);
        // (the way a lane runs, drawn with the icons' font: arrows are not in every font)
        let icon = match (l.kind, l.dir) {
            (1, _) => crate::icons::Icon::Walk,
            (_, 0) => crate::icons::Icon::Up,
            (_, 1) => crate::icons::Icon::Down,
            _ => crate::icons::Icon::SwapVert,
        };
        crate::icons::paint(&p, icon, c - Vec2::new(0.0, 6.0), 13.0, col);
    }
    p.text(Pos2::new(rect.center().x, rect.bottom() - 9.0), Align2::CENTER_CENTER, format!("{:.2} m", x1 - x0), FontId::proportional(11.0), pal().text_dim);
    // (the mark of a view across the road, as the spline editor's 2D view is)
    crate::icons::paint(&p, crate::icons::Icon::SideView, rect.left_top() + Vec2::new(11.0, 11.0), 13.0, pal().text_off);
}

/// Its width, lanes and textures, each texture with its picture.
fn facts(ui: &mut egui::Ui, doc: &Sli, texs: &[Option<egui::TextureId>]) {
    egui::Grid::new("spline look facts").num_columns(2).spacing(Vec2::new(10.0, 3.0)).show(ui, |ui| {
        ui.label(RichText::new(tr("Width", "Ширина")).color(pal().text_dim));
        ui.label(width(doc).map(|w| format!("{w:.2} m")).unwrap_or_else(|| "—".into()));
        ui.end_row();
        ui.label(RichText::new(tr("Lanes", "Полосы")).color(pal().text_dim));
        ui.label(lanes_text(&lanes(doc)));
        ui.end_row();
        ui.label(RichText::new(tr("Textures", "Текстуры")).color(pal().text_dim));
        ui.vertical(|ui| {
            for (i, t) in doc.textures.iter().enumerate() {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    match texs.get(i).copied().flatten() {
                        Some(id) => {
                            egui::Image::new((id, r.size())).paint_at(ui, r);
                        }
                        None => {
                            ui.painter().rect_filled(r, 2.0, super::view2d::tex_colour(i));
                        }
                    }
                    ui.label(RichText::new(t.v.name()).small()).on_hover_text(&t.v.file);
                });
            }
            if doc.textures.is_empty() {
                ui.label("—");
            }
        });
        ui.end_row();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A road of two faces with a lane each way, a footway and a track.
    const ROAD: &str = "[texture]\r\na.bmp\r\n[profile]\r\n0\r\n[profilepnt]\r\n-4\r\n0\r\n0\r\n0.2\r\n[profilepnt]\r\n4\r\n0\r\n1\r\n0.2\r\n[path]\r\n0\r\n1.75\r\n0\r\n3\r\n0\r\n[path]\r\n0\r\n-1.75\r\n0\r\n3\r\n1\r\n[path]\r\n1\r\n-3.5\r\n0\r\n1\r\n2\r\n[path]\r\n2\r\n0\r\n0\r\n1.4\r\n2\r\n";

    #[test]
    fn a_spline_is_told_by_its_width_and_lanes() {
        let doc = Sli::from_bytes(ROAD.as_bytes());
        let l = lanes(&doc);
        assert_eq!(l, Lanes { along: 1, against: 1, both: 0, foot: 1, rail: 1 });
        let t = lanes_text(&l);
        assert_eq!(t, "lanes 1 along, 1 against · footways 1 · tracks 1");
        assert_eq!(width(&doc), Some(8.0));
        assert_eq!(lanes_text(&Lanes::default()), "no lanes");
        assert_eq!(width(&Sli::default()), None);
    }

    /// The preview reads the spline once, and again only when its file is written anew
    /// (saved from the spline editor while the preview shows it).
    #[test]
    fn the_preview_reads_the_file_again_when_it_is_written() {
        let base = std::env::temp_dir().join(format!("openmapper-look-{}", std::process::id()));
        let (omsi, content) = (base.join("OMSI 2"), base.join("content"));
        std::fs::create_dir_all(content.join("Splines/mine")).unwrap();
        std::fs::create_dir_all(&omsi).unwrap();
        let file = content.join("Splines/mine/road.sli");
        std::fs::write(&file, ROAD).unwrap();
        let mut look = Look { roots: Some(Roots { omsi, content }), ..Default::default() };
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::icons::fonts());
        let frame = |look: &mut Look| {
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| look.show(ui, "Splines\\mine\\road.sli", 300.0));
        };
        frame(&mut look);
        assert_eq!(look.doc.as_ref().and_then(width), Some(8.0));
        // the same file, untouched: not read again
        look.doc.as_mut().unwrap().paths.clear();
        frame(&mut look);
        assert!(look.doc.as_ref().unwrap().paths.is_empty());
        // written anew (wider): read again
        std::fs::write(&file, ROAD.replace("\r\n-4\r\n", "\r\n-6\r\n")).unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
        frame(&mut look);
        assert_eq!(look.doc.as_ref().and_then(width), Some(10.0));
        // a file that is not there says so instead of a picture
        frame_missing(&ctx, &mut look);
        assert!(look.doc.is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    fn frame_missing(ctx: &egui::Context, look: &mut Look) {
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| look.show(ui, "Splines\\none.sli", 300.0));
    }
}
