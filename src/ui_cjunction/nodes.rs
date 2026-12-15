//! Connection handles in the map viewport. A gesture changes the document only on release.
use super::*;
use crate::camera::Camera;
use crate::selection;
use egui::{Color32, Pos2, Rect};

pub(super) struct NodeDrag {
    key: TileKey,
    id: i64,
    arm: selection::Arm,
    press: Pos2,
}

fn project(cam: &Camera, view: Rect, point: DVec3) -> Option<Pos2> {
    let (x, y) = cam.project(point, view.width(), view.height())?;
    Some(view.min + egui::vec2(x, y))
}

impl ComplexJunctions {
    fn handles(&self, ed: &Editor, cam: &Camera, view: Rect) -> Vec<(selection::Arm, Pos2)> {
        if self.open
            || ed.tool != MapTool::Select
            || ed.grab.is_some()
            || ed.rot_dragging()
            || ed.pick_mode
            || !ed.also.is_empty()
            || ed.vertex_snap.is_some()
            || ed.edge_snap.is_some()
        {
            return vec![];
        }
        ed.junction_nodes()
            .into_iter()
            .filter_map(|arm| Some((arm, project(cam, view, arm.pos)?)))
            .collect()
    }

    pub fn paint_nodes(
        &self,
        ctx: &egui::Context,
        ed: &Editor,
        cam: &Camera,
        view: Rect,
        mouse: (f32, f32),
    ) {
        let painter = ctx
            .layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                "junction nodes".into(),
            ))
            .with_clip_rect(view);
        let cursor = egui::pos2(mouse.0, mouse.1);
        for (i, (arm, mut pos)) in self.handles(ed, cam, view).into_iter().enumerate() {
            if let Some(d) = self.map_drag.as_ref().filter(|d| d.arm.pos == arm.pos) {
                let to = pos + (cursor - d.press);
                painter.line_segment([pos, to], (2., Color32::WHITE));
                pos = to;
            }
            let hover = cursor.distance(pos) < 11.;
            painter.circle(
                pos,
                if hover { 11. } else { 9. },
                Color32::from_rgb(12, 102, 212),
                (1.5, Color32::WHITE),
            );
            painter.text(
                pos,
                egui::Align2::CENTER_CENTER,
                (i + 1).to_string(),
                egui::FontId::proportional(13.),
                Color32::WHITE,
            );
        }
    }

    pub fn begin_node(&mut self, ed: &Editor, cam: &Camera, view: Rect, mouse: (f32, f32)) -> bool {
        let Some(Sel::Object(key, id)) = ed.selected else {
            return false;
        };
        let press = egui::pos2(mouse.0, mouse.1);
        let Some((arm, _)) = self
            .handles(ed, cam, view)
            .into_iter()
            .filter(|(_, p)| p.distance(press) < 11.)
            .min_by(|a, b| a.1.distance(press).total_cmp(&b.1.distance(press)))
        else {
            return false;
        };
        self.map_drag = Some(NodeDrag {
            key,
            id,
            arm,
            press,
        });
        true
    }

    pub fn cancel_node(&mut self) -> bool {
        self.map_drag.take().is_some()
    }

    pub fn finish_node(
        &mut self,
        ed: &mut Editor,
        cam: &Camera,
        view: Rect,
        mouse: (f32, f32),
        roots: Option<&Roots>,
        assets: Option<&mut Assets>,
    ) -> bool {
        let Some(d) = self.map_drag.take() else {
            return false;
        };
        let cursor = egui::pos2(mouse.0, mouse.1);
        if ed.selected != Some(Sel::Object(d.key, d.id)) || !view.contains(cursor) {
            return true;
        }
        if d.press.distance(cursor) < 3. {
            self.edit(d.key, d.id);
            ed.select(None);
            return true;
        }
        let ground = |p: Pos2| {
            let (o, dir) = cam.ray(
                p.x - view.min.x,
                p.y - view.min.y,
                view.width(),
                view.height(),
            );
            let t = (d.arm.pos.z - o.z) / dir.z;
            (t.is_finite() && t > 0.).then_some((o + dir * t).truncate())
        };
        if let (Some(a), Some(b), Some(r), Some(assets)) =
            (ground(d.press), ground(cursor), roots, assets)
        {
            if let Err(e) = d.apply(ed, r, assets, b - a) {
                ed.error(e)
            }
        }
        true
    }
}

impl NodeDrag {
    fn apply(
        &self,
        ed: &mut Editor,
        roots: &Roots,
        assets: &mut Assets,
        delta: DVec2,
    ) -> Result<(), String> {
        let fail = tr(
            "Cannot find all attached roads",
            "Не удалось найти все подключённые дороги"
        );
        let doc = ed.doc.as_ref().ok_or(fail)?;
        let o = doc.object(self.key, self.id).ok_or(fail)?;
        if crate::editor::is_own_junction(&o.file) {
            return ed.move_plate_node(assets, self.id, self.arm, delta);
        }
        let mut draft = Draft::open(doc, roots, self.key, self.id).ok_or(fail)?;
        let index = draft
            .ends()
            .iter()
            .position(|p| p.truncate().distance(self.arm.pos.truncate()) < 0.6)
            .ok_or(fail)?;
        if draft.links.iter().any(Option::is_none) {
            return Err(fail.into());
        }
        let local = self.arm.pos.truncate() + delta - draft.centre;
        let arm = &mut draft.junction.arms[index];
        arm.shift = local.dot(arm.right_v());
        arm.length = Some(local.dot(arm.dir()).max(1.));
        let plan = draft.junction.plan();
        if let Some(e) = plan.problems.first() {
            return Err(e.clone());
        }
        ed.build_complex_junction(roots, &draft).map(|_| ())
    }
}
