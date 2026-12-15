//! The Terrain tool's newer modes on the map: the slope limit brush, the stamp, embankment
//! sides along a spline, picking a height for Flatten, and objects turned into ground. The
//! shapes themselves are in `terrain_shape` and `obj_ground`.

use super::*;
use crate::obj_ground::{self, Footprint};
use crate::terrain_shape::{self, StampShape};

/// The size of a terrain cell (m) and the samples per tile edge less one.
fn grid() -> (f64, i64) {
    (tile_size() / (TERRAIN_SAMPLES - 1) as f64, (TERRAIN_SAMPLES - 1) as i64)
}

impl Editor {
    /// The slope limit brush held over `c` for `dt` seconds: the ground under it steeper than
    /// `terrain_x.slope_max` settles towards it, most in the brush's middle.
    pub(crate) fn brush_slopes(&mut self, assets: &mut Assets, c: DVec2, dt: f64) {
        let r = self.brush_radius as f64;
        let rise = (self.terrain_x.slope_max as f64).clamp(1.0, 89.0).to_radians().tan();
        // (held longer, or stronger, it settles further: about two passes a frame at half strength)
        let passes = (self.brush_strength as f64 * dt * 240.0).ceil().clamp(1.0, 60.0) as usize;
        let Some(doc) = self.doc.as_mut() else { return };
        let roads = if self.keep_ground_under_roads { road_points_near(doc, assets, c, r + 15.0) } else { Vec::new() };
        let (cell, n) = grid();
        let (gx0, gy0) = (((c.x - r) / cell).floor() as i64 - 1, ((c.y - r) / cell).floor() as i64 - 1);
        let (gx1, gy1) = (((c.x + r) / cell).ceil() as i64 + 1, ((c.y + r) / cell).ceil() as i64 + 1);
        let (w, h) = ((gx1 - gx0 + 1) as usize, (gy1 - gy0 + 1) as usize);
        let mut z = vec![0.0; w * h];
        let mut weight = vec![0.0; w * h];
        for j in 0..h {
            for i in 0..w {
                let (gx, gy) = (gx0 + i as i64, gy0 + j as i64);
                let Some(v) = world_sample(doc, gx, gy, n) else { continue };
                z[j * w + i] = v as f64;
                let d = (DVec2::new(gx as f64, gy as f64) * cell - c).length();
                if d < r {
                    let x = 1.0 - (d / r) * (d / r);
                    weight[j * w + i] = x * x;
                }
            }
        }
        let before = z.clone();
        terrain_shape::relax_slopes(&mut z, w, h, &weight, cell, rise, passes);
        for j in 0..h {
            for i in 0..w {
                let k = j * w + i;
                if (z[k] - before[k]).abs() < 1e-5 {
                    continue;
                }
                let (gx, gy) = (gx0 + i as i64, gy0 + j as i64);
                let p = DVec2::new(gx as f64, gy as f64) * cell;
                // (earth that settles is not heaped up through a road)
                let v = match ground_cap(&roads, p, cell) {
                    Some(cap) => z[k].min(cap.max(before[k])),
                    None => z[k],
                };
                set_world_sample(doc, &mut self.history, gx, gy, n, v as f32);
            }
        }
    }

    /// The stamp pressed into the ground at `c`, as wide as the brush (not up through a road
    /// while the ground is kept under roads). One undo step.
    pub fn stamp(&mut self, assets: &mut Assets, c: DVec2) -> bool {
        let r = self.brush_radius as f64;
        if self.terrain_x.stamp == StampShape::Picture && self.terrain_x.stamp_picture.is_none() {
            self.toast(tr("Choose a picture for the stamp first", "Сначала выберите картинку для штампа"));
            return false;
        }
        let set = &self.terrain_x;
        let Some(doc) = self.doc.as_mut() else { return false };
        // (a picture fills the square round the brush's circle, turned: its corners reach r √2)
        let reach = if set.stamp == StampShape::Picture { r * std::f64::consts::SQRT_2 } else { r };
        let roads = if self.keep_ground_under_roads { road_points_near(doc, assets, c, reach + 15.0) } else { Vec::new() };
        let height = set.stamp_height as f64;
        let top = doc.ground(c) + height;
        let (cell, n) = grid();
        self.history.begin(tr("Stamp", "Штамп"));
        let mut changes: Vec<(i64, i64, f32)> = Vec::new();
        for gy in ((c.y - reach) / cell).floor() as i64..=((c.y + reach) / cell).ceil() as i64 {
            for gx in ((c.x - reach) / cell).floor() as i64..=((c.x + reach) / cell).ceil() as i64 {
                let p = DVec2::new(gx as f64, gy as f64) * cell;
                let Some(f) = terrain_shape::stamp_weight(set, c, r, p) else { continue };
                if f.abs() < 1e-6 {
                    continue;
                }
                let Some(old) = world_sample(doc, gx, gy, n) else { continue };
                let h = terrain_shape::stamped(set.stamp, old as f64, f, height, top);
                let h = match ground_cap(&roads, p, cell) {
                    Some(cap) => h.min(cap.max(old as f64)),
                    None => h,
                };
                changes.push((gx, gy, h as f32));
            }
        }
        for (gx, gy, h) in changes {
            set_world_sample(doc, &mut self.history, gx, gy, n, h);
        }
        self.history.commit();
        true
    }

