//! The Multi-Spline tool's preview: the rows of a set side by side, as the spline editor
//! draws one road in 3D, so the gaps, the mirrors and which way the lanes run can be seen
//! before anything is laid on the map.

use std::path::PathBuf;
use std::time::SystemTime;

use egui::{Align2, Color32, FontId, Pos2, Sense, Stroke, Vec2};

use super::files::Files;
use super::view3d::{self, Cam3, Eye};
use super::Season;
use crate::i18n::tr;
use crate::sli::edit;
use crate::sli::{El, Pnt, Profile, Sli};
use crate::theme::pal;
use crate::ui_tex::TexCache;

/// One row of a set, already placed across the line that will be drawn.
pub struct Band {
    pub file: String,
    /// Half the width it draws (m), used when the file has no faces of its own.
    pub half: f64,
    /// Its centre line, metres to the right of the line drawn.
    pub offset: f64,
    pub mirror: bool,
    pub reverse: bool,
}

struct Held {
    rel: String,
    stamp: Option<SystemTime>,
    path: Option<PathBuf>,
    doc: Option<Sli>,
}

/// The preview kept between frames: the files it has read, their pictures, and how the
/// view is turned.
#[derive(Default)]
pub struct SetLook {
    pub roots: Option<crate::install::Roots>,
    held: Vec<Held>,
    files: Files,
    pics: TexCache,
    /// Added to the view's starting turn and tilt.
    yaw: f32,
    pitch: f32,
    /// 0: fitted. The wheel changes it.
    zoom: f32,
}

fn flip_dir(d: i32) -> i32 {
    match d {
        0 => 1,
        1 => 0,
        d => d,
    }
}

/// `src` moved so its centre line lies `offset` metres to the right of the line drawn.
/// `mirror` swaps its left and right (faces still look up); `reverse` turns its lanes
/// against the way the set is drawn. A spline with no faces becomes a flat band `half`
/// wide, so a gap is still visible.
pub(crate) fn place_row(src: &Sli, offset: f64, mirror: bool, reverse: bool, half: f64) -> Sli {
    let mut s = src.clone();
    if s.profiles.is_empty() {
        let h = half.max(0.05);
        s.profiles.push(El::new(Profile {
            tex: 10_000,
            pts: vec![Pnt { x: -h, h: 0.0, u: 0.0, v: 0.2 }, Pnt { x: h, h: 0.0, u: 1.0, v: 0.2 }],
        }));
    }
    if mirror {
        for pr in &mut s.profiles {
            for p in &mut pr.pts {
                p.x = -p.x;
            }
            pr.pts.reverse();
        }
        for p in &mut s.paths {
            p.x = -p.x;
            p.dir = flip_dir(p.dir);
        }
    }
    for pr in &mut s.profiles {
        for p in &mut pr.pts {
            p.x += offset;
        }
    }
    for p in &mut s.paths {
        p.x += offset;
        if reverse {
            p.dir = flip_dir(p.dir);
        }
    }
    s
}

fn x_span(s: &Sli) -> Option<(f64, f64)> {
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    for (_, _, q) in edit::all_points(s) {
        lo = lo.min(q.x);
        hi = hi.max(q.x);
    }
    (hi > lo).then_some((lo, hi))
}

/// Every row's faces in one spline, texture numbers shifted so each keeps its own pictures.
fn merge(parts: &[(Sli, Vec<Option<egui::TextureId>>)]) -> (Sli, Vec<Option<egui::TextureId>>) {
    let mut out = Sli::default();
    let mut texs = Vec::new();
    for (s, ids) in parts {
        let base = out.textures.len();
        for (i, t) in s.textures.iter().enumerate() {
            out.textures.push(El::new(t.v.clone()));
            texs.push(ids.get(i).copied().flatten());
        }
        for pr in &s.profiles {
            let mut p = pr.v.clone();
            if p.tex < s.textures.len() {
                p.tex += base;
            }
            out.profiles.push(El::new(p));
        }
        for path in &s.paths {
            out.paths.push(El::new(path.v.clone()));
        }
    }
    (out, texs)
}

