//! The lane connector in a junction's properties: which lane coming in leads to which lane going
//! out (turning lanes). The junction is drawn from above with its lanes' ends at its edge; a
//! click on a lane coming in and then on one going out puts the way between them in, or takes
//! it away, and the plate is made again with its paths and arrows (one undo step each).

use egui::{Color32, Pos2, RichText, Sense, Stroke, Vec2};
use glam::DVec2;

use crate::doc::TileKey;
use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::junction::{lane_curve, LaneView, Options};
use crate::roads;
use crate::theme::pal;

/// The lanes of the junction the properties show, read by the editor at its tick.
#[derive(Default)]
pub struct Lanes {
    /// The junction the properties asked for at their last frame (tile, IDCode).
    pub want: Option<(TileKey, i64)>,
    /// Its lanes as last read (its IDCode).
    pub view: Option<(i64, LaneView)>,
}

// (drawn on the editor's dark map colour, as the crossing editor draws its lanes)
const COMING: Color32 = Color32::from_rgb(232, 190, 96);
const GOING: Color32 = Color32::from_rgb(104, 184, 224);
const PICKED: Color32 = Color32::from_rgb(255, 148, 40);
const NOWHERE: Color32 = Color32::from_rgb(232, 84, 72);

/// How near a click must be to a lane's end to take it (pixels).
const GRAB: f32 = 9.0;
/// How far the roads are drawn out beyond the junction (m).
const ROAD_OUT: f64 = 6.0;