    /// A click while a height is being picked: the ground's height there for Flatten.
    pub(super) fn pick_height_click(&mut self) {
        self.terrain_x.picking_height = false;
        let Some(c) = self.cursor else { return };
        self.flatten_fixed = Some(c.z as f32);
        self.toast(format!("{} {:.2} m", tr("Flatten to", "Выравнивать до"), c.z));
    }

    /// A click of Objects to ground: the object under the cursor picked (with Shift, added to
    /// the ones picked or taken out of them).
    pub(super) fn from_objects_click(&mut self, shift: bool) {
        match self.hover {
            Some(s @ (Sel::Object(..) | Sel::Attached(..))) => {
                if shift {
                    self.toggle_selected(s);
                } else {
                    self.select(Some(s));
                }
            }
            _ if !shift => self.select(None),
            _ => {}
        }
    }

    /// The selected objects (and rows of objects along roads) turned into ground as
    /// `terrain_x.to_ground` says: the ground takes the shape of their top and is painted
    /// under them, and they are removed or kept where they stand. One undo step. How many
    /// objects gave a top, and how many ground samples moved.
    pub fn objects_to_ground(&mut self, assets: &mut Assets) -> Result<(usize, usize), &'static str> {
        let sels: Vec<Sel> = self.selection().into_iter().filter(|s| matches!(s, Sel::Object(..) | Sel::Attached(..))).collect();
        if sels.is_empty() {
            return Err(tr("Pick the objects first: click them in this mode (Shift adds more), or select them with the Select tool", "Сначала выберите объекты: щёлкните их в этом режиме (Shift добавляет) или выделите инструментом выбора"));
        }
        let set = self.terrain_x.to_ground.clone();
        if !set.shape && !set.paint {
            return Err(tr("Nothing to do: turn on shaping the ground or painting it", "Нечего делать: включите форму земли или покраску"));
        }
        let Some(doc) = self.doc.as_ref() else { return Err("") };
        let mut tris = Vec::new();
        let mut used = 0;
        // (the objects kept that stand on the ground: the ground at their foot, so they can be
        // kept where they are when it moves)
        let mut feet: Vec<(TileKey, i64, DVec2, f64)> = Vec::new();
        // (the ones that gave the ground its shape: only those are removed after)
        let mut gave: Vec<Sel> = Vec::new();
        for s in &sels {
            let before = tris.len();
            match *s {
                Sel::Object(k, id) => {
                    let Some(ob) = doc.object(k, id) else { continue };
                    let Some(model) = assets.object_wait(&ob.file, 2000) else { continue };
                    let world = doc.object_world(k, ob, model.abs_height);
                    tris.extend(crate::ed_surface::upward_faces(crate::place::Pose::of_object(world, ob.rot), &model));
                    if !model.abs_height {
                        feet.push((k, id, world.truncate(), doc.ground(world.truncate())));
                    }
                }
                Sel::Attached(k, id) => {
                    let Some(t) = doc.tiles.get(&k) else { continue };
                    let Some(a) = t.tile.spline_attachments.iter().find(|a| a.id == id) else { continue };
                    let Some(model) = assets.object_wait(&a.file, 2000) else { continue };
                    let rows = crate::place::row_index(doc);
                    for ro in crate::place::row_objects(a, &t.tile.splines, tile_origin(k), &rows) {
                        tris.extend(crate::ed_surface::upward_faces(ro.pose, &model));
                    }
                }
                Sel::Spline(..) => {}
            }
            if tris.len() > before {
                used += 1;
                gave.push(*s);
            }
        }
        if tris.is_empty() {
            return Err(tr("The picked objects have no top to take: no model, or no face that looks up", "У выбранных объектов нет верха: нет модели или граней, смотрящих вверх"));
        }
        let (cell, n) = grid();
        let blend = set.blend.max(0.0) as f64;
        let edge = set.paint_edge.max(0.0) as f64;
        let Some(fp) = Footprint::build(&tris, blend.max(edge) + cell) else {
            return Err(tr("The objects are too large to turn into ground at once", "Объекты слишком велики, чтобы превратить их в землю за раз"));
        };
        if fp.covered() == 0 {
            return Err(tr("The objects' top covers no ground", "Верх объектов не накрывает землю"));
        }
        let (lo, hi) = fp.bounds();
        // (the ground is not raised up through a road beside them, as under the brushes)
        let roads = if self.keep_ground_under_roads && set.shape { road_points_near(doc, assets, (lo + hi) * 0.5, (hi - lo).length() * 0.5 + 10.0) } else { Vec::new() };
        let label = tr("Objects to ground", "Объекты в землю");
        let mark = self.history.mark();
        self.history.begin(label);
        let doc = self.doc.as_mut().unwrap();
        let mut samples = 0;
        if set.shape {
            let offset = set.offset as f64;
            for gy in (lo.y / cell).floor() as i64..=(hi.y / cell).ceil() as i64 {
                for gx in (lo.x / cell).floor() as i64..=(hi.x / cell).ceil() as i64 {
                    let q = DVec2::new(gx as f64, gy as f64) * cell;
                    let Some((d, top)) = fp.at(q) else { continue };
                    let Some(old) = world_sample(doc, gx, gy, n) else { continue };
                    let (old, target) = (old as f64, top + offset);
                    let h = if d <= 0.0 {
                        target
                    } else if d < blend {
                        old + (target - old) * obj_ground::smooth(1.0 - d / blend)
                    } else {
                        continue;
                    };
                    let h = match ground_cap(&roads, q, cell) {
                        Some(cap) => h.min(cap.max(old)),
                        None => h,
                    };
                    if (h - old).abs() > 1e-4 {
                        set_world_sample(doc, &mut self.history, gx, gy, n, h as f32);
                        samples += 1;
                    }
                }
            }
        }
        if set.paint {
            obj_ground::paint(doc, &mut self.history, set.layer, lo, hi, |p| match fp.at(p) {
                Some((d, _)) if d <= 0.0 => 1.0,
                Some((d, _)) if d < edge => obj_ground::smooth(1.0 - d / edge),
                _ => 0.0,
            });
        }
        if !set.remove {
            // (an object that stands on the ground would go up and down with it: it is kept
            // where it is, its height over the ground made up for the change)
            for (k, id, foot, was) in feet {
                let now = doc.ground(foot);
                if (now - was).abs() < 1e-4 {
                    continue;
                }
                self.history.touch_tile(doc, k);
                if let Some(o) = doc.object_mut(k, id) {
                    o.pos[2] -= now - was;
                }
                if let Some(t) = doc.tiles.get_mut(&k) {
                    t.touch_content();
                }
            }
        }
        self.history.commit();
        if set.remove {
            self.set_selection(gave);
            self.delete_selected();
        }
        self.history.merge_since(mark, label);
        Ok((used, samples))
    }

    /// The stamp's shape where it would go (two cross-sections of the ground as it would be)
    /// and the picture stamp's square.
    pub(super) fn terrain_extras(&self, x: &mut FrameExtras, cam: &crate::camera::Camera, w: f32) {
        if self.tool != Tool::Terrain || self.terrain_mode != TerrainMode::Stamp || !self.cursor_in_view {
            return;
        }
        let (Some(c), Some(doc)) = (self.cursor, self.doc.as_ref()) else { return };
        let set = &self.terrain_x;
        let (c, r) = (c.truncate(), self.brush_radius as f64);
        let height = set.stamp_height as f64;
        let top = doc.ground(c) + height;
        let color = if height < 0.0 || set.stamp == StampShape::Crater { [0.35, 0.65, 1.0, 1.0] } else { [1.0, 0.6, 0.15, 1.0] };
        let (s, co) = (set.stamp_turn as f64).to_radians().sin_cos();
        let (ex, ey) = (DVec2::new(co, s), DVec2::new(-s, co));
        let lift = 0.3;
        let at = |p: DVec2| {
            let old = doc.ground(p);
            let f = terrain_shape::stamp_weight(set, c, r, p).unwrap_or(0.0);
            DVec3::new(p.x, p.y, terrain_shape::stamped(set.stamp, old, f, height, top) + lift)
        };
        const N: usize = 48;
        for dir in [ex, ey] {
            let pts: Vec<DVec3> = (0..=N).map(|i| at(c + dir * r * (i as f64 / N as f64 * 2.0 - 1.0))).collect();
            for seg in pts.windows(2) {
                line(&mut x.overlay, cam, seg[0], seg[1], w, color);
            }
        }
        if set.stamp == StampShape::Picture {
            let corners = [ex + ey, ey - ex, -ex - ey, ex - ey].map(|d| c + d * r);
            for i in 0..4 {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                for k in 0..12 {
                    let (p, q) = (a.lerp(b, k as f64 / 12.0), a.lerp(b, (k + 1) as f64 / 12.0));
                    let on = |p: DVec2| DVec3::new(p.x, p.y, doc.ground(p) + lift);
                    line(&mut x.overlay, cam, on(p), on(q), w * 0.5, [1.0, 1.0, 1.0, 0.6]);
                }
            }
        }
    }
}

