//! AI paths out of splines (#185): the lanes of the selected splines - an invisible AI spline's
//! or a whole road's, each `[path]` of its road type - written as the `[path]`s of one object of
//! their own (an "AI cube", as maps made in OMSI 2's editor have them), placed where they were.
//! The object is a standalone `.sco` in the content folder (`Sceneryobjects\openMapper\<map>\`):
//! it can be copied to another map, and its paths are then edited like a crossing's.
//!
//! A lane follows its spline exactly in plan: a straight stays straight, an arc becomes the arc
//! of its own radius beside it. An object's path climbs with a gradient changing evenly along it
//! (a spline may climb as a cubic), so a long lane is cut into pieces of at most
//! [`PIECE`] metres, each starting at the lane's own height and ending at it.

use std::fmt::Write as _;
use std::path::Path;

use glam::{DVec2, DVec3};
use omsi_geometry::SplineCurve;
use omsi_map::MapObject;

use crate::assets::{Assets, SplineModel};
use crate::doc::{tile_of, tile_origin, Document, Sel, TileKey};
use crate::editor::Editor;
use crate::i18n::tr;
use crate::roads;

/// The longest piece a lane is cut into (m).
pub const PIECE: f64 = 25.0;

/// One `[path]` of the object, in world metres.
#[derive(Debug, Clone, PartialEq)]
pub struct Lane {
    pub start: DVec3,
    pub heading: f64,
    /// 0 straight, > 0 turns right (m).
    pub radius: f64,
    pub length: f64,
    /// Rise per metre where it starts and where it ends.
    pub slope_start: f64,
    pub slope_end: f64,
    pub kind: i32,
    pub width: f64,
    /// 0 along it, 1 against, 2 both ways.
    pub direction: i32,
}

impl Lane {
    /// The `[path]` record in an object standing at `origin` unturned.
    fn record(&self, origin: DVec3) -> String {
        let n = crate::crossing_edit::num;
        let p = self.start - origin;
        format!(
            "[path]\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n0\n\n",
            n(p.x as f32),
            n(p.y as f32),
            n(p.z as f32),
            n(roads::norm_deg(self.heading) as f32),
            n(self.radius as f32),
            n(self.length as f32),
            n(self.slope_start as f32),
            n(self.slope_end as f32),
            self.kind,
            n(self.width as f32),
            self.direction
        )
    }
}

/// The lanes of one spline: each `[path]` of its road type, beside the centre line where the
/// type puts it, cut into pieces of at most [`PIECE`] metres.
pub fn lanes_of(curve: &SplineCurve, model: &SplineModel, mirror: bool) -> Vec<Lane> {
    let len = curve.length.max(0.0);
    if len < 0.01 {
        return Vec::new();
    }
    let pieces = (len / PIECE).ceil().max(1.0) as usize;
    let step = len / pieces as f64;
    let mut out = Vec::new();
    for path in &model.def.paths {
        let x = path.start[0] as f64 * if mirror { -1.0 } else { 1.0 };
        let z = path.start[2] as f64;
        // (a mirrored road type runs its lanes the other way)
        let direction = match (mirror, path.direction) {
            (true, 0) => 1,
            (true, 1) => 0,
            (_, d) => d,
        };
        // the lane's own radius: nearer the centre of the turn on its inside (> 0 turns right,
        // the centre on the right, where x is positive)
        let radius = if curve.radius == 0.0 { 0.0 } else { curve.radius - x };
        // (a lane past the centre of a turn this tight has no arc of its own)
        if curve.radius != 0.0 && radius.signum() != curve.radius.signum() {
            continue;
        }
        let scale = if curve.radius == 0.0 { 1.0 } else { radius / curve.radius };
        for i in 0..pieces {
            let (s0, s1) = (i as f64 * step, (i + 1) as f64 * step);
            let a = curve.offset_point(s0, x, z);
            let b = curve.offset_point(s1, x, z);
            let length = (s1 - s0) * scale;
            if length < 0.01 {
                continue;
            }
            // (it leaves at the spline's gradient there, and arrives at its own height)
            let slope_start = curve.slope_at(s0) / scale;
            let slope_end = 2.0 * (b.z - a.z) / length - slope_start;
            out.push(Lane { start: a, heading: curve.heading_at(s0), radius, length, slope_start, slope_end, kind: path.kind, width: path.width as f64, direction });
        }
    }
    out
}

/// The lanes of the selected splines (world), and how many of them had none.
pub fn lanes_of_splines(doc: &Document, assets: &mut Assets, sel: &[(TileKey, i64)]) -> (Vec<Lane>, usize) {
    let mut lanes = Vec::new();
    let mut without = 0;
    for &(k, id) in sel {
        let Some(s) = doc.spline(k, id) else { continue };
        let Some(model) = assets.spline_wait(&s.file, 3000) else {
            without += 1;
            continue;
        };
        let curve = SplineCurve::from_map(s, tile_origin(k)).with_sli(&model.def);
        let got = lanes_of(&curve, &model, s.mirror);
        if got.is_empty() {
            without += 1;
        }
        lanes.extend(got);
    }
    (lanes, without)
}