impl SetLook {
    fn sync(&mut self, bands: &[Band]) {
        let stamp = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        for (i, b) in bands.iter().enumerate() {
            let path = self.roots.as_ref().map(|r| r.resolve(&b.file));
            let st = path.as_ref().and_then(stamp);
            let same = self.held.get(i).is_some_and(|h| h.rel.eq_ignore_ascii_case(&b.file) && h.path == path && h.stamp == st);
            if same {
                continue;
            }
            self.files.changed();
            let doc = path.as_ref().and_then(|p| std::fs::read(p).ok()).map(|bytes| Sli::from_bytes(&bytes));
            let held = Held { rel: b.file.clone(), stamp: st, path, doc };
            if i < self.held.len() {
                self.held[i] = held;
            } else {
                self.held.push(held);
            }
        }
        self.held.truncate(bands.len());
    }

    fn pictures(&mut self, ctx: &egui::Context, i: usize, doc: &Sli) -> Vec<Option<egui::TextureId>> {
        let path = self.held.get(i).and_then(|h| h.path.clone());
        let roots = self.roots.clone();
        doc.textures.iter().map(|t| self.files.picture(&t.file, path.as_deref(), roots.as_ref(), Season::Summer).and_then(|p| self.pics.get(ctx, &p))).collect()
    }

    /// The set in 3D, then its cross-section. Nothing is drawn when `bands` is empty.
    pub fn show(&mut self, ui: &mut egui::Ui, bands: &[Band]) {
        if bands.is_empty() {
            ui.label(egui::RichText::new(tr("Add spline types and the set is shown here in 3D", "Добавьте типы сплайнов, и набор будет показан здесь в 3D")).small().color(pal().text_dim));
            return;
        }
        self.sync(bands);
        let mut missing = false;
        let mut placed = Vec::with_capacity(bands.len());
        let mut spans = Vec::with_capacity(bands.len());
        let ctx = ui.ctx().clone();
        for (i, b) in bands.iter().enumerate() {
            let src = self.held.get(i).and_then(|h| h.doc.clone()).unwrap_or_default();
            if self.held.get(i).and_then(|h| h.doc.as_ref()).is_none() {
                missing = true;
            }
            let texs = self.pictures(&ctx, i, &src);
            let row = place_row(&src, b.offset, b.mirror, b.reverse, b.half);
            spans.push(x_span(&row).unwrap_or((b.offset - b.half, b.offset + b.half)));
            placed.push((row, texs));
        }
        let (doc, texs) = merge(&placed);
        self.road(ui, &doc, &texs, &spans);
        section(ui, &doc, &spans);
        if missing {
            ui.label(egui::RichText::new(tr("Could not read the spline's file", "Не удалось прочитать файл сплайна")).small().color(pal().text_dim));
        }
    }