/// Points along the curves, about every 4 m.
fn line_points(curves: &[omsi_geometry::SplineCurve]) -> impl Iterator<Item = DVec3> + '_ {
    curves.iter().flat_map(|c| {
        let n = (c.length / 4.0).ceil().max(1.0) as usize;
        (0..=n).map(move |i| c.point_at(c.length * i as f64 / n as f64))
    })
}

/// `conform_ground` with embankment sides: level with the road (just under it) within its
/// half width, and from there sides at `rise` metres per metre down or up to the ground as it
/// was. Never above the road within a cell's diagonal of its edge (see `conform_ground`).
pub(super) fn embank_ground(doc: &mut Document, curves: &[omsi_geometry::SplineCurve], half: f64, rise: f64) {
    let (cell, n) = grid();
    let core = half + 0.5;
    let below = half + cell * std::f64::consts::SQRT_2 + 0.1;
    let mut pts: Vec<(DVec2, f64)> = Vec::new();
    for c in curves {
        let steps = c.length.ceil().max(2.0) as usize;
        for i in 0..=steps {
            let q = c.point_at(c.length * i as f64 / steps as f64);
            pts.push((q.truncate(), q.z - 0.12));
        }
    }
    let line = terrain_shape::Line::new(pts);
    if line.is_empty() {
        return;
    }
    let drop = terrain_shape::embank_drop(doc, line_points(curves));
    let reach = core.max(below) + terrain_shape::embank_reach(rise, drop);
    let (lo, hi) = line.bounds(reach);
    let mut dummy = History::default();
    for gy in (lo.y / cell).floor() as i64..=(hi.y / cell).ceil() as i64 {
        for gx in (lo.x / cell).floor() as i64..=(hi.x / cell).ceil() as i64 {
            let q = DVec2::new(gx as f64, gy as f64) * cell;
            let Some((d, z)) = line.nearest(q, reach) else { continue };
            let Some(old) = world_sample(doc, gx, gy, n) else { continue };
            let h = terrain_shape::embanked(old as f64, d, z, core, rise);
            let h = if d <= below { h.min(z) } else { h };
            if (h - old as f64).abs() > 1e-5 {
                set_world_sample(doc, &mut dummy, gx, gy, n, h as f32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::tests::{add_object, flat_map};

    /// Assets that know one object, `Sceneryobjects\x.sco`: a square top 40 m across, 6 m
    /// over its foot, standing on the ground.
    fn hill_assets() -> Assets {
        let mut assets = Assets::new(std::env::temp_dir().join("openmapper-no-omsi"), std::env::temp_dir().join("openmapper-no-content"));
        let mut m = crate::assets::ObjectModel::default();
        m.lo = Vec3::new(-20.0, -20.0, 0.0);
        m.hi = Vec3::new(20.0, 20.0, 6.0);
        m.parts.push(crate::assets::Part {
            mesh: omsi_geometry::MeshData {
                positions: vec![Vec3::new(-20.0, -20.0, 6.0), Vec3::new(20.0, -20.0, 6.0), Vec3::new(20.0, 20.0, 6.0), Vec3::new(-20.0, 20.0, 6.0)],
                indices: vec![0, 1, 2, 0, 2, 3],
                ..Default::default()
            },
            materials: Vec::new(),
            texts: Vec::new(),
            freetex: Vec::new(),
            visible: None,
            faded: None,
        });
        assets.objects.insert("sceneryobjects/x.sco".into(), crate::assets::Slot::Ready(std::sync::Arc::new(m)));
        assets
    }

    fn with_layers(doc: &mut Document) {
        let g = omsi_map::GroundTex { texture: "texture\\grass.dds".into(), detail_texture: String::new(), params: [8.0, 10.0, 10.0] };
        doc.global.ground_textures = vec![g.clone(), omsi_map::GroundTex { texture: "texture\\gravel.dds".into(), ..g }];
    }

    /// The layer-1 mask's value at a world point of tile (0, 0).
    fn painted(ed: &Editor, p: DVec2) -> u8 {
        let t = &ed.doc.as_ref().unwrap().tiles[&(0, 0)];
        let Some(m) = t.masks.get(1).and_then(|m| m.as_ref()) else { return 0 };
        let n = (m.len() as f64).sqrt() as usize;
        let texel = tile_size() / n as f64;
        let (xi, yi) = ((p.x / texel) as usize, (p.y / texel) as usize);
        m[(n - 1 - yi) * n + xi]
    }

    #[test]
    fn an_object_becomes_ground_painted_with_its_material_in_one_step() {
        let mut doc = flat_map(1);
        with_layers(&mut doc);
        add_object(&mut doc, (0, 0), 1, 150.0, 150.0);
        let mut ed = Editor::default();
        ed.open(doc);
        let mut assets = hill_assets();
        ed.set_selection(vec![Sel::Object((0, 0), 1)]);
        ed.terrain_x.to_ground = obj_ground::Settings { blend: 10.0, paint_edge: 2.0, layer: 1, ..Default::default() };
        let steps = ed.history.steps().0.len();
        let (n, moved) = ed.objects_to_ground(&mut assets).unwrap();
        assert_eq!(n, 1);
        assert!(moved > 20, "{moved}");
        let g = |x: f64, y: f64| ed.doc.as_ref().unwrap().ground(DVec2::new(x, y));
        assert!((g(150.0, 150.0) - 6.0).abs() < 0.01, "under its top: {}", g(150.0, 150.0));
        assert!((g(165.0, 140.0) - 6.0).abs() < 0.01);
        // round it, easing back to the ground over the blend width
        let mid = g(175.0, 150.0);
        assert!(mid > 0.5 && mid < 5.5, "{mid}");
        assert!(g(195.0, 150.0).abs() < 1e-6);
        // painted under it, fading over the edge, nothing far off
        assert_eq!(painted(&ed, DVec2::new(150.0, 150.0)), 255);
        assert!(painted(&ed, DVec2::new(171.0, 150.0)) > 0);
        assert_eq!(painted(&ed, DVec2::new(180.0, 150.0)), 0);
        // the object is gone; one undo step brings it and the ground back
        assert!(ed.doc.as_ref().unwrap().object((0, 0), 1).is_none());
        assert_eq!(ed.history.steps().0.len(), steps + 1);
        ed.undo();
        assert!(ed.doc.as_ref().unwrap().object((0, 0), 1).is_some());
        assert!(ed.doc.as_ref().unwrap().ground(DVec2::new(150.0, 150.0)).abs() < 1e-6);
        assert_eq!(painted(&ed, DVec2::new(150.0, 150.0)), 0);
    }

    #[test]
    fn an_object_kept_stays_where_it_stood() {
        let mut doc = flat_map(1);
        with_layers(&mut doc);
        add_object(&mut doc, (0, 0), 1, 150.0, 150.0);
        let mut ed = Editor::default();
        ed.open(doc);
        let mut assets = hill_assets();
        ed.set_selection(vec![Sel::Object((0, 0), 1)]);
        ed.terrain_x.to_ground = obj_ground::Settings { remove: false, paint: false, offset: -0.1, ..Default::default() };
        ed.objects_to_ground(&mut assets).unwrap();
        let doc = ed.doc.as_ref().unwrap();
        let o = doc.object((0, 0), 1).expect("kept");
        assert!((doc.ground(DVec2::new(150.0, 150.0)) - 5.9).abs() < 0.01);
        // it follows the ground: its height over it now makes up for the ground's rise
        assert!((doc.object_world((0, 0), o, false).z - 0.0).abs() < 0.01, "{:?}", o.pos);
        assert!(doc.tiles[&(0, 0)].masks.iter().all(|m| m.is_none()), "not painted");
    }

    #[test]
    fn nothing_picked_is_said_and_changes_nothing() {
        let mut ed = Editor::default();
        ed.open(flat_map(1));
        let mut assets = hill_assets();
        assert!(ed.objects_to_ground(&mut assets).is_err());
        assert!(!ed.history.can_undo());
    }

    #[test]
    fn a_stamp_raises_a_hill_in_one_step() {
        let mut ed = Editor::default();
        ed.open(flat_map(1));
        ed.brush_radius = 30.0;
        ed.terrain_x.stamp = StampShape::Hill;
        ed.terrain_x.stamp_height = 10.0;
        let mut assets = hill_assets();
        assert!(ed.stamp(&mut assets, DVec2::new(150.0, 150.0)));
        let g = |ed: &Editor, x: f64| ed.doc.as_ref().unwrap().ground(DVec2::new(x, 150.0));
        assert!((g(&ed, 150.0) - 10.0).abs() < 0.01);
        assert!(g(&ed, 165.0) > 2.0 && g(&ed, 165.0) < 8.0);
        assert!(g(&ed, 185.0).abs() < 1e-6);
        assert_eq!(ed.history.steps().0.len(), 1);
        // a picture stamp with no picture says so and does nothing
        ed.terrain_x.stamp = StampShape::Picture;
        assert!(!ed.stamp(&mut assets, DVec2::new(50.0, 50.0)));
        assert_eq!(ed.history.steps().0.len(), 1);
    }

    #[test]
    fn the_slope_limit_brush_eases_a_cliff() {
        let mut doc = flat_map(1);
        // a 20 m cliff along x = 150
        {
            let t = doc.tiles.get_mut(&(0, 0)).unwrap();
            let s = TERRAIN_SAMPLES;
            for j in 0..s {
                for i in 0..s {
                    if i >= 30 {
                        t.terrain.heights[j * s + i] = 20.0;
                    }
                }
            }
        }
        let mut ed = Editor::default();
        ed.open(doc);
        ed.keep_ground_under_roads = false;
        ed.brush_radius = 40.0;
        ed.brush_strength = 1.0;
        ed.terrain_x.slope_max = 30.0;
        let mut assets = hill_assets();
        let (cell, _) = grid();
        let steep = |ed: &Editor| {
            let d = ed.doc.as_ref().unwrap();
            (d.ground(DVec2::new(150.0, 150.0)) - d.ground(DVec2::new(150.0 - cell, 150.0))).abs() / cell
        };
        assert!(steep(&ed) > 3.0);
        for _ in 0..60 {
            ed.brush_slopes(&mut assets, DVec2::new(150.0, 150.0), 0.1);
        }
        let s = steep(&ed);
        assert!(s < 30f64.to_radians().tan() + 0.1, "{s}");
    }

    #[test]
    fn an_embankment_along_a_spline_meets_the_ground_at_its_slope() {
        let mut doc = flat_map(1);
        crate::selection::tests::add_spline(&mut doc, (0, 0), 7, 150.0, 50.0, 0.0, 200.0, 0, 0);
        doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines[0].pos[2] = 8.0;
        let mut ed = Editor::default();
        ed.open(doc);
        ed.brush_radius = 4.0;
        ed.terrain_x.embank = true;
        // (1 : 2)
        ed.terrain_x.embank_slope = 0.5f32.atan().to_degrees();
        assert_eq!(ed.align_ground_to(&[((0, 0), 7)]), 1);
        let g = |x: f64| ed.doc.as_ref().unwrap().ground(DVec2::new(x, 150.0));
        assert!((g(150.0) - 7.88).abs() < 0.05, "{}", g(150.0));
        // 10 m out from the middle, 5.5 m past the top's edge: 2.75 m down its side
        assert!((g(160.0) - (7.88 - 2.75)).abs() < 0.1, "{}", g(160.0));
        // past its foot (about 20 m out), the ground as it was
        assert!(g(180.0).abs() < 1e-6, "{}", g(180.0));
    }
}