/// A 1 m box standing on the ground, seen only in the editor (`[onlyeditor]`): something to
/// click and move the object by. OMSI's axes: x, height, forward.
fn cube_x() -> String {
    let v: [[f64; 3]; 8] = [[-0.5, 0.0, -0.5], [0.5, 0.0, -0.5], [0.5, 0.0, 0.5], [-0.5, 0.0, 0.5], [-0.5, 1.0, -0.5], [0.5, 1.0, -0.5], [0.5, 1.0, 0.5], [-0.5, 1.0, 0.5]];
    let f: [[usize; 3]; 12] = [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
    let mut x = String::from("xof 0302txt 0032\n\nMesh {\n 8;\n");
    for (i, p) in v.iter().enumerate() {
        let _ = writeln!(x, " {:.3};{:.3};{:.3};{}", p[0], p[1], p[2], if i == 7 { ";" } else { "," });
    }
    x.push_str(" 12;\n");
    for (i, t) in f.iter().enumerate() {
        let _ = writeln!(x, " 3;{},{},{};{}", t[0], t[1], t[2], if i == 11 { ";" } else { "," });
    }
    x.push_str(" MeshMaterialList {\n  1;\n  12;\n");
    for i in 0..12 {
        let _ = writeln!(x, "  0{}", if i == 11 { ";" } else { "," });
    }
    x.push_str("  Material {\n   1.0;0.55;0.1;1.0;;\n   10.0;\n   0.0;0.0;0.0;;\n   0.3;0.15;0.0;;\n  }\n }\n}\n");
    x
}

/// The object's `.sco` text for `lanes`, standing at `origin` unturned.
pub fn sco_text(name: &str, lanes: &[Lane], origin: DVec3) -> String {
    let mut sco = String::new();
    let _ = write!(sco, "openMapper AI paths from splines\n\n[friendlyname]\n{name}\n\n[groups]\n1\nopenMapper\n\n[mesh]\naipaths_box.x\n\n[onlyeditor]\n\n");
    for l in lanes {
        sco.push_str(&l.record(origin));
    }
    sco
}

/// Write the object for `lanes` into `content` (named by what is in it, so the same lanes
/// make one file) and return its path as a map names it.
pub fn write(content: &Path, folder: &str, lanes: &[Lane], origin: DVec3) -> anyhow::Result<String> {
    let sco_root = std::fs::read_dir(content)?.flatten().map(|e| e.path()).find(|p| p.is_dir() && p.file_name().map(|f| f.to_string_lossy().eq_ignore_ascii_case("sceneryobjects")).unwrap_or(false)).unwrap_or_else(|| content.join("Sceneryobjects"));
    let dir = sco_root.join("openMapper").join(folder);
    std::fs::create_dir_all(dir.join("model"))?;
    let body = sco_text("", lanes, origin);
    let hash = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        body.hash(&mut h);
        h.finish()
    };
    let name = format!("aipaths_{hash:016x}");
    let model = dir.join("model").join("aipaths_box.x");
    if !model.is_file() {
        std::fs::write(&model, cube_x())?;
    }
    let sco_path = dir.join(format!("{name}.sco"));
    if !sco_path.is_file() {
        let text = sco_text(&format!("AI paths {} ({})", &format!("{hash:016x}")[..6], lanes.len()), lanes, origin);
        std::fs::write(&sco_path, omsi_cfg::encode_text(&text.replace('\n', "\r\n")))?;
    }
    crate::hot::own_change();
    Ok(format!("Sceneryobjects\\openMapper\\{folder}\\{name}.sco"))
}