/// The lane connector, inside the junction's section: the ways chosen go into `new`, and
/// `apply` is set when they change.
pub fn section(ui: &mut egui::Ui, ed: &mut Editor, k: TileKey, id: i64, new: &mut Options, apply: &mut bool) {
    ed.lane_links.want = Some((k, id));
    let Some(view) = ed.lane_links.view.as_ref().filter(|v| v.0 == id).map(|v| v.1.clone()) else {
        // (read at the next tick)
        ui.ctx().request_repaint();
        return;
    };
    if view.arms.len() < 3 || view.arms.iter().all(|a| a.ins.is_empty()) {
        return;
    }
    ui.add_space(4.0);
    ui.label(RichText::new(tr("Lanes through the junction", "Полосы через перекрёсток")).strong());
    let ways = view.ways(new.lanes.as_deref());
    let nowhere = view.stopping(&ways);
    // the lane picked, by its arm's heading (the plate is made again under a new IDCode with
    // each change, and the next way from the same lane is a click away)
    let key = egui::Id::new("lane connector pick");
    let mut pick: Option<(f64, usize)> = ui.data_mut(|d| d.get_temp::<Option<(f64, usize)>>(key)).flatten();
    let picked = pick.and_then(|(h, lane)| view.arms.iter().position(|a| (roads::norm_deg(a.out - h + 180.0) - 180.0).abs() < 1.0).map(|i| (i, lane))).filter(|(i, lane)| *lane < view.arms[*i].ins.len());

    // the drawing: the roads, the plate between them, the lanes' ends and the ways joining them
    let w = ui.available_width().clamp(160.0, 320.0);
    let (resp, painter) = ui.allocate_painter(Vec2::new(w, w * 0.85), Sense::click());
    let rect = resp.rect;
    let mid = view.arms.iter().map(|a| a.end).sum::<DVec2>() / view.arms.len() as f64;
    let mut far = 1.0f64;
    for a in &view.arms {
        let reach = (a.end - mid).length() + ROAD_OUT + a.right_w.max(a.left_w);
        far = far.max(reach);
    }
    let scale = (rect.width().min(rect.height()) as f64 * 0.5 - 8.0).max(10.0) / far;
    let to_screen = |p: DVec2| Pos2::new(rect.center().x + ((p.x - mid.x) * scale) as f32, rect.center().y - ((p.y - mid.y) * scale) as f32);
    painter.rect_filled(rect, 3.0, pal().view);
    let asphalt = Color32::from_rgba_unmultiplied(190, 196, 190, 40);
    // (the plate: a fan round its middle through each arm's roadway edges)
    let mut ring: Vec<(f64, DVec2)> = Vec::new();
    for a in &view.arms {
        let r = roads::right(a.out);
        for p in [a.end + r * a.right_w, a.end - r * a.left_w] {
            let d = p - mid;
            ring.push((d.y.atan2(d.x), p));
        }
        let d = roads::dir(a.out) * ROAD_OUT;
        let road = vec![to_screen(a.end + r * a.right_w), to_screen(a.end + r * a.right_w + d), to_screen(a.end - r * a.left_w + d), to_screen(a.end - r * a.left_w)];
        painter.add(egui::Shape::convex_polygon(road, asphalt, Stroke::NONE));
    }
    ring.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(to_screen(mid), asphalt);
    for (_, p) in &ring {
        mesh.colored_vertex(to_screen(*p), asphalt);
    }
    let n = ring.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    painter.add(egui::Shape::mesh(mesh));
    // the ways, each with its head where it leaves
    for &(i, lane_in, j, lane_out) in &ways {
        let from_picked = picked == Some((i, lane_in));
        let pts: Vec<Pos2> = lane_curve(view.arms[i].ins[lane_in], view.arms[j].outs[lane_out]).into_iter().map(to_screen).collect();
        let colour = if from_picked { PICKED } else if picked.is_some() { Color32::from_white_alpha(60) } else { Color32::from_white_alpha(160) };
        painter.add(egui::Shape::line(pts.clone(), Stroke::new(if from_picked { 2.2 } else { 1.3 }, colour)));
        if let [.., a, b] = pts.as_slice() {
            let d = (*b - *a).normalized();
            let n = Vec2::new(-d.y, d.x);
            painter.add(egui::Shape::convex_polygon(vec![*b + d * 2.0, *b - d * 6.0 + n * 3.5, *b - d * 6.0 - n * 3.5], colour, Stroke::NONE));
        }
    }
    // the lanes' ends: coming in filled (red where it leads nowhere), going out a ring
    for (i, a) in view.arms.iter().enumerate() {
        for (lane, (p, _)) in a.ins.iter().enumerate() {
            let c = if picked == Some((i, lane)) { PICKED } else if nowhere.contains(&(i, lane)) { NOWHERE } else { COMING };
            painter.circle_filled(to_screen(*p), if picked == Some((i, lane)) { 5.5 } else { 4.5 }, c);
        }
        for (lane, (p, _)) in a.outs.iter().enumerate() {
            let joined = picked.is_some_and(|(pi, pl)| ways.contains(&(pi, pl, i, lane)));
            if joined {
                painter.circle_filled(to_screen(*p), 4.5, GOING);
            } else {
                painter.circle_stroke(to_screen(*p), 4.0, Stroke::new(1.6, GOING));
            }
        }
    }
    // a click: a lane coming in is picked (again: let go), a lane going out joined to the one
    // picked or let go of it, anywhere else the pick let go
    if resp.clicked() {
        if let Some(at) = resp.interact_pointer_pos() {
            let nearest = |incoming: bool| -> Option<(usize, usize)> {
                let mut best: Option<(f32, usize, usize)> = None;
                for (i, a) in view.arms.iter().enumerate() {
                    for (lane, (p, _)) in (if incoming { &a.ins } else { &a.outs }).iter().enumerate() {
                        let d = to_screen(*p).distance(at);
                        if d <= GRAB && best.is_none_or(|b| d < b.0) {
                            best = Some((d, i, lane));
                        }
                    }
                }
                best.map(|b| (b.1, b.2))
            };
            match (nearest(true), nearest(false), picked) {
                (Some(x), _, _) => pick = if picked == Some(x) { None } else { Some((view.arms[x.0].out, x.1)) },
                (None, Some((j, lane_out)), Some((i, lane_in))) => {
                    if i != j {
                        new.lanes = Some(view.toggle(new.lanes.as_deref(), i, lane_in, j, lane_out));
                        *apply = true;
                    }
                }
                _ => pick = None,
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(key, pick));
    ui.label(RichText::new(tr("Click a lane coming in (a dot), then a lane going out (a ring) to join them, or to take the way between them away. The lanes coming in get painted arrows to match.", "Щёлкните полосу въезда (точка), затем полосу выезда (кольцо), чтобы соединить их или убрать путь между ними. На полосах въезда появятся стрелки по этим путям.")).small().color(pal().text_dim));
    if new.lanes.is_none() {
        ui.label(RichText::new(tr("Automatic: each lane leads on as the junction matches them", "Автоматически: полосы продолжаются так, как их сопоставляет перекрёсток")).small().color(pal().text_dim));
        return;
    }
    if !nowhere.is_empty() {
        ui.label(RichText::new(format!("{} {}", tr("Lanes coming in that lead nowhere:", "Полосы въезда, которые никуда не ведут:"), nowhere.len())).small().color(pal().warn));
    }
    if ui.button(icons::labelled(Icon::Junction, tr("Reset to automatic", "Сбросить на автоматически"))).clicked() {
        new.lanes = None;
        new.stopping.clear();
        *apply = true;
    }
}