    fn road(&mut self, ui: &mut egui::Ui, doc: &Sli, texs: &[Option<egui::TextureId>], spans: &[(f64, f64)]) {
        let h = 168.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click_and_drag());
        if resp.dragged() {
            let d = resp.drag_delta();
            self.yaw += d.x * 0.008;
            self.pitch = (self.pitch + d.y * 0.008).clamp(-1.3, 1.0);
        }
        if resp.hovered() {
            let scroll = ui.input_mut(|i| {
                let y = i.smooth_scroll_delta.y;
                i.smooth_scroll_delta.y = 0.0;
                y
            });
            if scroll.abs() > 0.1 {
                let z = if self.zoom < 0.05 { 1.0 } else { self.zoom };
                self.zoom = (z * (-scroll * 0.0016).exp()).clamp(0.3, 8.0);
            }
        }
        if resp.double_clicked() {
            self.yaw = 0.0;
            self.pitch = 0.0;
            self.zoom = 1.0;
        }
        let resp = resp.on_hover_text(tr(
            "The set as it will be laid. Drag to turn it, the wheel zooms, a double-click fits it again. The yellow line is the line you draw; each number is a row",
            "Набор таким, каким он ляжет. Тяните, чтобы повернуть, колесо приближает, двойной щелчок снова вписывает. Жёлтая линия: та, что вы рисуете; каждое число: ряд",
        ));
        let (x0, x1, h0, h1) = edit::bounds(doc).unwrap_or((-3.0, 3.0, 0.0, 0.5));
        let mut cam = Cam3 { yaw: 0.55 + self.yaw, pitch: (0.40 + self.pitch).clamp(-1.4, 1.4), len: 14.0, ..Default::default() };
        let w = ((x1 - x0) as f32).max(2.0);
        cam.target = view3d::world(&cam, (x0 + x1) * 0.5, (h0 + h1) * 0.5, cam.len * 0.45);
        let (t, aspect) = ((0.85f32 * 0.5).tan(), (rect.width() / rect.height().max(1.0)).clamp(0.35, 6.0));
        let zoom = if self.zoom < 0.05 { 1.0 } else { self.zoom };
        cam.dist = (w * 0.62 / (t * aspect)).max(cam.len * 0.55 / t).max(4.0) * zoom;
        let eye = Eye::new(&cam, rect);
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 4.0, pal().canvas);
        view3d::paint_faces(&p, doc, &eye, texs, &Default::default(), None);
        for (_, _, q) in edit::all_points(doc) {
            p.add(egui::Shape::line(view3d::along(&eye, q.x, q.h), Stroke::new(1.0, Color32::from_black_alpha(90))));
        }
        p.add(egui::Shape::line(view3d::along(&eye, 0.0, 0.04), Stroke::new(2.0, super::view::RULER)));
        for l in &doc.paths {
            let col = super::view::path_colour(l.kind);
            let hh = l.h + 0.04;
            p.add(egui::Shape::line(view3d::along(&eye, l.x, hh), Stroke::new(1.5, col)));
            lane_marks(&p, &eye, &cam, l.x, hh, l.dir, col);
        }
        for (i, (a, b)) in spans.iter().enumerate() {
            let mid = (a + b) * 0.5;
            if let Some((at, _)) = eye.project(view3d::world(&cam, mid, h1 + 0.15, 0.4)) {
                p.text(at, Align2::CENTER_BOTTOM, format!("{}", i + 1), FontId::proportional(12.0), pal().text_strong);
            }
        }
        let _ = resp;
    }
}

fn lane_marks(p: &egui::Painter, eye: &Eye, cam: &Cam3, x: f64, h: f64, dir: i32, col: Color32) {
    let ways: &[f32] = match dir {
        0 => &[1.0],
        1 => &[-1.0],
        _ => &[1.0, -1.0],
    };
    let mut s = 2.0;
    while s < cam.len - 1.0 {
        for d in ways {
            let tip = eye.project(view3d::world(cam, x, h, s + 0.35 * d));
            let a = eye.project(view3d::world(cam, x - 0.35, h, s - 0.25 * d));
            let b = eye.project(view3d::world(cam, x + 0.35, h, s - 0.25 * d));
            if let (Some(t), Some(a), Some(b)) = (tip, a, b) {
                p.line_segment([a.0, t.0], Stroke::new(1.5, col));
                p.line_segment([b.0, t.0], Stroke::new(1.5, col));
            }
        }
        s += 4.0;
    }
}