impl Editor {
    /// The selected splines' lanes as one object of AI paths, placed where they lie and
    /// selected (one undo step); the splines stay. None, with a word why, when nothing came.
    pub fn ai_paths_object(&mut self, assets: &mut Assets) -> Option<Sel> {
        let sel: Vec<(TileKey, i64)> = self.selection().into_iter().filter_map(|s| if let Sel::Spline(k, id) = s { Some((k, id)) } else { None }).collect();
        if sel.is_empty() {
            self.toast(tr("Select the splines whose lanes are to become the object's AI paths", "Выделите сплайны, полосы которых станут путями ИИ объекта"));
            return None;
        }
        let Some(content) = self.content_dir.clone() else {
            self.error(tr("The object needs a content folder to be written into", "Для объекта нужна папка контента"));
            return None;
        };
        let doc = self.doc.as_ref()?;
        let (lanes, without) = lanes_of_splines(doc, assets, &sel);
        if lanes.is_empty() {
            self.error(tr("The selected splines have no AI paths (their road types have no [path])", "У выделенных сплайнов нет путей ИИ (в их типах дорог нет [path])"));
            return None;
        }
        // (the object stands in the middle of its paths, on the lowest of them)
        let mid = lanes.iter().map(|l| l.start.truncate()).sum::<DVec2>() / lanes.len() as f64;
        let low = lanes.iter().map(|l| l.start.z).fold(f64::MAX, f64::min);
        let origin = DVec3::new(mid.x, mid.y, low);
        let folder = crate::junction::folder_name(doc);
        let rel = match write(&content, &folder, &lanes, origin) {
            Ok(r) => r,
            Err(e) => {
                self.error(format!("{}: {e}", tr("The AI paths object could not be written", "Не удалось записать объект путей ИИ")));
                return None;
            }
        };
        let doc = self.doc.as_mut()?;
        let k = tile_of(mid);
        let k = if doc.tiles.contains_key(&k) { k } else { sel[0].0 };
        self.history.begin(tr("AI paths object", "Объект путей ИИ"));
        self.history.touch_tile(doc, k);
        let id = doc.new_id();
        let org = tile_origin(k);
        let t = doc.tiles.get_mut(&k)?;
        t.tile.objects.push(MapObject { file: rel, id, pos: [origin.x - org.x, origin.y - org.y, origin.z], rot: [0.0, 0.0, 0.0], ..Default::default() });
        t.touch_content();
        self.history.commit();
        let made = Sel::Object(k, id);
        self.select(Some(made));
        let mut msg = format!("{} {}", tr("AI paths object made, paths:", "Объект путей ИИ сделан, путей:"), lanes.len());
        if without > 0 {
            let _ = write!(msg, "; {} {without}", tr("splines without lanes:", "сплайнов без полос:"));
        }
        msg.push_str(tr(". The splines are kept: delete them if the object takes their place", ". Сплайны остались: удалите их, если объект их заменяет"));
        self.toast(msg);
        Some(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn road() -> SplineModel {
        let lane = |x: f32, direction: i32| omsi_scenery::PathDef { kind: 0, start: [x, 0.0, 0.0], width: 3.0, direction, ..Default::default() };
        SplineModel { def: omsi_scenery::Spline { paths: vec![lane(2.0, 0), lane(-2.0, 1)], ..Default::default() }, materials: Vec::new(), half_width: 4.0 }
    }

    fn curve(radius: f64, length: f64, grad: (f64, f64), dh: Option<f64>) -> SplineCurve {
        SplineCurve { start: DVec3::new(100.0, 50.0, 10.0), heading_deg: 30.0, length, radius, grad_start: grad.0, grad_end: grad.1, delta_h: dh, cant_start: 0.0, cant_end: 0.0, skew_start: 0.0, skew_end: 0.0, tex_offset: 0.0, seed: 0, half_cant_width: 10.0 }
    }

    /// Each lane, read back as the game reads an object's path, starts and ends where the
    /// spline's lane does - in plan and in height - on straights, on arcs either way and on a
    /// cubic climb, and its pieces follow on one from the other.
    #[test]
    fn lanes_follow_the_spline() {
        for c in [curve(0.0, 80.0, (2.0, 6.0), None), curve(60.0, 70.0, (0.0, 0.0), None), curve(-45.0, 90.0, (-3.0, 4.0), Some(1.5))] {
            let lanes = lanes_of(&c, &road(), false);
            assert_eq!(lanes.len(), 2 * (c.length / PIECE).ceil() as usize);
            for (i, l) in lanes.iter().enumerate() {
                let x = if i < lanes.len() / 2 { 2.0 } else { -2.0 };
                let back = crate::lanes::object_path_curve(&omsi_scenery::PathDef {
                    kind: 0,
                    start: [l.start.x as f32, l.start.y as f32, l.start.z as f32],
                    end: [l.heading as f32, l.radius as f32, l.length as f32],
                    width: 3.0,
                    direction: 0,
                    params: vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, l.slope_start as f32, l.slope_end as f32],
                });
                let end = back.point_at(back.length);
                // (where the spline's lane is at the end of this piece)
                let s1 = c.length / (lanes.len() / 2) as f64 * ((i % (lanes.len() / 2)) + 1) as f64;
                let want = c.offset_point(s1, x, 0.0);
                assert!((end - want).length() < 0.02, "{c:?} lane {i}: {end:?} != {want:?}");
            }
        }
    }

    /// A mirrored road type runs its lanes on the other side and the other way.
    #[test]
    fn mirrored_lanes_swap() {
        let c = curve(0.0, 20.0, (0.0, 0.0), None);
        let lanes = lanes_of(&c, &road(), true);
        assert_eq!(lanes[0].direction, 1);
        let left = c.offset_point(0.0, -2.0, 0.0);
        assert!((lanes[0].start - left).length() < 1e-6);
    }

    /// The object's file: one `[path]` of twelve numbers for each lane, in its own frame.
    #[test]
    fn sco_has_a_path_per_lane() {
        let c = curve(0.0, 20.0, (0.0, 0.0), None);
        let lanes = lanes_of(&c, &road(), false);
        let text = sco_text("t", &lanes, c.start);
        let sheet = crate::crossing_edit::Sheet::parse(&text);
        assert_eq!(sheet.crossing.paths.len(), lanes.len());
        assert!(text.contains("[onlyeditor]"));
    }
}
