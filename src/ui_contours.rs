//! The contour lines' switches (View menu, status bar), their legend in the view's corner
//! and the heights written on the thick lines near the camera. The lines themselves are the
//! terrain shader's (`contours`, `render/terrain.wgsl`).

use egui::{Color32, CornerRadius, RichText, Vec2};
use glam::{DVec2, DVec3};

use crate::contours::{self, Contours};
use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::theme::pal;

/// The View menu's entry: on or off, the spacing and the colour band.
pub fn view_menu(ui: &mut egui::Ui, c: &mut Contours) {
    ui.menu_button(icons::labelled(Icon::Terrain, tr("Contour lines", "Горизонтали")), |ui| {
        crate::ui::check(ui, &mut c.on, tr("Show contour lines", "Показывать горизонтали"));
        settings(ui, c);
    });
}

/// The spacing and the colour band.
fn settings(ui: &mut egui::Ui, c: &mut Contours) {
    ui.radio_value(&mut c.auto, true, tr("Spacing by the zoom", "Шаг по масштабу"));
    ui.horizontal(|ui| {
        ui.radio_value(&mut c.auto, false, tr("Every", "Каждые"));
        let r = ui.add_enabled(!c.auto, egui::DragValue::new(&mut c.spacing).range(contours::FINEST..=contours::COARSEST).speed(0.05).max_decimals(2).suffix(" m"));
        if r.changed() {
            c.spacing = contours::clamp_spacing(c.spacing);
        }
    });
    crate::ui::check(ui, &mut c.band, tr("Colour by height", "Цвет по высоте"));
}

/// The status bar's switch, and with the lines on the ground's height under the pointer.
pub fn status(ui: &mut egui::Ui, ed: &mut Editor, cursor: Option<DVec3>) {
    let Some(doc) = ed.doc.as_ref() else { return };
    let ground = cursor.and_then(|c| doc.height_at(c.truncate()));
    let on = ed.contours.on;
    if let (true, Some(h)) = (on, ground) {
        ui.label(RichText::new(format!("{} {h:.2} m", tr("ground", "земля"))).small().monospace().color(pal().text_dim));
    }
    let color = if on { pal().accent } else { pal().text_dim };
    let r = ui.add(egui::Button::new(Icon::Terrain.text(14.0).color(color)).frame(false)).on_hover_text(tr("Contour lines over the terrain (right-click: spacing)", "Горизонтали поверх рельефа (правый клик: шаг)"));
    if r.clicked() {
        ed.contours.on = !on;
    }
    r.context_menu(|ui| settings(ui, &mut ed.contours));
    ui.separator();
}