/// The whole set seen along the road: each row's faces, the gaps between them, and the
/// yellow line that the mouse draws.
fn section(ui: &mut egui::Ui, doc: &Sli, spans: &[(f64, f64)]) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 86.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect(rect, 3.0, pal().canvas, Stroke::new(1.0, pal().separator), egui::StrokeKind::Inside);
    let Some((x0, x1, h0, h1)) = edit::bounds(doc) else { return };
    let (w, ht) = ((x1 - x0).max(1.0) as f32, (h1 - h0).max(0.2) as f32);
    let k = (rect.width() - 16.0) / w;
    let kh = (k * 3.0).min((rect.height() - 28.0) / ht);
    let base = rect.bottom() - 16.0;
    let at = |x: f64, hh: f64| Pos2::new(rect.left() + 8.0 + (x - x0) as f32 * k, base - (hh - h0) as f32 * kh);
    if (0.0 - x0).abs() < (x1 - x0) + 2.0 {
        let top = at(0.0, h1);
        let bot = at(0.0, h0);
        p.line_segment([Pos2::new(top.x, rect.top() + 4.0), Pos2::new(bot.x, base + 2.0)], Stroke::new(1.5, super::view::RULER));
    }
    for pr in &doc.profiles {
        let col = super::view2d::tex_colour(pr.tex);
        for s in pr.pts.windows(2) {
            p.line_segment([at(s[0].x, s[0].h), at(s[1].x, s[1].h)], Stroke::new(2.5, col));
        }
    }
    for (i, (a, b)) in spans.iter().enumerate() {
        let c = at((a + b) * 0.5, h1);
        p.text(Pos2::new(c.x, rect.top() + 10.0), Align2::CENTER_CENTER, format!("{}", i + 1), FontId::proportional(11.0), pal().text_strong);
    }
    for w in spans.windows(2) {
        let gap = w[1].0 - w[0].1;
        if gap > 0.05 {
            let c = at((w[0].1 + w[1].0) * 0.5, h0);
            p.text(Pos2::new(c.x, base + 8.0), Align2::CENTER_CENTER, format!("{gap:.2}"), FontId::proportional(10.0), pal().text_dim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROAD: &str = "[texture]\r\na.bmp\r\n[profile]\r\n0\r\n[profilepnt]\r\n-4\r\n0\r\n0\r\n0.2\r\n[profilepnt]\r\n1\r\n0.2\r\n0.5\r\n0.2\r\n[profilepnt]\r\n4\r\n0\r\n1\r\n0.2\r\n[path]\r\n0\r\n1.75\r\n0\r\n3\r\n0\r\n[path]\r\n0\r\n-1.75\r\n0\r\n3\r\n1\r\n";

    #[test]
    fn a_row_is_shifted_mirrored_and_its_lanes_turned() {
        let src = Sli::from_bytes(ROAD.as_bytes());
        let s = place_row(&src, 6.0, true, true, 4.0);
        let xs: Vec<f64> = edit::all_points(&s).map(|(_, _, q)| q.x).collect();
        // mirrored about 0, then moved to x = 6: the old right kerb (4) is now the left one
        assert!((xs[0] - 2.0).abs() < 1e-9, "{xs:?}");
        assert!((xs[xs.len() - 1] - 10.0).abs() < 1e-9, "{xs:?}");
        // mirror swaps the ways, reverse swaps them back
        assert_eq!(s.paths[0].dir, 0);
        assert_eq!(s.paths[1].dir, 1);
        assert!((s.paths[0].x - (6.0 - 1.75)).abs() < 1e-9);
        let plain = place_row(&src, 3.0, false, true, 4.0);
        assert_eq!(plain.paths[0].dir, 1);
        assert!((plain.profiles[0].pts[0].x - (-1.0)).abs() < 1e-9);
    }

    #[test]
    fn a_spline_with_no_faces_still_takes_its_width() {
        let s = place_row(&Sli::default(), -2.0, false, false, 1.5);
        let (a, b) = x_span(&s).unwrap();
        assert!((a - (-3.5)).abs() < 1e-9 && (b - (-0.5)).abs() < 1e-9);
    }

    #[test]
    fn merged_rows_keep_their_own_textures() {
        let a = Sli::from_bytes(ROAD.as_bytes());
        let b = place_row(&a, 10.0, false, false, 4.0);
        let (m, texs) = merge(&[(a, vec![Some(egui::TextureId::Managed(1))]), (b, vec![None])]);
        assert_eq!(m.textures.len(), 2);
        assert_eq!(m.profiles.len(), 2);
        assert_eq!(m.profiles[1].tex, 1);
        assert_eq!(texs.len(), 2);
        assert!(texs[1].is_none());
    }
}