/// The legend in the view's lower left corner and the heights of the thick lines round the
/// camera.
pub fn paint(ctx: &egui::Context, ed: &Editor, cam: &crate::camera::Camera, view: egui::Rect) {
    let c = &ed.contours;
    c.view_h.set(view.height());
    let Some(doc) = ed.doc.as_ref() else { return };
    if !c.on || !view.is_positive() {
        return;
    }
    let (Some(spacing), Some((lo, hi))) = (c.spacing_now(doc, cam), c.range(doc)) else { return };
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::new("contour labels"))).with_clip_rect(view);
    let font = egui::FontId::proportional(11.0);
    let major = spacing * contours::MAJOR as f64;
    // the thick lines' heights, where they cross a grid of points round the camera
    let reach = (cam.distance * 1.3).clamp(60.0, 5000.0);
    let n = 24;
    let step = reach * 2.0 / n as f64;
    let origin = cam.target.truncate() - DVec2::splat(reach);
    let heights: Vec<Vec<Option<f64>>> = (0..=n).map(|j| (0..=n).map(|i| doc.height_at(origin + DVec2::new(i as f64, j as f64) * step).map(|h| h as f64)).collect()).collect();
    let mut taken: Vec<egui::Rect> = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            for (di, dj) in [(1, 0), (0, 1)] {
                if taken.len() >= 40 || i + di > n || j + dj > n {
                    continue;
                }
                let (Some(a), Some(b)) = (heights[j][i], heights[j + dj][i + di]) else { continue };
                let (la, lb) = ((a / major).floor(), (b / major).floor());
                if la == lb {
                    continue;
                }
                let level = la.max(lb) * major;
                let t = ((level - a) / (b - a)).clamp(0.0, 1.0);
                let p = origin + (DVec2::new(i as f64, j as f64) + DVec2::new(di as f64, dj as f64) * t) * step;
                let Some((x, y)) = crate::selection::project(cam, DVec3::new(p.x, p.y, level), view.width(), view.height()) else { continue };
                let at = view.min + Vec2::new(x, y);
                if !view.shrink(8.0).contains(at) {
                    continue;
                }
                let galley = painter.layout_no_wrap(contours::label(level, spacing), font.clone(), Color32::from_rgb(70, 45, 20));
                let r = egui::Rect::from_center_size(at, galley.size() + Vec2::new(6.0, 2.0));
                if taken.iter().any(|q| q.expand(40.0).intersects(r)) {
                    continue;
                }
                taken.push(r);
                painter.rect_filled(r, CornerRadius::same(3), Color32::from_rgba_unmultiplied(250, 245, 235, 200));
                painter.galley(r.center() - galley.size() * 0.5, galley, Color32::BLACK);
            }
        }
    }
    // the legend: the spacing, the thick lines and the heights the map spans
    let fg = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::new("contour legend"))).with_clip_rect(view);
    let text = format!("{} {} · {} {} · {:.1} – {:.1} m", tr("every", "каждые"), contours::label(spacing, spacing / contours::MAJOR as f64), tr("thick every", "толстые каждые"), contours::label(major, spacing), lo, hi);
    let galley = fg.layout_no_wrap(text, egui::FontId::proportional(12.0), pal().text);
    let band_h = if c.band { 10.0 } else { 0.0 };
    let size = galley.size() + Vec2::new(16.0, 10.0 + band_h + if c.band { 4.0 } else { 0.0 });
    let r = egui::Rect::from_min_size(view.left_bottom() + Vec2::new(10.0, -10.0 - size.y), size);
    fg.rect_filled(r, CornerRadius::same(4), pal().window.gamma_multiply(0.9));
    fg.rect_stroke(r, CornerRadius::same(4), egui::Stroke::new(1.0, pal().border), egui::StrokeKind::Inside);
    fg.galley(r.min + Vec2::new(8.0, 5.0), galley, pal().text);
    if c.band {
        // (the same colours as the shader's band, low to high)
        let stops = [(0.0, [0.22, 0.55, 0.25]), (0.33, [0.93, 0.85, 0.38]), (0.66, [0.62, 0.38, 0.2]), (1.0, [0.95, 0.94, 0.92])];
        let bar = egui::Rect::from_min_size(egui::pos2(r.min.x + 8.0, r.max.y - 5.0 - band_h), Vec2::new(r.width() - 16.0, band_h));
        let parts = 32;
        for k in 0..parts {
            let t = (k as f32 + 0.5) / parts as f32;
            let w = stops.windows(2).find(|w| t <= w[1].0).unwrap_or(&stops[2..4]);
            let f = ((t - w[0].0) / (w[1].0 - w[0].0)).clamp(0.0, 1.0);
            let mix = |i: usize| ((w[0].1[i] + (w[1].1[i] - w[0].1[i]) * f) * 255.0) as u8;
            let x0 = bar.min.x + bar.width() * k as f32 / parts as f32;
            let x1 = bar.min.x + bar.width() * (k + 1) as f32 / parts as f32;
            fg.rect_filled(egui::Rect::from_min_max(egui::pos2(x0, bar.min.y), egui::pos2(x1 + 0.5, bar.max.y)), CornerRadius::ZERO, Color32::from_rgb(mix(0), mix(1), mix(2)));
        }
    }
}
